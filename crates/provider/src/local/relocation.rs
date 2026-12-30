use super::*;

pub struct DownloadCopy {
    previous: String,
    old: PathBuf,
    source: PathBuf,
    destination: String,
    paths: HashMap<String, String>,
    pub files: usize,
}

fn idle(lib: &Library) -> Result<()> {
    ensure!(
        !lib.transfers.iter().any(|job| job.state.pending()),
        "Finish or cancel queued and paused downloads first."
    );
    Ok(())
}

pub fn switch_downloads(lib: &mut Library, directory: String) -> Result<()> {
    idle(lib)?;
    ensure!(
        directory.is_empty() || Path::new(&directory).is_absolute(),
        "Choose an absolute path."
    );
    lib.directory = directory;
    Ok(())
}

impl DownloadCopy {
    fn update(&self, value: &mut String) {
        if let Some(path) = self.paths.get(value) {
            value.clone_from(path);
        }
    }

    pub fn update_book(&self, book: &mut Gallery) {
        if book.site == Site::Local {
            self.update(&mut book.url);
            self.update(&mut book.cover);
        }
    }

    pub fn apply(&self, lib: &mut Library) -> Result<()> {
        ensure!(
            lib.directory == self.previous,
            "Downloads changed. Choose the folder again."
        );
        let mut ids = HashSet::new();
        for book in &lib.entries {
            ensure!(
                ids.insert(self.paths.get(&book.url).unwrap_or(&book.url)),
                "A book already exists at the destination. Library unchanged."
            );
        }
        ensure!(
            !lib.progress.keys().any(|id| self
                .paths
                .get(id)
                .is_some_and(|next| lib.progress.contains_key(next))),
            "A reading position already exists at the destination. Library unchanged."
        );
        switch_downloads(lib, self.destination.clone())?;
        for job in &mut lib.transfers {
            if job.folder == self.old || job.folder == self.source {
                job.folder = PathBuf::from(&self.destination);
            }
        }
        for book in &mut lib.entries {
            self.update_book(book);
        }
        let options = &mut lib.transfer_options;
        for record in &mut options.archives {
            self.update_book(&mut record.book);
        }
        for list in [
            &mut lib.favorites,
            &mut lib.history,
            &mut lib.later,
            &mut options.local_order,
        ] {
            for id in list {
                self.update(id);
            }
        }
        for folder in &mut lib.own_folders {
            for id in &mut folder.books {
                self.update(id);
            }
        }
        for (from, to) in &self.paths {
            if let Some(n) = lib.progress.remove(from) {
                lib.progress.insert(to.clone(), n);
            }
            if let Some(cover) = lib.covers.remove(from) {
                lib.covers.insert(to.clone(), cover);
            }
            if let Some(local) = lib.local_books.remove(from) {
                lib.local_books.insert(to.clone(), local);
            }
            if options.hidden_local.remove(from) {
                options.hidden_local.insert(to.clone());
            }
        }
        for (from, to) in &self.paths {
            lib.move_opened(from, to);
        }
        Ok(())
    }
}

pub(super) fn managed_file(name: &str) -> bool {
    let base = name
        .strip_suffix(".koma.json")
        .or_else(|| name.strip_suffix(".ComicInfo.xml"))
        .unwrap_or(name);
    let Some((stem, ext)) = base.rsplit_once('.') else {
        return false;
    };
    if !matches!(ext, "zip" | "cbz" | "torrent") {
        return false;
    }
    if let Some(id) = stem.strip_prefix("Koma-") {
        return id.len() == 16 && id.bytes().all(|b| b.is_ascii_hexdigit());
    }
    ["e-hentai.org", "exhentai.org", "nhentai.net"]
        .iter()
        .any(|host| {
            let Some(key) = stem.strip_prefix(host).and_then(|s| s.strip_prefix('-')) else {
                return false;
            };
            key.split(['-', '.'])
                .next()
                .is_some_and(|id| id.parse::<u64>().is_ok())
        })
}

fn compare(source: &Path, target: &Path, cancel: &AtomicBool) -> Result<()> {
    let msg = "A different file already exists in the destination. No files replaced.";
    let size = inspect(source)?.len();
    let metadata = inspect(target)?;
    ensure!(metadata.is_file() && metadata.len() == size, msg);
    let mut left = File::open(source)?;
    let mut right = File::open(target)?;
    let mut a = vec![0; 128 * 1024];
    let mut b = vec![0; a.len()];
    let mut remaining = size;
    while remaining > 0 {
        check(cancel)?;
        let n = remaining.min(a.len() as u64) as usize;
        left.read_exact(&mut a[..n])?;
        right.read_exact(&mut b[..n])?;
        ensure!(a[..n] == b[..n], msg);
        remaining -= n as u64;
    }
    ensure!(
        left.metadata()?.len() == size && right.metadata()?.len() == size,
        msg
    );
    Ok(())
}

fn copy_file(source: &Path, target: &Path, cancel: &AtomicBool) -> Result<()> {
    let folder = target.parent().context("Missing destination folder")?;
    ensure!(
        inspect(folder)?.is_dir() && fs::canonicalize(folder)? == folder,
        "Destination changed. Choose it again."
    );
    ensure!(
        inspect(source)?.is_file() && fs::canonicalize(source)? == source,
        "Source changed. Try again."
    );
    if target.try_exists()? {
        return compare(source, target, cancel);
    }
    let mut tmp = tempfile::NamedTempFile::new_in(folder)?;
    let mut input = File::open(source)?;
    let size = input.metadata()?.len();
    let mut buf = vec![0; 128 * 1024];
    let mut remaining = size;
    while remaining > 0 {
        check(cancel)?;
        let n = remaining.min(buf.len() as u64) as usize;
        input.read_exact(&mut buf[..n])?;
        tmp.write_all(&buf[..n])?;
        remaining -= n as u64;
    }
    tmp.as_file().sync_all()?;
    compare(source, tmp.path(), cancel)?;
    check(cancel)?;
    tmp.persist_noclobber(target).map_err(|e| e.error)?;
    Ok(())
}

pub fn copy_downloads(
    lib: &Library,
    default: &Path,
    destination: &Path,
    cancel: &AtomicBool,
) -> Result<DownloadCopy> {
    idle(lib)?;
    check(cancel)?;
    let old = if lib.directory.is_empty() {
        default.to_owned()
    } else {
        PathBuf::from(&lib.directory)
    };
    ensure!(
        old.is_absolute() && inspect(&old)?.is_dir(),
        "Reconnect your old downloads folder."
    );
    let source = fs::canonicalize(&old)?;
    let destination = writable_directory(destination)?;
    let to = Path::new(&destination);
    ensure!(
        !to.starts_with(&source) && !source.starts_with(to),
        "Choose a separate folder outside Downloads."
    );
    let mut paths = HashMap::new();
    let mut files = Vec::new();
    let mut folders = Vec::new();
    let mut bytes = 0;
    let known = lib
        .entries
        .iter()
        .filter(|g| {
            g.site == Site::Local
                && lib
                    .local_books
                    .get(&g.url)
                    .is_none_or(|local| local.folders.is_empty())
        })
        .map(|g| Path::new(&g.cover))
        .collect::<HashSet<_>>();
    for (i, entry) in fs::read_dir(&source)?.enumerate() {
        check(cancel)?;
        ensure!(i < MAX_SCAN_ITEMS, "Too many entries in Downloads.");
        let entry = entry?;
        let from = entry.path();
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        let partial = name.ends_with(".koma.part");
        let images = name.starts_with("Extracted-")
            || (known.contains(from.as_path()) && entry.file_type()?.is_dir());
        if !(partial
            || images
            || managed_file(name)
            || known.contains(from.as_path()) && archive(&from))
        {
            continue;
        }
        ensure!(safe_name(name), "Unsupported download name.");
        let target = to.join(name);
        let meta = inspect(&from)?;
        if partial || images {
            ensure!(meta.is_dir(), "Invalid download folder.");
            let mut pages = HashSet::new();
            for page in fs::read_dir(&from)? {
                check(cancel)?;
                let page = page?;
                let leaf = page.file_name();
                let Some(leaf) = leaf.to_str() else { continue };
                if !(images && image_name(leaf) || partial && leaf.ends_with(".page")) {
                    continue;
                }
                ensure!(
                    safe_name(leaf) && inspect(&page.path())?.is_file(),
                    "Invalid saved page."
                );
                ensure!(
                    pages.insert(leaf.to_owned()) && pages.len() <= MAX_ENTRIES,
                    "Too many saved pages."
                );
                files.push(page.path());
                bytes += page.path().as_os_str().len();
                ensure!(
                    bytes <= MAX_SCAN_PATH_BYTES && files.len() <= MAX_SCAN_ITEMS,
                    "Too many downloads."
                );
            }
            if target.try_exists()? {
                ensure!(
                    inspect(&target)?.is_dir(),
                    "Destination folder name is in use."
                );
                for child in fs::read_dir(&target)? {
                    let leaf = child?.file_name();
                    ensure!(
                        leaf.to_str().is_some_and(|s| pages.contains(s)),
                        "A different folder already exists here."
                    );
                }
            }
            folders.push(target.clone());
        } else {
            ensure!(meta.is_file(), "A download is not a regular file.");
            files.push(from.clone());
        }
        bytes += from.as_os_str().len() + target.as_os_str().len();
        ensure!(
            bytes <= MAX_SCAN_PATH_BYTES && files.len() <= MAX_SCAN_ITEMS,
            "Too many downloads."
        );
        paths.insert(path_text(&from)?.into(), path_text(&target)?.into());
    }
    for folder in folders {
        check(cancel)?;
        if !folder.try_exists()? {
            fs::create_dir(folder)?;
        }
    }
    for path in &files {
        check(cancel)?;
        copy_file(path, &to.join(path.strip_prefix(&source)?), cancel)?;
    }
    check(cancel)?;
    Ok(DownloadCopy {
        previous: lib.directory.clone(),
        old,
        source,
        destination,
        paths,
        files: files.len(),
    })
}
