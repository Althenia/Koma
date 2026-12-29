use super::{names::plain_part, relocation::managed_file, *};
use std::{sync::atomic::AtomicUsize, thread};

const UNREADABLE_PICTURES: [&str; 5] = ["avif", "heic", "heif", "jxl", "psd"];
const UNREADABLE_BOOKS: [&str; 6] = ["rar", "cbr", "7z", "cb7", "cbt", "pdf"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Twin {
    Library(Site),
    Import,
}

#[derive(Clone, Debug)]
pub struct FoundBook {
    pub gallery: Gallery,
    pub local: LocalBook,
    pub place: String,
    pub file: bool,
    pub bytes: u64,
    pub damaged: usize,
    pub pick: CoverPick,
    pub twin: Option<Twin>,
}

#[derive(Clone, Debug)]
pub struct FoundGroup {
    pub whole: FoundBook,
    pub parts: Vec<usize>,
    pub together: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unread {
    pub root: String,
    pub name: String,
    pub reason: String,
}

#[derive(Clone, Debug, Default)]
pub struct Found {
    pub roots: Vec<String>,
    pub books: Vec<FoundBook>,
    pub groups: Vec<FoundGroup>,
    pub known: Vec<FoundBook>,
    pub already: usize,
    pub unread: Vec<Unread>,
}

struct Folder {
    path: PathBuf,
    parent: Option<usize>,
    root: usize,
    pictures: Vec<String>,
    strange: usize,
}

#[derive(Default)]
struct Walk {
    roots: Vec<PathBuf>,
    folders: Vec<Folder>,
    files: Vec<(PathBuf, usize)>,
    unread: Vec<Unread>,
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

fn has_extension(path: &Path, known: &[&str]) -> bool {
    path.extension()
        .is_some_and(|ext| known.iter().any(|name| ext.eq_ignore_ascii_case(name)))
}

fn place(path: &Path, root: &Path) -> String {
    let base = root.parent().unwrap_or(root);
    path.strip_prefix(base)
        .unwrap_or(path)
        .components()
        .map(|part| part.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

impl Walk {
    fn skip(&mut self, root: &Path, path: &Path, reason: impl ToString) {
        self.unread.push(Unread {
            root: root.to_string_lossy().into_owned(),
            name: file_name(path),
            reason: reason.to_string(),
        });
    }

    fn open(paths: &[PathBuf], cancel: &AtomicBool) -> Result<Self> {
        let mut walk = Self::default();
        let mut roots = Vec::new();
        for path in paths {
            let source = inspect(path).and_then(|meta| {
                ensure!(
                    !has_extension(path, &UNREADABLE_BOOKS),
                    "Koma opens ZIP and CBZ. Unpack this file first."
                );
                ensure!(
                    meta.is_dir() || archive(path),
                    "Choose a folder, a ZIP or a CBZ file."
                );
                let path = fs::canonicalize(path)?;
                path_text(&path)?;
                Ok(path)
            });
            match source {
                Ok(path) => roots.push(path),
                Err(e) => walk.skip(path, path, e),
            }
        }
        roots.sort_by_key(|path| path.components().count());
        let mut seen = HashSet::new();
        let mut items = 0;
        let mut length = 0;
        for root in roots {
            if seen.contains(&root) {
                continue;
            }
            let at = walk.roots.len();
            walk.roots.push(root.clone());
            let mut todo = vec![(root, None)];
            while let Some((path, parent)) = todo.pop() {
                check(cancel)?;
                if !seen.insert(path.clone()) {
                    continue;
                }
                length += path.as_os_str().len();
                ensure!(
                    length <= MAX_SCAN_PATH_BYTES,
                    "Too many folders at once. Choose a smaller folder."
                );
                if archive(&path) && !path.is_dir() {
                    walk.files.push((path, at));
                    continue;
                }
                let index = walk.folders.len();
                let children = walk.folder(&path, parent, at, &mut items, cancel)?;
                todo.extend(children.into_iter().map(|child| (child, Some(index))));
            }
        }
        Ok(walk)
    }

    fn folder(
        &mut self,
        path: &Path,
        parent: Option<usize>,
        root: usize,
        items: &mut usize,
        cancel: &AtomicBool,
    ) -> Result<Vec<PathBuf>> {
        let top = self.roots[root].clone();
        let mut folder = Folder {
            path: path.to_owned(),
            parent,
            root,
            pictures: Vec::new(),
            strange: 0,
        };
        let mut children = Vec::new();
        match fs::read_dir(path) {
            Err(e) => self.skip(&top, path, e),
            Ok(entries) => {
                for entry in entries {
                    check(cancel)?;
                    *items += 1;
                    ensure!(
                        *items <= MAX_SCAN_ITEMS,
                        "Too many files at once. Choose a smaller folder."
                    );
                    let Ok(entry) = entry else { continue };
                    let child = entry.path();
                    let Ok(name) = entry.file_name().into_string() else {
                        self.skip(&top, &child, "The name cannot be saved.");
                        continue;
                    };
                    if name.starts_with('.') || name == "__MACOSX" || name.ends_with(".koma.part") {
                        continue;
                    }
                    let Ok(meta) = inspect(&child) else { continue };
                    if meta.is_dir() {
                        children.push(child);
                    } else if archive(&child) {
                        if !managed_file(&name) {
                            children.push(child);
                        }
                    } else if image_name(&name) {
                        folder.pictures.push(name);
                    } else if has_extension(&child, &UNREADABLE_PICTURES) {
                        folder.strange += 1;
                    } else if has_extension(&child, &UNREADABLE_BOOKS) {
                        self.skip(
                            &top,
                            &child,
                            "Koma opens ZIP and CBZ. Unpack this file first.",
                        );
                    }
                }
            }
        }
        if folder.pictures.is_empty() && folder.strange > 0 {
            self.skip(
                &top,
                path,
                "Koma opens JPEG, PNG, WebP, GIF, BMP and TIFF. The pictures here have another format.",
            );
        }
        folder.pictures.sort_unstable_by(|a, b| natural(a, b));
        self.folders.push(folder);
        Ok(children)
    }

    fn families(&self) -> Vec<Vec<usize>> {
        let mut children = vec![Vec::new(); self.folders.len()];
        for (i, folder) in self.folders.iter().enumerate() {
            if let Some(parent) = folder.parent {
                children[parent].push(i);
            }
        }
        let mut heads = HashSet::new();
        let mut families = Vec::new();
        for head in (0..self.folders.len()).rev() {
            let mut parts: Vec<usize> = children[head]
                .iter()
                .copied()
                .filter(|child| !self.folders[*child].pictures.is_empty() && !heads.contains(child))
                .collect();
            parts.sort_by(|a, b| {
                natural(
                    &file_name(&self.folders[*a].path),
                    &file_name(&self.folders[*b].path),
                )
            });
            let numbered = parts
                .iter()
                .all(|part| plain_part(&file_name(&self.folders[*part].path)));
            if !self.folders[head].pictures.is_empty() {
                parts.insert(0, head);
            }
            if parts.len() < 2 || self.folders[head].parent.is_none() && !numbered {
                continue;
            }
            heads.insert(head);
            families.push(std::iter::once(head).chain(parts).collect());
        }
        families.reverse();
        families
    }
}

struct Known<'a> {
    entries: HashMap<&'a str, &'a Gallery>,
    waiting: HashSet<&'a str>,
    library: &'a Library,
}

impl<'a> Known<'a> {
    fn new(library: &'a Library) -> Self {
        let mut entries = HashMap::new();
        for g in library.entries.iter().filter(|g| g.site == Site::Local) {
            entries.insert(g.url.as_str(), g);
            entries.insert(g.cover.as_str(), g);
        }
        let waiting = library
            .imports
            .iter()
            .flat_map(|job| job.waiting.iter().chain(&job.failed))
            .map(|book| book.gallery.url.as_str())
            .collect();
        Self {
            entries,
            waiting,
            library,
        }
    }

    fn has(&self, url: &str) -> bool {
        self.entries.contains_key(url) || self.waiting.contains(url)
    }

    fn settled(&self, url: &str, pages: Option<usize>) -> bool {
        self.waiting.contains(url)
            || self.entries.get(url).is_some_and(|g| {
                g.url != g.cover
                    || self.library.covers.contains_key(&g.url)
                        && pages.is_some_and(|pages| {
                            let local = self.library.local_books.get(&g.url);
                            pages == g.pages + local.map_or(0, |local| local.left_out.len())
                        })
            })
    }
}

struct Task {
    path: PathBuf,
    root: usize,
    file: bool,
    pictures: Vec<String>,
    strange: usize,
}

struct Examined {
    book: FoundBook,
    stacks: Vec<String>,
}

fn examine(task: &Task, roots: &[PathBuf], cancel: &AtomicBool) -> Result<Examined> {
    let mut left_out = Vec::new();
    let mut stacks = Vec::new();
    let mut looks = Vec::new();
    let mut bytes = 0;
    let mut good = 0;
    let mut pictured = false;
    let mut visit = |name: &str, data: Result<Vec<u8>>| {
        let page = data.and_then(|data| {
            let look = if pictured {
                sound(&data)?;
                None
            } else {
                Some(page_look(&decode(&data)?))
            };
            let tiff = image::guess_format(&data)? == image::ImageFormat::Tiff;
            Ok((data.len() as u64, look, tiff && tiff_pages(&data) > 1))
        });
        match page {
            Ok((size, look, stacked)) => {
                if stacked {
                    stacks.push(name.to_owned());
                }
                bytes += size;
                good += 1;
                if let Some(look) = look {
                    pictured = matches!(look, PageLook::Picture { .. });
                    looks.push(look);
                }
            }
            Err(_) => left_out.push(name.to_owned()),
        }
    };
    let total = if task.file {
        let mut book = Book::open(&task.path, &LocalBook::default(), cancel)?;
        ensure!(book.len() > 0, "There are no pictures inside.");
        for n in 0..book.len() {
            check(cancel)?;
            let name = match &mut book {
                Book::Zip(zip, pages) => zip.by_index_raw(pages[n])?.name().to_owned(),
                Book::Folder(_, pages) => pages[n].clone(),
            };
            let data = book.bytes(n);
            visit(&name, data);
        }
        book.len()
    } else {
        let mut folder = Book::Folder(task.path.clone(), task.pictures.clone());
        for (n, name) in task.pictures.iter().enumerate() {
            check(cancel)?;
            let data = folder.bytes(n);
            visit(name, data);
        }
        task.pictures.len()
    };
    ensure!(good > 0, "All {total} pictures are damaged.");
    ensure!(
        good <= MAX_ENTRIES && bytes <= MAX_BOOK_BYTES,
        "This book is larger than 16 GB."
    );
    let book = FoundBook {
        gallery: local_gallery(&task.path, good)?,
        damaged: left_out.len() + task.strange,
        local: LocalBook {
            folders: Vec::new(),
            left_out,
        },
        place: place(&task.path, &roots[task.root]),
        file: task.file,
        bytes,
        pick: CoverPick::from_looks(&looks),
        twin: None,
    };
    Ok(Examined { book, stacks })
}

fn pooled<T: Sync, R: Send>(
    items: &[T],
    cancel: &AtomicBool,
    work: impl Fn(&T) -> R + Sync,
) -> Vec<Option<R>> {
    let next = AtomicUsize::new(0);
    let results: Vec<Mutex<Option<R>>> = items.iter().map(|_| Mutex::new(None)).collect();
    let workers = thread::available_parallelism()
        .map_or(2, |count| count.get().div_ceil(2))
        .clamp(1, 4)
        .min(items.len());
    thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    let at = next.fetch_add(1, Relaxed);
                    let Some(item) = items.get(at) else { break };
                    if cancel.load(Relaxed) {
                        break;
                    }
                    let result = work(item);
                    *results[at].lock().unwrap_or_else(|e| e.into_inner()) = Some(result);
                }
            });
        }
    });
    results
        .into_iter()
        .map(|result| result.into_inner().unwrap_or_else(|e| e.into_inner()))
        .collect()
}

fn join(head: &Path, root: &Path, parts: &[&FoundBook]) -> Result<FoundBook> {
    let mut local = LocalBook::default();
    let mut pages = 0;
    let mut pick: Option<CoverPick> = None;
    for part in parts {
        let folder = Path::new(&part.gallery.url)
            .strip_prefix(head)?
            .to_str()
            .context("Path cannot be saved as Unicode")?
            .to_owned();
        local.left_out.extend(
            part.local
                .left_out
                .iter()
                .map(|name| page_name(&folder, name)),
        );
        local.folders.push(folder);
        if pick.as_ref().is_none_or(|pick| !pick.picture) && (part.pick.picture || pick.is_none()) {
            pick = Some(part.pick.clone().after(pages));
        }
        pages += part.gallery.pages;
    }
    let bytes = parts.iter().map(|part| part.bytes).sum();
    ensure!(
        pages <= MAX_ENTRIES && bytes <= MAX_BOOK_BYTES,
        "This book is larger than 16 GB."
    );
    Ok(FoundBook {
        gallery: local_gallery(head, pages)?,
        local,
        place: place(head, root),
        file: false,
        bytes,
        damaged: parts.iter().map(|part| part.damaged).sum(),
        pick: pick.context("No pages")?,
        twin: None,
    })
}

fn title_from_parent(book: &mut FoundBook, parent: &Path) -> Result<()> {
    let named = local_gallery(parent, book.gallery.pages)?;
    book.gallery.title = named.title;
    book.gallery.tags = named.tags;
    Ok(())
}

pub fn look(
    paths: &[PathBuf],
    library: &Library,
    cancel: &AtomicBool,
    progress: &(dyn Fn(usize, usize) + Sync),
) -> Result<Found> {
    let walk = Walk::open(paths, cancel)?;
    let known = Known::new(library);
    let families = walk.families();
    let url = |at: usize| path_text(&walk.folders[at].path);
    let mut found = Found {
        roots: walk
            .roots
            .iter()
            .map(|root| Ok(path_text(root)?.to_owned()))
            .collect::<Result<_>>()?,
        ..Found::default()
    };
    let mut settled: HashSet<usize> = HashSet::new();
    let mut joined = Vec::new();
    let mut asked = Vec::new();
    for family in &families {
        let (head, parts) = (family[0], &family[1..]);
        let address = url(head)?;
        let whole = known.waiting.contains(address)
            || library
                .local_books
                .get(address)
                .is_some_and(|local| !local.folders.is_empty())
                && known.has(address);
        if whole {
            let pages = parts
                .iter()
                .map(|part| walk.folders[*part].pictures.len())
                .sum();
            if known.settled(address, Some(pages)) {
                settled.extend(parts);
                found.already += 1;
            } else {
                joined.push(family);
            }
        } else {
            let mut fresh = true;
            for part in parts {
                fresh &= !known.has(url(*part)?);
            }
            if fresh {
                asked.push(family);
            }
        }
    }
    let mut tasks = Vec::new();
    let mut folder_task = HashMap::new();
    for (i, folder) in walk.folders.iter().enumerate() {
        if folder.pictures.is_empty() || settled.contains(&i) {
            continue;
        }
        if known.settled(url(i)?, Some(folder.pictures.len()))
            && !joined.iter().any(|family| family[1..].contains(&i))
        {
            found.already += 1;
            continue;
        }
        folder_task.insert(i, tasks.len());
        tasks.push(Task {
            path: folder.path.clone(),
            root: folder.root,
            file: false,
            pictures: folder.pictures.clone(),
            strange: folder.strange,
        });
    }
    let mut recounted = Vec::new();
    for (path, _) in &walk.files {
        let address = path_text(path)?;
        if known.has(address) && !known.settled(address, None) {
            recounted.push(path);
        }
    }
    let counts = pooled(&recounted, cancel, |path| {
        Book::open(path, &LocalBook::default(), cancel)
            .ok()
            .map(|book| book.len())
    });
    check(cancel)?;
    let counts: HashMap<&PathBuf, usize> = recounted
        .into_iter()
        .zip(counts)
        .filter_map(|(path, count)| Some((path, count??)))
        .collect();
    for (path, root) in &walk.files {
        let address = path_text(path)?;
        if known.settled(address, counts.get(path).copied()) {
            found.already += 1;
            continue;
        }
        tasks.push(Task {
            path: path.clone(),
            root: *root,
            file: true,
            pictures: Vec::new(),
            strange: 0,
        });
    }
    let done = AtomicUsize::new(0);
    progress(0, tasks.len());
    let results = pooled(&tasks, cancel, |task| {
        let result = examine(task, &walk.roots, cancel);
        progress(done.fetch_add(1, Relaxed) + 1, tasks.len());
        result
    });
    check(cancel)?;
    found.unread = walk.unread;
    let mut examined: Vec<Option<FoundBook>> = Vec::new();
    for (task, result) in tasks.iter().zip(results) {
        examined.push(match result {
            Some(Ok(Examined { book, stacks })) => {
                for name in stacks {
                    found.unread.push(Unread {
                        root: path_text(&walk.roots[task.root])?.to_owned(),
                        name,
                        reason: "This TIFF holds several pages. Koma opens only the first.".into(),
                    });
                }
                Some(book)
            }
            Some(Err(e)) => {
                found.unread.push(Unread {
                    root: path_text(&walk.roots[task.root])?.to_owned(),
                    name: file_name(&task.path),
                    reason: e.to_string(),
                });
                None
            }
            None => None,
        });
    }
    let whole = |family: &[usize], examined: &[Option<FoundBook>]| -> Option<FoundBook> {
        let parts: Vec<_> = family[1..]
            .iter()
            .filter_map(|part| examined[*folder_task.get(part)?].as_ref())
            .collect();
        let head = &walk.folders[family[0]];
        (!parts.is_empty())
            .then(|| join(&head.path, &walk.roots[head.root], &parts).ok())
            .flatten()
    };
    for family in &joined {
        if let Some(book) = whole(family, &examined) {
            found.known.push(book);
        }
        for part in &family[1..] {
            if let Some(at) = folder_task.get(part) {
                examined[*at] = None;
            }
        }
    }
    let mut groups = Vec::new();
    for family in &asked {
        let parts: Vec<usize> = family[1..]
            .iter()
            .filter_map(|part| folder_task.get(part).copied())
            .filter(|at| examined[*at].is_some())
            .collect();
        if parts.len() > 1
            && let Some(book) = whole(family, &examined)
        {
            let head = &walk.folders[family[0]].path;
            let together = family[1..]
                .iter()
                .map(|part| &walk.folders[*part].path)
                .filter(|path| *path != head)
                .all(|path| plain_part(&file_name(path)));
            groups.push((book, parts, together));
        }
    }
    let grouped: HashSet<usize> = groups.iter().flat_map(|group| &group.1).copied().collect();
    let mut inside = vec![0; walk.folders.len()];
    for parent in walk.folders.iter().filter_map(|folder| folder.parent) {
        inside[parent] += 1;
    }
    for (i, folder) in walk.folders.iter().enumerate() {
        if let Some(at) = folder_task.get(&i)
            && !grouped.contains(at)
            && let Some(parent) = folder.parent
            && walk.folders[parent].pictures.is_empty()
            && plain_part(&file_name(&folder.path))
            && inside[parent] == 1
            && let Some(book) = &mut examined[*at]
        {
            title_from_parent(book, &walk.folders[parent].path)?;
        }
    }
    let mut places = HashMap::new();
    let mut order: Vec<usize> = (0..examined.len()).collect();
    order.sort_by(|a, b| {
        natural(
            &tasks[*a].path.to_string_lossy(),
            &tasks[*b].path.to_string_lossy(),
        )
    });
    for at in order {
        let Some(book) = examined[at].take() else {
            continue;
        };
        if known.has(&book.gallery.url) {
            found.known.push(book);
        } else {
            places.insert(at, found.books.len());
            found.books.push(book);
        }
    }
    found.groups = groups
        .into_iter()
        .map(|(whole, parts, together)| FoundGroup {
            whole,
            parts: parts.iter().map(|at| places[at]).collect(),
            together,
        })
        .collect();
    found.mark_twins(library);
    *LAST.lock().unwrap_or_else(|e| e.into_inner()) = None;
    Ok(found)
}

struct Title<'a> {
    twin: Twin,
    languages: Vec<String>,
    pages: usize,
    url: &'a str,
}

fn alike(book: &Gallery, other: &Title) -> bool {
    let languages = book.languages();
    book.url != other.url
        && (other.pages == 0
            || book.pages.abs_diff(other.pages) * 10 <= book.pages.max(other.pages))
        && (languages.is_empty()
            || other.languages.is_empty()
            || languages.iter().any(|name| other.languages.contains(name)))
}

impl Found {
    fn mark_twins(&mut self, library: &Library) {
        let mut titles: HashMap<String, Vec<Title>> = HashMap::new();
        for g in &library.entries {
            if let Some(key) = BookName::read(&g.title).key() {
                titles.entry(key).or_default().push(Title {
                    twin: Twin::Library(g.site),
                    languages: g.languages(),
                    pages: g.pages,
                    url: &g.url,
                });
            }
        }
        let galleries: Vec<Gallery> = self.books.iter().map(|book| book.gallery.clone()).collect();
        let twin = |g: &Gallery, titles: &HashMap<String, Vec<Title>>| {
            titles
                .get(&BookName::read(&g.title).key()?)?
                .iter()
                .find(|other| alike(g, other))
                .map(|other| other.twin)
        };
        for group in &mut self.groups {
            group.whole.twin = twin(&group.whole.gallery, &titles);
        }
        for (book, g) in self.books.iter_mut().zip(&galleries) {
            book.twin = twin(g, &titles);
            if let Some(key) = BookName::read(&g.title).key() {
                titles.entry(key).or_default().push(Title {
                    twin: Twin::Import,
                    languages: g.languages(),
                    pages: g.pages,
                    url: &g.url,
                });
            }
        }
    }

    pub fn merge(&mut self, other: Self, library: &Library) {
        let mut urls: HashSet<String> = self
            .books
            .iter()
            .map(|book| book.gallery.url.clone())
            .collect();
        let mut places = HashMap::new();
        for (i, book) in other.books.into_iter().enumerate() {
            if urls.insert(book.gallery.url.clone()) {
                places.insert(i, self.books.len());
                self.books.push(book);
            }
        }
        for mut group in other.groups {
            if group.parts.iter().all(|part| places.contains_key(part)) {
                for part in &mut group.parts {
                    *part = places[part];
                }
                self.groups.push(group);
            }
        }
        for root in other.roots {
            if !self.roots.contains(&root) {
                self.roots.push(root);
            }
        }
        for unread in other.unread {
            if !self.unread.contains(&unread) {
                self.unread.push(unread);
            }
        }
        self.known.extend(other.known);
        self.already += other.already;
        self.mark_twins(library);
    }
}
