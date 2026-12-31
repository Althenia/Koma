use super::*;
use ButtonKind::*;
use koma_desktop::{
    frame::grouped,
    pictures::size_text,
    saving::{REST, TURN},
};
use net::local::{self, Found, FoundBook, Twin};
use std::{
    cell::RefCell,
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
    time::SystemTime,
};
use storage::display_path;

const TAB: usize = 9;
const PAGES: usize = 15;
const COVER: &str = "cover-chooser";
const ORDER: &str = "import-order";
const PLACE: &str = "import-place";
const UNREAD_SHOWN: usize = 3;
const SHOWN_EVERY: Duration = Duration::from_millis(250);

pub(super) struct Import {
    picking: bool,
    looking: Option<Looking>,
    review: Option<Review>,
    chooser: Option<Chooser>,
    running: Option<(String, Arc<AtomicBool>)>,
    shown: Option<Instant>,
    report: Option<Report>,
    list: ListState,
    rows: Vec<Row>,
    shape: (usize, u32),
    root_books: RefCell<(usize, HashMap<String, usize>)>,
}

struct Looking {
    cancel: Arc<AtomicBool>,
    done: usize,
    total: usize,
    again: Option<String>,
    waiting: Vec<PathBuf>,
}

struct Report {
    name: String,
    added: usize,
    skipped: usize,
    failed: usize,
}

struct Chooser {
    book: Gallery,
    pick: Option<CoverPick>,
    choice: CoverChoice,
    first: usize,
    focus: FocusHandle,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Order {
    #[default]
    Folder,
    Title,
    Pages,
}

impl Order {
    const ALL: [Self; 3] = [Self::Folder, Self::Title, Self::Pages];

    fn label(self) -> &'static str {
        match self {
            Self::Folder => "Folder name",
            Self::Title => "Title",
            Self::Pages => "Most pages",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Shape {
    Apart,
    Together,
    Skip,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Spot {
    Whole(usize),
    Book(usize),
}

#[derive(Clone, PartialEq, Eq)]
enum Row {
    Questions,
    Question(Spot),
    Unread(usize),
    MoreUnread(usize),
    Ready,
    Books(Vec<usize>),
}

#[derive(Default)]
struct Review {
    found: Arc<Found>,
    shapes: Vec<Shape>,
    chosen: Vec<bool>,
    family: Vec<Option<usize>>,
    covers: HashMap<String, CoverChoice>,
    order: Order,
    copy: bool,
    questions: Vec<Spot>,
    ready: Vec<usize>,
    taken: Vec<Spot>,
    changed: bool,
}

impl Review {
    fn settle(&mut self) {
        self.questions = self.find_questions();
        self.ready = self.find_ready();
        self.taken = self.find_taken();
        self.changed = true;
    }

    fn show(&mut self, found: Found) {
        self.found = Arc::new(found);
        for book in &self.found.books[self.chosen.len()..] {
            self.chosen.push(book.twin.is_none());
        }
        for group in &self.found.groups[self.shapes.len()..] {
            self.shapes.push(if group.whole.twin.is_some() {
                Shape::Skip
            } else if group.together {
                Shape::Together
            } else {
                Shape::Apart
            });
        }
        self.family = vec![None; self.found.books.len()];
        for (at, group) in self.found.groups.iter().enumerate() {
            for part in &group.parts {
                self.family[*part] = Some(at);
            }
        }
        self.settle();
    }

    fn book(&self, spot: Spot) -> &FoundBook {
        match spot {
            Spot::Whole(at) => &self.found.groups[at].whole,
            Spot::Book(at) => &self.found.books[at],
        }
    }

    fn live(&self, at: usize) -> bool {
        self.family[at].is_none_or(|group| self.shapes[group] == Shape::Apart)
    }

    fn doubtful(&self, at: usize) -> bool {
        let book = &self.found.books[at];
        book.twin.is_some() || book.damaged > 0
    }

    fn find_questions(&self) -> Vec<Spot> {
        let books = |twins: bool| {
            (0..self.found.books.len())
                .filter(move |at| {
                    self.live(*at)
                        && self.doubtful(*at)
                        && self.found.books[*at].twin.is_some() == twins
                })
                .map(Spot::Book)
        };
        (0..self.found.groups.len())
            .map(Spot::Whole)
            .chain(books(false))
            .chain(books(true))
            .collect()
    }

    fn find_ready(&self) -> Vec<usize> {
        let mut ready: Vec<usize> = (0..self.found.books.len())
            .filter(|at| self.family[*at].is_none() && !self.doubtful(*at))
            .collect();
        let book = |at: &usize| &self.found.books[*at].gallery;
        match self.order {
            Order::Folder => (),
            Order::Title => ready.sort_by_cached_key(|at| book(at).title.to_lowercase()),
            Order::Pages => ready.sort_by_key(|at| std::cmp::Reverse(book(at).pages)),
        }
        ready
    }

    fn find_taken(&self) -> Vec<Spot> {
        let wholes = (0..self.found.groups.len())
            .filter(|at| self.shapes[*at] == Shape::Together)
            .map(Spot::Whole);
        let books = (0..self.found.books.len())
            .filter(|at| self.live(*at) && self.chosen[*at])
            .map(Spot::Book);
        wholes.chain(books).collect()
    }

    fn twins_left(&self) -> usize {
        let books = (0..self.found.books.len())
            .filter(|at| {
                self.live(*at) && !self.chosen[*at] && self.found.books[*at].twin.is_some()
            })
            .count();
        books
            + self
                .shapes
                .iter()
                .filter(|shape| **shape == Shape::Skip)
                .count()
    }

    fn current(&self, url: &str) -> Option<&FoundBook> {
        let group = self
            .found
            .groups
            .iter()
            .position(|group| group.whole.gallery.url == url);
        if let Some(at) = group
            && self.shapes[at] != Shape::Apart
        {
            return Some(&self.found.groups[at].whole);
        }
        self.found
            .books
            .iter()
            .find(|book| book.gallery.url == url)
            .or_else(|| group.map(|at| &self.found.groups[at].whole))
    }

    fn cover(&self, url: &str) -> Option<CoverChoice> {
        let book = self.current(url)?;
        Some(
            self.covers
                .get(url)
                .copied()
                .unwrap_or_else(|| CoverChoice::page(book.pick.page)),
        )
    }

    fn describe(&self) {
        let urls: HashSet<&str> = self
            .found
            .books
            .iter()
            .map(|book| book.gallery.url.as_str())
            .collect();
        let wholes = self
            .found
            .groups
            .iter()
            .zip(&self.shapes)
            .filter(|(group, shape)| {
                **shape != Shape::Apart || !urls.contains(group.whole.gallery.url.as_str())
            })
            .map(|(group, _)| &group.whole);
        local::describe(
            self.found
                .books
                .iter()
                .chain(wholes)
                .map(|book| (book.gallery.url.as_str(), &book.local)),
        );
    }

    fn rows(&self, columns: usize) -> Vec<Row> {
        let unread = self.found.unread.len();
        let mut rows = Vec::new();
        if !self.questions.is_empty() || unread > 0 {
            rows.push(Row::Questions);
        }
        rows.extend(self.questions.iter().copied().map(Row::Question));
        rows.extend((0..unread.min(UNREAD_SHOWN)).map(Row::Unread));
        if unread > UNREAD_SHOWN {
            rows.push(Row::MoreUnread(unread - UNREAD_SHOWN));
        }
        if !self.ready.is_empty() {
            rows.push(Row::Ready);
        }
        rows.extend(
            self.ready
                .chunks(columns)
                .map(|books| Row::Books(books.to_vec())),
        );
        rows
    }
}

impl Import {
    pub(super) fn new() -> Self {
        Self {
            picking: false,
            looking: None,
            review: None,
            chooser: None,
            running: None,
            shown: None,
            report: None,
            list: ListState::new(0, ListAlignment::Top, px(400.)),
            rows: Vec::new(),
            shape: (0, 0),
            root_books: RefCell::default(),
        }
    }
}

impl Drop for Import {
    fn drop(&mut self) {
        let looking = self.looking.as_ref().map(|looking| &looking.cancel);
        for cancel in looking
            .into_iter()
            .chain(self.running.as_ref().map(|(_, cancel)| cancel))
        {
            cancel.store(true, Ordering::Relaxed);
        }
    }
}

fn root_name(path: &str) -> String {
    Path::new(path).file_name().map_or_else(
        || path.to_owned(),
        |name| name.to_string_lossy().into_owned(),
    )
}

fn due(last: &mut Option<Instant>, every: Duration) -> bool {
    let due = last.is_none_or(|at| at.elapsed() >= every);
    if due {
        *last = Some(Instant::now());
    }
    due
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |time| time.as_secs() as i64)
}

fn listed(numbers: &[usize], and: &str) -> String {
    let words: Vec<String> = numbers.iter().map(ToString::to_string).collect();
    match words.split_last() {
        Some((last, before)) if !before.is_empty() => {
            format!("{} {and} {last}", before.join(", "))
        }
        _ => words.concat(),
    }
}

impl Desk {
    fn many(&self, n: usize, one: &'static str, other: &'static str) -> String {
        self.tr(if n == 1 { one } else { other })
            .replace("{n}", &grouped(n))
    }

    pub(super) fn start_imports(&mut self, cx: &mut Context<Self>) {
        let waiting = self
            .lib
            .imports
            .iter()
            .flat_map(|job| job.waiting.iter().chain(&job.failed))
            .map(|book| (book.gallery.url.as_str(), &book.local));
        let kept = self
            .lib
            .local_books
            .iter()
            .map(|(url, local)| (url.as_str(), local));
        local::describe(waiting.chain(kept));
        self.apply_picture_limit(cx);
        self.run_imports(cx);
        self.recount_older_books(cx);
    }

    fn recount_active(&mut self) {
        if let Some(active) = &mut self.active
            && active.site == Site::Local
            && let Some(book) = self.lib.entries.iter().find(|book| book.url == active.url)
        {
            active.pages = book.pages;
            self.page = self.page.min(book.pages);
        }
    }

    fn recount_older_books(&mut self, cx: &mut Context<Self>) {
        let books: Vec<Gallery> = self
            .lib
            .entries
            .iter()
            .filter(|book| {
                book.site == Site::Local
                    && book.url == book.cover
                    && !self.lib.covers.contains_key(&book.url)
            })
            .cloned()
            .collect();
        if books.is_empty() || self.protected {
            return;
        }
        let (tx, rx) = async_channel::bounded(1);
        let work = cx.background_spawn(async move {
            for book in books {
                if let Ok((pages, pick)) = local::recount(&book)
                    && tx.send((book.url, pages, pick)).await.is_err()
                {
                    break;
                }
            }
        });
        cx.spawn(async move |this, cx| {
            while let Ok((url, pages, pick)) = rx.recv().await {
                let counted = this.update(cx, |s, cx| {
                    if s.lib.covers.contains_key(&url) {
                        return;
                    }
                    s.lib.refresh_local(
                        &url,
                        pages,
                        LocalBook::default(),
                        CoverChoice::page(pick.page),
                    );
                    s.save();
                    s.clear_book_images(&url, cx);
                    s.recount_active();
                    if due(&mut s.import.shown, SHOWN_EVERY) {
                        s.invalidate();
                        cx.notify();
                    }
                });
                if counted.is_err() {
                    break;
                }
            }
            work.await;
            let _ = this.update(cx, |s, cx| {
                s.invalidate();
                s.save();
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn cover_choice(&self, url: &str) -> CoverChoice {
        self.import
            .review
            .as_ref()
            .and_then(|review| review.cover(url))
            .or_else(|| {
                self.lib
                    .imports
                    .iter()
                    .flat_map(|job| job.waiting.iter().chain(&job.failed))
                    .find(|book| book.gallery.url == url)
                    .map(|book| book.cover)
            })
            .or_else(|| self.lib.covers.get(url).copied())
            .unwrap_or_default()
    }

    pub(super) fn import_paths(
        &mut self,
        paths: Vec<PathBuf>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if paths.is_empty() || self.lock.locked() {
            return;
        }
        if self.tab != TAB || self.active.is_some() {
            self.navigate(TAB, cx);
        }
        self.focus.focus(w, cx);
        self.look_through(paths, None, cx);
    }

    fn look_through(&mut self, paths: Vec<PathBuf>, again: Option<String>, cx: &mut Context<Self>) {
        if self.protected {
            self.status = "Recover the library first. Then import your books.".into();
            return;
        }
        if let Some(looking) = &mut self.import.looking {
            looking.waiting.extend(paths);
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.import.looking = Some(Looking {
            cancel: cancel.clone(),
            done: 0,
            total: 0,
            again,
            waiting: Vec::new(),
        });
        let copy = self.writer.copy();
        let stopped = cancel.clone();
        let (tx, rx) = async_channel::bounded(1);
        let work = cx.background_spawn(async move {
            let result = match copy.recv().await {
                Ok(lib) => local::look(&paths, &lib, &cancel, &|done, total| {
                    let _ = tx.force_send((done, total));
                }),
                Err(_) => Err(anyhow::anyhow!("Could not read the library. Try again.")),
            };
            drop(tx);
            (paths, result)
        });
        cx.spawn(async move |this, cx| {
            while let Ok((done, total)) = rx.recv().await {
                let shown = this.update(cx, |s, cx| {
                    if let Some(looking) = &mut s.import.looking {
                        looking.done = looking.done.max(done);
                        looking.total = total;
                        cx.notify();
                    }
                });
                if shown.is_err() {
                    break;
                }
                cx.background_executor().timer(SHOWN_EVERY).await;
            }
            let (paths, result) = work.await;
            let mut known = result
                .as_ref()
                .map_or(&[][..], |found| found.known.as_slice());
            while !known.is_empty() && !stopped.load(Ordering::Relaxed) {
                let Ok(done) = this.update(cx, |s, _| s.refresh_known(known)) else {
                    return;
                };
                known = &known[done..];
                cx.background_executor().timer(REST).await;
            }
            let Ok(open) = this.update(cx, |s, _| {
                let review = s.import.review.as_ref()?;
                Some((review.found.clone(), s.writer.copy()))
            }) else {
                return;
            };
            let result = match (result, open) {
                (Ok(found), Some((open, copy))) if !found.books.is_empty() => {
                    cx.background_spawn(async move {
                        let lib = copy.recv().await.map_err(|_| {
                            anyhow::anyhow!("Could not read the library. Try again.")
                        })?;
                        let mut all = Found::clone(&open);
                        all.merge(found.clone(), &lib);
                        anyhow::Ok((found, Some(all)))
                    })
                    .await
                }
                (result, _) => result.map(|found| (found, None)),
            };
            if stopped.load(Ordering::Relaxed) {
                return;
            }
            let _ = this.update(cx, |s, cx| {
                s.looked(paths, result, cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn refresh_known(&mut self, books: &[FoundBook]) -> usize {
        let until = Instant::now() + TURN;
        let mut done = 0;
        for book in books {
            self.lib.refresh_local(
                &book.gallery.url,
                book.gallery.pages,
                book.local.clone(),
                CoverChoice::page(book.pick.page),
            );
            done += 1;
            if Instant::now() >= until {
                break;
            }
        }
        self.save();
        done
    }

    fn looked(
        &mut self,
        paths: Vec<PathBuf>,
        result: anyhow::Result<(Found, Option<Found>)>,
        cx: &mut Context<Self>,
    ) {
        let Some(looking) = self.import.looking.take() else {
            return;
        };
        match result {
            Err(e) => self.status = e.to_string(),
            Ok((found, all)) => {
                local::describe(
                    found
                        .known
                        .iter()
                        .map(|book| (book.gallery.url.as_str(), &book.local)),
                );
                let urls = found
                    .known
                    .iter()
                    .map(|book| book.gallery.url.as_str())
                    .collect();
                self.clear_books_images(&urls, cx);
                self.recount_active();
                if looking.again.is_some() {
                    for path in &paths {
                        self.remember_root(&path.to_string_lossy(), &found);
                    }
                }
                self.invalidate();
                self.save();
                self.take_found(found, all, looking.again, cx);
            }
        }
        if !looking.waiting.is_empty() {
            self.look_through(looking.waiting, None, cx);
        }
    }

    fn remember_root(&mut self, root: &str, found: &Found) {
        let unread = found
            .unread
            .iter()
            .filter(|unread| unread.root == root)
            .count();
        self.lib.remember_root(root, Looked { at: now(), unread });
    }

    fn take_found(
        &mut self,
        found: Found,
        all: Option<Found>,
        again: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if found.books.is_empty() {
            let known = found.already + found.known.len();
            if known > 0 && again.is_none() {
                for root in found.roots.clone() {
                    self.remember_root(&root, &found);
                }
                self.save();
            }
            self.status = if known > 0 {
                self.many(
                    known,
                    "Nothing new. The book there is already in your library.",
                    "Nothing new. The {n} books there are already in your library.",
                )
            } else if let Some(unread) = found.unread.first() {
                format!("{}: {}", unread.name, unread.reason)
            } else {
                self.tr("No pictures, ZIP or CBZ files were found there.")
                    .to_owned()
            };
            return;
        }
        let new = found.books.len();
        let review = self.import.review.get_or_insert_default();
        review.show(all.unwrap_or(found));
        review.describe();
        if self.tab == TAB {
            return;
        }
        if again.is_some() && self.place() == Place::Settings {
            self.navigate(TAB, cx);
        } else {
            self.status = self.many(
                new,
                "1 new book is waiting under Import.",
                "{n} new books are waiting under Import.",
            );
        }
    }

    fn pick_paths(&mut self, files: bool, cx: &mut Context<Self>) {
        if self.import.picking {
            return;
        }
        self.import.picking = true;
        let prompt = if files {
            "Choose ZIP or CBZ files"
        } else {
            "Choose folders"
        };
        let selection = cx.prompt_for_paths(PathPromptOptions {
            files,
            directories: !files,
            multiple: true,
            prompt: Some(self.tr(prompt).into()),
        });
        cx.spawn(async move |this, cx| {
            let picked = selection.await;
            let _ = this.update(cx, |s, cx| {
                s.import.picking = false;
                match picked {
                    Ok(Ok(Some(paths))) if !paths.is_empty() => s.look_through(paths, None, cx),
                    Ok(Ok(_)) => (),
                    _ => s.status = "Could not open the file picker. Try again.".into(),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn stop_looking(&mut self) {
        if let Some(looking) = self.import.looking.take() {
            looking.cancel.store(true, Ordering::Relaxed);
        }
    }

    fn cancel_review(&mut self, cx: &mut Context<Self>) {
        self.stop_looking();
        if let Some(review) = self.import.review.take() {
            let urls = review
                .found
                .books
                .iter()
                .chain(review.found.groups.iter().map(|group| &group.whole))
                .map(|book| book.gallery.url.as_str())
                .collect();
            self.clear_books_images(&urls, cx);
        }
    }

    fn found_name(&self, roots: &[String]) -> String {
        match roots {
            [root] => root_name(root),
            _ => self.many(roots.len(), "{n} folder", "{n} folders"),
        }
    }

    fn begin_import(&mut self, cx: &mut Context<Self>) {
        let Some(review) = self
            .import
            .review
            .take_if(|review| !review.taken.is_empty())
        else {
            return;
        };
        self.stop_looking();
        let books = review
            .taken
            .iter()
            .map(|spot| {
                let book = review.book(*spot);
                ImportBook {
                    gallery: book.gallery.clone(),
                    local: book.local.clone(),
                    cover: review
                        .covers
                        .get(&book.gallery.url)
                        .copied()
                        .unwrap_or_else(|| CoverChoice::page(book.pick.page)),
                }
            })
            .collect();
        for root in &review.found.roots {
            self.remember_root(root, &review.found);
        }
        self.lib.imports.push(ImportJob::new(
            self.found_name(&review.found.roots),
            books,
            review.twins_left(),
            review.copy,
        ));
        self.import.report = None;
        self.save();
        self.navigate(Place::Downloads.tab(), cx);
        self.run_imports(cx);
    }

    pub(super) fn run_imports(&mut self, cx: &mut Context<Self>) {
        if self.import.running.is_some() || self.protected || self.storage.moving() {
            return;
        }
        let Some((book, copy)) = self.lib.next_import() else {
            return;
        };
        let g = book.gallery.clone();
        let url = g.url.clone();
        let folder = copy.then(|| self.downloads_dir());
        let cancel = Arc::new(AtomicBool::new(false));
        self.import.running = Some((url.clone(), cancel.clone()));
        let work = cx.background_spawn(async move { local::admit(&g, folder.as_deref(), &cancel) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |s, cx| {
                if s.imported(&url, result, cx) {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn imported(
        &mut self,
        url: &str,
        result: anyhow::Result<Gallery>,
        cx: &mut Context<Self>,
    ) -> bool {
        let stopped = self
            .import
            .running
            .take()
            .is_some_and(|(_, cancel)| cancel.load(Ordering::Relaxed));
        if stopped && result.is_err() {
            self.invalidate();
            self.run_imports(cx);
            return true;
        }
        let full = result.as_ref().is_err_and(|e| {
            e.chain().any(|cause| {
                cause
                    .downcast_ref::<std::io::Error>()
                    .is_some_and(|e| e.kind() == std::io::ErrorKind::StorageFull)
            })
        });
        if full {
            if let Some(job) = self.lib.imports.iter_mut().find(|job| {
                job.waiting
                    .first()
                    .is_some_and(|book| book.gallery.url == url)
            }) {
                job.paused = true;
                job.problem = "The disk is full. Finished books are safe.".into();
            }
            self.invalidate();
            self.save();
            self.run_imports(cx);
            return true;
        }
        let added = result.is_ok();
        let finished = self.lib.finish_import(url, result.ok());
        if added {
            self.media.hold(url);
        }
        if let Some(job) = &finished {
            self.import.report = Some(Report {
                name: job.name.clone(),
                added: job.done(),
                skipped: job.skipped,
                failed: job.failed.len(),
            });
            self.refresh_offline();
        }
        self.save();
        let shown = due(&mut self.import.shown, SHOWN_EVERY) || finished.is_some();
        if shown {
            self.invalidate();
        }
        self.run_imports(cx);
        shown
    }

    pub(super) fn import_running(&self) -> Option<(usize, usize)> {
        let (done, total) = self
            .lib
            .imports
            .iter()
            .filter(|job| !job.paused && !job.waiting.is_empty())
            .fold((0, 0), |(done, total), job| {
                (done + job.done(), total + job.total)
            });
        (total > 0).then_some((done, total))
    }

    fn change_import(&mut self, change: impl FnOnce(&mut Vec<ImportJob>), cx: &mut Context<Self>) {
        change(&mut self.lib.imports);
        if let Some((url, cancel)) = &self.import.running {
            let next = self.lib.next_import();
            if next.is_none_or(|(book, _)| book.gallery.url != *url) {
                cancel.store(true, Ordering::Relaxed);
            }
        }
        self.save();
        self.run_imports(cx);
    }

    fn show_imported(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.navigate(Place::Library.tab(), cx);
        self.query = Query {
            source: Some(Site::Local),
            ..Query::default()
        };
        self.input.update(cx, |field, cx| field.set("", w, cx));
        self.lib.sort = SortOrder::Recent;
        self.invalidate();
        self.focus.focus(w, cx);
    }

    pub(super) fn import_note(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let report = self.import.report.as_ref()?;
        let t = self.theme();
        let text = self
            .many(
                report.added,
                "1 book imported from {name}",
                "{n} books imported from {name}",
            )
            .replace("{name}", &report.name);
        let mut more = Vec::new();
        if report.skipped > 0 {
            more.push(self.many(
                report.skipped,
                "1 skipped, you already had it.",
                "{n} skipped, you already had them.",
            ));
        }
        if report.failed > 0 {
            more.push(self.many(
                report.failed,
                "1 could not be read.",
                "{n} could not be read.",
            ));
        }
        more.push(self.tr("All can be read without internet.").to_owned());
        Some(
            div()
                .id("import-note")
                .role(Role::Status)
                .flex()
                .items_center()
                .w_full()
                .h(px(46.))
                .mt(px(2.))
                .flex_shrink_0()
                .gap(px(22.))
                .border_t_1()
                .border_b_1()
                .border_color(rgb(t.rule))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(rgb(t.accent))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(text),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(rgb(t.second))
                        .child(more.join(" ")),
                )
                .child(self.icon_button(
                    cx,
                    "close-import-note",
                    Icon::Close,
                    "Close",
                    |s, _, _| s.import.report = None,
                ))
                .into_any_element(),
        )
    }

    pub(super) fn import_row(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let t = self.theme();
        let jobs = &self.lib.imports;
        let at = jobs
            .iter()
            .position(|job| !job.paused && !job.waiting.is_empty())
            .unwrap_or(0);
        let Some(job) = jobs.get(at) else {
            return self.finished_row(cx);
        };
        let failed = job.waiting.is_empty();
        let (state, ink, note) = if failed {
            (
                "Some books could not be read",
                t.coral,
                self.many(
                    job.failed.len(),
                    "1 book failed. The others are in your library.",
                    "{n} books failed. The others are in your library.",
                ),
            )
        } else {
            let note = self
                .many(
                    job.total,
                    "{done} of 1 book, ready to read",
                    "{done} of {n} books, ready to read",
                )
                .replace("{done}", &grouped(job.done()));
            match (job.paused, job.problem.is_empty()) {
                (true, true) => ("Paused", t.amber, note),
                (true, false) => (
                    "Stopped",
                    t.coral,
                    koma_desktop::locale::Locale::from_code(&self.lib.locale)
                        .say(&job.problem)
                        .into_owned(),
                ),
                _ => ("Importing", t.accent, note),
            }
        };
        let actions = if failed {
            vec![
                self.action(
                    cx,
                    "import-retry",
                    Secondary,
                    Icon::Refresh,
                    "Try again",
                    move |s, _, cx| s.change_import(move |jobs| jobs[at].try_again(), cx),
                ),
                self.button(
                    cx,
                    "import-drop-failed",
                    Quiet,
                    "Leave out",
                    move |s, _, cx| {
                        s.change_import(
                            move |jobs| {
                                jobs.remove(at);
                            },
                            cx,
                        );
                    },
                ),
            ]
        } else if job.paused {
            vec![
                self.action(
                    cx,
                    "import-continue",
                    Quiet,
                    Icon::Play,
                    "Go on",
                    move |s, _, cx| {
                        s.change_import(
                            move |jobs| {
                                jobs[at].paused = false;
                                jobs[at].problem.clear();
                            },
                            cx,
                        );
                    },
                ),
                self.button(cx, "import-stop", Quiet, "Stop", move |s, _, cx| {
                    s.change_import(
                        move |jobs| {
                            jobs.remove(at);
                        },
                        cx,
                    );
                }),
            ]
        } else {
            vec![self.action(
                cx,
                "import-pause",
                Quiet,
                Icon::Pause,
                "Pause",
                move |s, _, cx| s.change_import(move |jobs| jobs[at].paused = true, cx),
            )]
        };
        Some(self.job_row(
            &job.name,
            &job.faces,
            progress_cells(job.done(), job.total, ink, t),
            (state, ink, note),
            actions,
        ))
    }

    fn finished_row(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let report = self.import.report.as_ref()?;
        let t = self.theme();
        let faces: Vec<Gallery> = self
            .lib
            .entries
            .iter()
            .rev()
            .filter(|book| book.site == Site::Local)
            .take(4)
            .cloned()
            .collect();
        let note = self.many(
            report.added,
            "1 book, ready to read",
            "{n} books, ready to read",
        );
        Some(self.job_row(
            &report.name,
            &faces,
            progress_cells(report.added, report.added, t.edge, t),
            ("Finished", t.second, note),
            vec![self.action(
                cx,
                "import-show",
                Quiet,
                Icon::Read,
                "Show",
                Self::show_imported,
            )],
        ))
    }

    fn job_row(
        &self,
        name: &str,
        faces: &[Gallery],
        cells: Div,
        (state, ink, note): (&'static str, u32, String),
        actions: Vec<AnyElement>,
    ) -> AnyElement {
        let t = self.theme();
        let narrow = self.narrow();
        let named = column().child(title(name.to_owned()).truncate()).child(
            div()
                .truncate()
                .text_color(rgb(t.second))
                .child(self.this_computer("Import from this Mac", "Import from this PC")),
        );
        div()
            .id("import-job")
            .role(Role::Group)
            .aria_label(format!("{name}, {}, {note}", self.tr(state)))
            .flex()
            .items_center()
            .w_full()
            .h(px(98.))
            .flex_shrink_0()
            .gap(px(if narrow { 16. } else { 24. }))
            .border_b_1()
            .border_color(rgb(t.rule))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .content_start()
                    .w(px(56.))
                    .h(px(84.))
                    .flex_shrink_0()
                    .gap(px(2.))
                    .children(faces.iter().map(|book| self.cover(book, 27., 41.))),
            )
            .map(|d| {
                if narrow {
                    d.child(named.flex_1().gap(px(6.)).child(cells))
                } else {
                    d.child(named.w(px(330.)).flex_shrink_1())
                        .child(div().flex_1().min_w(px(80.)).child(cells))
                }
            })
            .child(
                column()
                    .w(px(if narrow { 190. } else { 250. }))
                    .flex_shrink_0()
                    .child(
                        div()
                            .truncate()
                            .text_color(rgb(ink))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(self.tr(state)),
                    )
                    .child(
                        meta(note, t)
                            .w_full()
                            .min_h(px(19.))
                            .when(ink != t.coral, |d| d.truncate())
                            .when(ink == t.coral, |d| d.line_clamp(2)),
                    ),
            )
            .child(
                column()
                    .w(px(124.))
                    .flex_shrink_0()
                    .items_end()
                    .children(actions),
            )
            .into_any_element()
    }

    fn this_computer(&self, mac: &'static str, pc: &'static str) -> &'static str {
        self.tr(if cfg!(target_os = "macos") { mac } else { pc })
    }

    fn look_again(&mut self, root: String, cx: &mut Context<Self>) {
        self.look_through(vec![PathBuf::from(&root)], Some(root), cx);
    }

    fn books_under(&self, root: &str) -> usize {
        let mut counted = self.import.root_books.borrow_mut();
        if counted.0 != self.lib.entries.len() {
            *counted = (self.lib.entries.len(), HashMap::new());
        }
        *counted.1.entry(root.to_owned()).or_insert_with(|| {
            self.lib
                .entries
                .iter()
                .filter(|book| book.site == Site::Local && Path::new(&book.url).starts_with(root))
                .count()
        })
    }

    fn root_hint(&self, root: &str) -> String {
        if self.import.looking.as_ref().is_some_and(|looking| {
            looking.again.as_deref() == Some(root)
                || looking.waiting.iter().any(|path| path == Path::new(root))
        }) {
            return self.tr("Koma is looking through it now").to_owned();
        }
        let books = self.books_under(root);
        let books = self.many(books, "1 book", "{n} books");
        let Some(looked) = self.lib.looked.get(root) else {
            return books;
        };
        if looked.unread > 0 {
            let unread = self.many(
                looked.unread,
                "1 file could not be read",
                "{n} files could not be read",
            );
            return format!("{books}, {unread}");
        }
        let day = |at: i64| {
            let stamp = self.lib.maintenance.timestamp(at);
            stamp.split(' ').next().unwrap_or_default().to_owned()
        };
        let date = day(looked.at);
        let when = if date == day(now()) {
            self.tr("looked through today").to_owned()
        } else if date == day(now() - 86_400) {
            self.tr("looked through yesterday").to_owned()
        } else {
            self.tr("looked through on {date}").replace("{date}", &date)
        };
        format!("{books}, {when}")
    }

    pub(super) fn import_sources(&self, cx: &Context<Self>) -> AnyElement {
        let t = self.theme();
        column()
            .w_full()
            .children(self.lib.scan_roots.iter().map(|root| {
                let again = root.clone();
                let forget = root.clone();
                let control = row()
                    .gap(px(18.))
                    .child(self.button(
                        cx,
                        format!("import-again-{root}"),
                        Secondary,
                        "Look again",
                        move |s, _, cx| s.look_again(again.clone(), cx),
                    ))
                    .child(self.button(
                        cx,
                        format!("import-forget-{root}"),
                        Secondary,
                        "Forget",
                        move |s, _, _| {
                            s.lib.forget_root(&forget);
                            s.save();
                        },
                    ));
                status_row(
                    format!("import-scan-{root}"),
                    display_path(root),
                    self.root_hint(root),
                    control.into_any_element(),
                    t,
                )
            }))
            .into_any_element()
    }

    pub(super) fn render_import(&mut self, w: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if self.import.review.is_some() {
            self.render_review(w, cx)
        } else {
            self.render_start(cx)
        }
    }

    fn import_head(&self, end: AnyElement) -> Div {
        let t = self.theme();
        div()
            .flex()
            .items_center()
            .h(px(56.))
            .mx(px(self.pad()))
            .flex_shrink_0()
            .gap(px(14.))
            .border_b_1()
            .border_color(rgb(t.edge))
            .child(Icon::Download.draw(22., t.ink))
            .child(
                div()
                    .id("import-title")
                    .role(Role::Heading)
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(22.))
                    .line_height(px(30.))
                    .child(self.this_computer("Import from this Mac", "Import from this PC")),
            )
            .child(div().flex_shrink_0().text_color(rgb(t.second)).child(end))
    }

    fn render_start(&self, cx: &Context<Self>) -> AnyElement {
        let t = self.theme();
        let narrow = self.narrow();
        let height = if narrow {
            420.
        } else {
            (self.viewport.1 - 248.).max(420.)
        };
        let (big, text, more) = match &self.import.looking {
            Some(looking) => {
                let text = if looking.total == 0 {
                    self.tr("Koma goes through all folders inside and changes nothing.")
                        .to_owned()
                } else {
                    self.many(
                        looking.total,
                        "{done} of 1 book checked. Your files stay as they are.",
                        "{done} of {n} books checked. Your files stay as they are.",
                    )
                    .replace("{done}", &grouped(looking.done))
                };
                (
                    "Looking through your folders",
                    text,
                    column()
                        .w_full()
                        .max_w(px(560.))
                        .gap(px(18.))
                        .child(progress_cells(looking.done, looking.total, t.accent, t))
                        .child(div().flex().child(self.button(
                            cx,
                            "stop-looking",
                            Secondary,
                            "Stop",
                            |s, _, _| s.stop_looking(),
                        ))),
                )
            }
            None => (
                "Drop your folders here",
                self.tr("Bring as many as you like, or one big folder with everything in it. Koma looks through all folders inside.")
                    .to_owned(),
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_x(px(26.))
                    .gap_y(px(8.))
                    .child(self.action(
                        cx,
                        "choose-folders",
                        Primary,
                        Icon::Plus,
                        "Choose folders",
                        |s, _, cx| s.pick_paths(false, cx),
                    ))
                    .child(self.button(
                        cx,
                        "choose-files",
                        Secondary,
                        "Choose ZIP or CBZ files",
                        |s, _, cx| s.pick_paths(true, cx),
                    )),
            ),
        };
        let left = tone(t, (180., 0.7))
            .h(px(height))
            .min_w_0()
            .flex()
            .flex_col()
            .justify_end()
            .p(px(if narrow { 36. } else { 52. }))
            .child(
                div()
                    .absolute()
                    .top(px(12.))
                    .left(px(12.))
                    .right(px(12.))
                    .bottom(px(12.))
                    .border_2()
                    .border_dashed()
                    .border_color(rgb(t.edge)),
            )
            .child(heading(big, if narrow { 34. } else { 44. }))
            .child(
                div()
                    .mt(px(14.))
                    .max_w(px(560.))
                    .min_h(px(48.))
                    .when(self.import.looking.is_some(), |d| d.line_clamp(2))
                    .text_size(px(16.))
                    .line_height(px(24.))
                    .text_color(rgb(t.second))
                    .child(text),
            )
            .child(div().mt(px(26.)).child(more));
        let fact = |head: &'static str, text: &'static str| {
            div()
                .py(px(18.))
                .border_b_1()
                .border_color(rgb(t.rule))
                .child(heading(head, 20.))
                .child(
                    div()
                        .mt(px(4.))
                        .text_color(rgb(t.second))
                        .child(self.tr(text)),
                )
        };
        let right = column()
            .child(fact(
                "Every folder of pictures is a book",
                "Pages are put in order, so 2 comes before 10.",
            ))
            .child(fact(
                "The cover is picked for you",
                "Koma skips blank and text pages. You can choose another one.",
            ))
            .child(fact(
                "Title and artist come from the folder name",
                "[ito haru] Night Train Over the Ridge [English]",
            ))
            .when(!self.lib.scan_roots.is_empty(), |d| {
                d.child(heading("Imported before", 18.).mt(px(28.)).mb(px(2.)))
                    .child(self.import_sources(cx))
            });
        let back = self.button(
            cx,
            "import-back",
            Quiet,
            "Back to the library",
            |s, w, cx| {
                s.navigate(Place::Library.tab(), cx);
                s.focus.focus(w, cx);
            },
        );
        column()
            .size_full()
            .child(self.import_head(back))
            .child(
                div()
                    .id("import-start")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px(px(self.pad()))
                    .pt(px(24.))
                    .pb(px(24.))
                    .child(
                        div()
                            .flex()
                            .w_full()
                            .when(narrow, |d| d.flex_col().gap(px(12.)))
                            .when(!narrow, |d| d.items_start().gap(px(44.)))
                            .child(left.when(!narrow, |d| d.flex_basis(px(0.)).flex_grow(1.45)))
                            .child(right.when(!narrow, |d| d.flex_basis(px(0.)).flex_grow(1.))),
                    ),
            )
            .into_any_element()
    }

    fn import_columns(&self) -> (usize, f32) {
        let width = self.viewport.0 - 2. * self.pad();
        let columns = ((width + 8.) / 160.).floor().max(2.);
        (columns as usize, (width + 8.) / columns - 8.)
    }

    fn render_review(&mut self, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme();
        let (columns, _) = self.import_columns();
        let Some(review) = &mut self.import.review else {
            return div().into_any_element();
        };
        let shape = (columns, self.viewport.0 as u32);
        if std::mem::take(&mut review.changed) || self.import.shape != shape {
            let rows = review.rows(columns);
            if self.import.rows != rows || self.import.shape != shape {
                let place = self.import.list.logical_scroll_top();
                self.import.list.reset(rows.len());
                if place.item_ix < rows.len() {
                    self.import.list.scroll_to(place);
                }
                self.import.rows = rows;
                self.import.shape = shape;
            }
        }
        let end = match &self.import.looking {
            Some(looking) => row()
                .w(px(272.))
                .gap(px(16.))
                .child(
                    div().flex_1().min_w_0().truncate().text_right().child(
                        self.tr("Looking, {done} of {n}")
                            .replace("{done}", &grouped(looking.done))
                            .replace("{n}", &grouped(looking.total)),
                    ),
                )
                .child(self.button(cx, "stop-looking", Quiet, "Stop", |s, _, _| {
                    s.stop_looking();
                }))
                .into_any_element(),
            None => self.button(cx, "import-more", Quiet, "Add more folders", |s, _, cx| {
                s.pick_paths(false, cx);
            }),
        };
        let pad = self.pad();
        let books = list(
            self.import.list.clone(),
            cx.processor(move |s, at: usize, _, cx| {
                div()
                    .w_full()
                    .px(px(pad))
                    .child(s.review_row(at, cx))
                    .into_any_element()
            }),
        )
        .size_full();
        column()
            .size_full()
            .child(self.import_head(end))
            .child(
                div()
                    .id("import-review")
                    .role(Role::List)
                    .aria_label(self.tr("Books found"))
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(books),
            )
            .child(self.review_foot(cx).border_color(rgb(t.rule)))
            .into_any_element()
    }

    fn review_row(&self, at: usize, cx: &Context<Self>) -> AnyElement {
        let Some(review) = &self.import.review else {
            return div().into_any_element();
        };
        let t = self.theme();
        match self.import.rows.get(at) {
            Some(Row::Questions) => self.questions_bar(review),
            Some(Row::Question(spot)) => self.question(review, *spot, cx),
            Some(Row::Unread(at)) => {
                let unread = &review.found.unread[*at];
                div()
                    .id(("import-unread", *at))
                    .role(Role::ListItem)
                    .aria_label(format!("{}, {}", unread.name, unread.reason))
                    .flex()
                    .items_center()
                    .h(px(46.))
                    .gap(px(22.))
                    .border_b_1()
                    .border_color(rgb(t.rule))
                    .child(
                        title(unread.name.clone())
                            .w(px(if self.narrow() { 260. } else { 366. }))
                            .flex_shrink_0()
                            .truncate(),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(rgb(t.coral))
                            .child(
                                koma_desktop::locale::Locale::from_code(&self.lib.locale)
                                    .say(&unread.reason)
                                    .into_owned(),
                            ),
                    )
                    .into_any_element()
            }
            Some(Row::MoreUnread(n)) => div()
                .h(px(40.))
                .flex()
                .items_center()
                .text_color(rgb(t.second))
                .child(self.many(
                    *n,
                    "1 more file could not be read",
                    "{n} more files could not be read",
                ))
                .into_any_element(),
            Some(Row::Ready) => self.ready_bar(review, cx),
            Some(Row::Books(books)) => {
                let (_, width) = self.import_columns();
                div()
                    .flex()
                    .gap(px(8.))
                    .pb(px(22.))
                    .children(
                        books
                            .iter()
                            .map(|book| self.found_card(review, *book, width, cx)),
                    )
                    .into_any_element()
            }
            None => div().into_any_element(),
        }
    }

    fn found_line(&self, review: &Review) -> String {
        let grouped_parts = review.family.iter().flatten().count();
        let count = review.found.books.len() - grouped_parts + review.found.groups.len();
        let files = review.found.books.iter().filter(|book| book.file).count();
        let key = if files == 0 {
            ("1 folder found in {name}", "{n} folders found in {name}")
        } else if files == count {
            ("1 file found in {name}", "{n} files found in {name}")
        } else {
            ("1 book found in {name}", "{n} books found in {name}")
        };
        self.many(count, key.0, key.1)
            .replace("{name}", &self.found_name(&review.found.roots))
    }

    fn questions_bar(&self, review: &Review) -> AnyElement {
        let t = self.theme();
        let questions = &review.questions;
        let folders = questions.iter().all(|spot| !review.book(*spot).file);
        let text = if questions.is_empty() {
            self.many(
                review.found.unread.len(),
                "1 file could not be read",
                "{n} files could not be read",
            )
        } else if folders {
            self.many(
                questions.len(),
                "1 folder needs a look",
                "{n} folders need a look",
            )
        } else {
            self.many(
                questions.len(),
                "1 book needs a look",
                "{n} books need a look",
            )
        };
        let end = (!self.narrow()).then(|| div().child(self.found_line(review)).into_any_element());
        count_bar(text, end.into_iter().collect(), t)
            .h(px(if self.narrow() { 46. } else { 54. }))
            .into_any_element()
    }

    fn damage(&self, book: &FoundBook) -> String {
        self.tr(if book.damaged == 1 {
            "1 of {all} pictures is damaged"
        } else {
            "{n} of {all} pictures are damaged"
        })
        .replace("{n}", &grouped(book.damaged))
        .replace("{all}", &grouped(book.damaged + book.gallery.pages))
    }

    fn reason(&self, review: &Review, spot: Spot) -> String {
        let book = review.book(spot);
        let mut reasons = Vec::new();
        if let Spot::Whole(at) = spot {
            let parts = &review.found.groups[at].parts;
            let own = parts
                .iter()
                .any(|part| review.found.books[*part].gallery.url == book.gallery.url);
            let folders = parts.len() - usize::from(own);
            const WORDS: [&str; 8] = [
                "Two", "Three", "Four", "Five", "Six", "Seven", "Eight", "Nine",
            ];
            let text = match (own, folders) {
                (true, 1) => "Pictures and one more folder with pages are inside",
                (true, _) => "Pictures and {n} folders with pages are inside",
                (false, _) => "{n} folders with pages are inside",
            };
            let number = match WORDS.get(folders.wrapping_sub(2)) {
                Some(word) if !own => self.tr(word).to_owned(),
                _ => grouped(folders),
            };
            reasons.push(self.tr(text).replace("{n}", &number));
        }
        match book.twin {
            Some(Twin::Library(Site::Local)) => reasons.push(
                self.this_computer(
                    "Already in your library, from this Mac",
                    "Already in your library, from this PC",
                )
                .to_owned(),
            ),
            Some(Twin::Library(site)) => reasons.push(
                self.tr("Already in your library, from {site}")
                    .replace("{site}", site.name()),
            ),
            Some(Twin::Import) => {
                reasons.push(self.tr("The same book is in this import twice").to_owned());
            }
            None => (),
        }
        if book.damaged > 0 {
            reasons.push(self.damage(book));
        }
        reasons.join(". ")
    }

    fn question(&self, review: &Review, spot: Spot, cx: &Context<Self>) -> AnyElement {
        let t = self.theme();
        let narrow = self.narrow();
        let book = review.book(spot);
        let (id, options, chosen): (String, Vec<String>, usize) = match spot {
            Spot::Whole(at) => {
                let parts = review.found.groups[at].parts.len();
                let mut options = vec![
                    self.many(parts, "1 book", "{n} books"),
                    self.tr("One book").to_owned(),
                ];
                if book.twin.is_some() {
                    options.push(self.tr("Skip").to_owned());
                }
                (
                    format!("import-group-{at}"),
                    options,
                    review.shapes[at] as usize,
                )
            }
            Spot::Book(at) if book.twin.is_some() => (
                format!("import-twin-{at}"),
                vec![self.tr("Skip").to_owned(), self.tr("Import too").to_owned()],
                usize::from(review.chosen[at]),
            ),
            Spot::Book(at) => (
                format!("import-damaged-{at}"),
                vec![
                    self.many(book.gallery.pages, "Import 1 page", "Import {n} pages"),
                    self.tr("Skip").to_owned(),
                ],
                usize::from(!review.chosen[at]),
            ),
        };
        let twin = book.twin.is_some();
        let labels: Vec<SharedString> = options.into_iter().map(Into::into).collect();
        let choice = self.segmented(cx, id.clone(), &labels, chosen, move |s, index, _, cx| {
            s.answer(spot, index, twin, cx);
        });
        let name = title(book.gallery.title.clone()).truncate();
        let reason = div()
            .truncate()
            .text_color(rgb(t.amber))
            .child(self.reason(review, spot));
        let g = book.gallery.clone();
        let cover = self
            .labeled_trigger(
                format!("{id}-cover"),
                self.tr("Change the cover of {title}")
                    .replace("{title}", &g.title),
                false,
                cx,
                move |s, w, cx| s.choose_cover(&g, w, cx),
            )
            .m(px(-2.))
            .flex_shrink_0()
            .child(self.cover(&book.gallery, 44., 66.));
        div()
            .id(format!("{id}-row"))
            .role(Role::ListItem)
            .flex()
            .items_center()
            .w_full()
            .h(px(if narrow { 82. } else { 78. }))
            .gap(px(if narrow { 16. } else { 22. }))
            .border_b_1()
            .border_color(rgb(t.rule))
            .child(cover)
            .map(|d| {
                if narrow {
                    d.child(column().flex_1().child(name).child(reason))
                } else {
                    d.child(
                        column().w(px(300.)).flex_shrink_0().child(name).child(
                            div()
                                .truncate()
                                .text_color(rgb(t.second))
                                .child(book.place.clone()),
                        ),
                    )
                    .child(reason.flex_1().min_w_0())
                }
            })
            .child(div().flex_shrink_0().child(choice))
            .into_any_element()
    }

    fn answer(&mut self, spot: Spot, index: usize, twin: bool, cx: &mut Context<Self>) {
        let Some(review) = &mut self.import.review else {
            return;
        };
        match spot {
            Spot::Book(at) => {
                review.chosen[at] = (index == 1) == twin;
                review.settle();
            }
            Spot::Whole(at) => {
                review.shapes[at] = [Shape::Apart, Shape::Together, Shape::Skip][index];
                let url = review.found.groups[at].whole.gallery.url.clone();
                review.covers.remove(&url);
                review.settle();
                review.describe();
                self.clear_book_images(&url, cx);
            }
        }
    }

    fn ready_bar(&self, review: &Review, cx: &Context<Self>) -> AnyElement {
        let t = self.theme();
        let narrow = self.narrow();
        let ready = &review.ready;
        let all = ready.iter().any(|at| review.chosen[*at]);
        let hint = if narrow {
            "Click a cover to change it."
        } else {
            "Koma picked every cover. Click one to change it."
        };
        let bar = div()
            .flex()
            .items_center()
            .w_full()
            .h(px(if narrow { 54. } else { 58. }))
            .gap(px(24.))
            .text_color(rgb(t.second))
            .child(
                heading(
                    self.many(ready.len(), "1 book is ready", "{n} books are ready"),
                    18.,
                )
                .flex_shrink_0()
                .text_color(rgb(t.ink)),
            )
            .child(div().flex_1().min_w_0().truncate().child(self.tr(hint)));
        if narrow {
            return bar.into_any_element();
        }
        let open = self.layer_open(ORDER);
        let items = Order::ALL
            .into_iter()
            .map(|order| {
                MenuItem::new(
                    format!("import-order-{}", order.label()),
                    order.label(),
                    move |s, _, _| {
                        if let Some(review) = &mut s.import.review {
                            review.order = order;
                            review.settle();
                        }
                    },
                )
                .on(order == review.order)
            })
            .collect();
        bar.mt(px(6.))
            .child(self.button(
                cx,
                "import-choose-all",
                Quiet,
                if all { "Choose none" } else { "Choose all" },
                move |s, _, _| {
                    if let Some(review) = &mut s.import.review {
                        for at in &review.ready {
                            review.chosen[*at] = !all;
                        }
                        review.settle();
                    }
                },
            ))
            .child(
                div()
                    .relative()
                    .child(
                        self.drop_word(cx, ORDER, review.order.label(), open, |s, w, cx| {
                            s.toggle_layer(ORDER, w, cx);
                        }),
                    )
                    .when(open, |d| {
                        d.child(deferred(
                            self.popover(Some(200.), self.menu(cx, "import-orders", items))
                                .absolute()
                                .top(px(36.))
                                .right_0(),
                        ))
                    }),
            )
            .into_any_element()
    }

    fn found_card(&self, review: &Review, at: usize, width: f32, cx: &Context<Self>) -> AnyElement {
        let t = self.theme();
        let g = &review.found.books[at].gallery;
        let pages = self.many(g.pages, "1 page", "{n} pages");
        let line = match g.effective_language() {
            Some(language) => format!("{}, {pages}", self.language_name(language)),
            None => pages,
        };
        let tags = g
            .tags
            .iter()
            .enumerate()
            .filter(|(at, tag)| tag.kind != "language" && !(*at == 0 && tag.kind == "group"))
            .map(|(_, tag)| {
                div()
                    .flex_shrink_0()
                    .text_color(rgb(tag_color(&tag.kind, t)))
                    .child(tag.name.clone())
            });
        let book = g.clone();
        let card = self
            .labeled_trigger(
                format!("import-book-{at}"),
                self.tr("Change the cover of {title}")
                    .replace("{title}", &g.title),
                false,
                cx,
                move |s, w, cx| s.choose_cover(&book, w, cx),
            )
            .m(px(-2.))
            .flex()
            .flex_col()
            .child(self.cover(g, width, width * 1.5))
            .child(
                div()
                    .mt(px(9.))
                    .w(px(width))
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(g.title.clone()),
            )
            .child(meta(line, t).w(px(width)).truncate())
            .child(
                meta("", t)
                    .w(px(width))
                    .h(px(19.))
                    .flex()
                    .gap(px(9.))
                    .overflow_hidden()
                    .children(tags),
            );
        div()
            .relative()
            .w(px(width))
            .flex_shrink_0()
            .child(card)
            .child(div().absolute().left(px(10.)).top(px(10.)).child(self.tick(
                cx,
                format!("import-choose-{at}"),
                self.tr("Import {title}").replace("{title}", &g.title),
                review.chosen[at],
                move |s, _, _| {
                    if let Some(review) = &mut s.import.review {
                        review.chosen[at] = !review.chosen[at];
                        review.settle();
                    }
                },
            )))
            .into_any_element()
    }

    fn language_name(&self, language: &str) -> String {
        LANGUAGES
            .iter()
            .find(|(slug, _)| *slug == language)
            .map_or_else(
                || language.to_owned(),
                |(_, label)| self.tr(label).to_owned(),
            )
    }

    fn review_foot(&self, cx: &Context<Self>) -> Div {
        let t = self.theme();
        let narrow = self.narrow();
        let foot = div()
            .flex()
            .items_center()
            .w_full()
            .h(px(72.))
            .flex_shrink_0()
            .px(px(self.pad()))
            .gap(px(22.))
            .border_t_1();
        let Some(review) = &self.import.review else {
            return foot;
        };
        let taken = &review.taken;
        let pages: usize = taken
            .iter()
            .map(|spot| review.book(*spot).gallery.pages)
            .sum();
        let bytes: u64 = taken.iter().map(|spot| review.book(*spot).bytes).sum();
        let choose = |copy: bool| {
            move |s: &mut Desk, _: &mut Window, _: &mut Context<Desk>| {
                if let Some(review) = &mut s.import.review {
                    review.copy = copy;
                }
            }
        };
        let place = if narrow {
            let open = self.layer_open(PLACE);
            let options = ["Leave files where they are", "Copy to the Koma folder"];
            let items = vec![
                MenuItem::new("import-leave", options[0], choose(false)).on(!review.copy),
                MenuItem::new("import-copy", options[1], choose(true)).on(review.copy),
            ];
            div()
                .relative()
                .child(self.dropdown(
                    cx,
                    PLACE,
                    options[usize::from(review.copy)],
                    open,
                    |s, w, cx| s.toggle_layer(PLACE, w, cx),
                ))
                .when(open, |d| {
                    d.child(deferred(
                        self.popover(Some(260.), self.menu(cx, "import-places", items))
                            .absolute()
                            .bottom(px(42.))
                            .right_0(),
                    ))
                })
                .into_any_element()
        } else {
            let labels = ["Leave where they are", "Copy to the Koma folder"]
                .map(|label| SharedString::from(self.tr(label)));
            row()
                .gap(px(14.))
                .child(
                    div()
                        .text_color(rgb(t.second))
                        .child(self.tr("Picture files")),
                )
                .child(self.segmented(
                    cx,
                    PLACE,
                    &labels,
                    usize::from(review.copy),
                    move |s, index, w, cx| choose(index == 1)(s, w, cx),
                ))
                .into_any_element()
        };
        let label = self.many(taken.len(), "Import 1 book", "Import {n} books");
        foot.child(
            div()
                .flex()
                .w(px(204.))
                .min_w_0()
                .when(taken.is_empty(), |d| d.opacity(0.45))
                .child(self.button(cx, "import-begin", Primary, label, |s, _, cx| {
                    s.begin_import(cx);
                })),
        )
        .child(
            self.button(cx, "import-cancel", Quiet, "Cancel", |s, _, cx| {
                s.cancel_review(cx);
            }),
        )
        .when(!narrow, |d| {
            d.child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_color(rgb(t.second))
                    .child(format!(
                        "{}, {}",
                        self.many(pages, "1 page", "{n} pages"),
                        size_text(bytes)
                    )),
            )
        })
        .child(div().flex().min_w_0().ml_auto().child(place))
    }

    pub(super) fn choose_cover(&mut self, g: &Gallery, w: &mut Window, cx: &mut Context<Self>) {
        if g.site != Site::Local || g.pages == 0 {
            return;
        }
        let choice = self.cover_choice(&g.url);
        let pick = self
            .import
            .review
            .as_ref()
            .and_then(|review| review.current(&g.url))
            .map(|book| book.pick.clone());
        let focus = cx.focus_handle();
        self.close_layer(w, cx);
        self.toggle_layer(COVER, w, cx);
        focus.focus(w, cx);
        self.import.chooser = Some(Chooser {
            book: g.clone(),
            choice,
            first: (choice.page.clamp(1, g.pages) - 1) / PAGES * PAGES,
            focus,
            pick,
        });
        if self
            .import
            .chooser
            .as_ref()
            .is_some_and(|chooser| chooser.pick.is_some())
        {
            return;
        }
        let book = g.clone();
        let work = cx.background_spawn(async move {
            local::pick_cover(&book, &AtomicBool::new(false)).map(|pick| (book.url, pick))
        });
        cx.spawn(async move |this, cx| {
            if let Ok((url, pick)) = work.await {
                let _ = this.update(cx, |s, cx| {
                    if let Some(chooser) = &mut s.import.chooser
                        && chooser.book.url == url
                    {
                        chooser.pick = Some(pick);
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }

    fn use_cover(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.close_layer(w, cx);
        let Some(chooser) = self.import.chooser.take() else {
            return;
        };
        let url = chooser.book.url;
        let reviewed = self
            .import
            .review
            .as_mut()
            .filter(|review| review.current(&url).is_some());
        if let Some(review) = reviewed {
            review.covers.insert(url.clone(), chooser.choice);
        } else {
            let waiting = self
                .lib
                .imports
                .iter_mut()
                .flat_map(|job| job.waiting.iter_mut().chain(&mut job.failed))
                .find(|book| book.gallery.url == url);
            if let Some(book) = waiting {
                book.cover = chooser.choice;
            } else {
                self.lib.covers.insert(url.clone(), chooser.choice);
            }
            self.save();
        }
        self.clear_cover(&url, cx);
    }

    fn turn_covers(&mut self, step: isize) {
        if let Some(chooser) = &mut self.import.chooser {
            let first = chooser.first.saturating_add_signed(step * PAGES as isize);
            if first < chooser.book.pages {
                chooser.first = first;
            }
        }
    }

    fn cover_key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let across = self.cover_across() as isize;
        let Some(chooser) = &mut self.import.chooser else {
            return;
        };
        let step = match e.keystroke.key.as_str() {
            "left" => -1,
            "right" => 1,
            "up" => -across,
            "down" => across,
            "pageup" => -(PAGES as isize),
            "pagedown" => PAGES as isize,
            "enter" if chooser.focus.is_focused(w) && !e.is_held => {
                self.use_cover(w, cx);
                cx.stop_propagation();
                cx.notify();
                return;
            }
            _ => return,
        };
        let page = chooser
            .choice
            .page
            .saturating_add_signed(step)
            .clamp(1, chooser.book.pages);
        chooser.choice.page = page;
        chooser.first = (page - 1) / PAGES * PAGES;
        cx.stop_propagation();
        cx.notify();
    }

    fn cover_across(&self) -> usize {
        if self.narrow() { 5 } else { 8 }
    }

    fn pick_text(&self, pick: &CoverPick) -> String {
        let first = match (pick.picture, pick.color) {
            (true, true) => "Page {n} is the first full picture in color.",
            (true, false) => "Page {n} is the first full picture.",
            _ => "No page has a full picture, so Koma took page {n}.",
        };
        let and = self.tr("and");
        let before = match (pick.blank.len(), pick.text.len()) {
            (0, 0) => "",
            (1, 0) => "Page {blank} is blank.",
            (_, 0) => "Pages {blank} are blank.",
            (0, 1) => "Page {text} is only text.",
            (0, _) => "Pages {text} are only text.",
            (1, 1) => "Page {blank} is blank, {text} is only text.",
            (1, _) => "Page {blank} is blank, {text} are only text.",
            (_, 1) => "Pages {blank} are blank, {text} is only text.",
            _ => "Pages {blank} are blank, {text} are only text.",
        };
        let mut text = self.tr(first).replace("{n}", &pick.page.to_string());
        if !before.is_empty() {
            text.push(' ');
            text.push_str(
                &self
                    .tr(before)
                    .replace("{blank}", &listed(&pick.blank, and))
                    .replace("{text}", &listed(&pick.text, and)),
            );
        }
        text
    }

    fn cover_preview(&self, chooser: &Chooser, width: f32) -> Div {
        let height = width * 1.5;
        let page = chooser.choice.page.clamp(1, chooser.book.pages);
        let slot = div()
            .relative()
            .w(px(width))
            .h(px(height))
            .flex_shrink_0()
            .overflow_hidden()
            .bg(rgb(self.theme().hover));
        let shown = if chooser.choice.part == CoverPart::Whole {
            width
        } else {
            2. * width
        };
        let picture = self
            .picture_at(&chooser.book, page, shown)
            .or_else(|| self.small_page(&chooser.book, page));
        let (left, across) = match chooser.choice.part {
            CoverPart::Whole => (0., width),
            CoverPart::Left => (0., 2. * width),
            CoverPart::Right => (-width, 2. * width),
        };
        slot.children(picture.map(|picture| {
            img(picture)
                .absolute()
                .top_0()
                .left(px(left))
                .w(px(across))
                .h(px(height))
                .object_fit(ObjectFit::Cover)
        }))
    }

    fn cover_cell(
        &self,
        chooser: &Chooser,
        page: usize,
        width: f32,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = self.theme();
        let on = chooser.choice.page == page;
        let picture = self.small_page(&chooser.book, page);
        let label = if on {
            self.tr("{n}, picked").replace("{n}", &page.to_string())
        } else {
            page.to_string()
        };
        self.labeled_trigger(
            format!("cover-page-{page}"),
            self.tr("Page {n}").replace("{n}", &page.to_string()),
            false,
            cx,
            move |s, _, _| {
                if let Some(chooser) = &mut s.import.chooser {
                    chooser.choice.page = page;
                }
            },
        )
        .role(Role::RadioButton)
        .aria_toggled(if on { Toggled::True } else { Toggled::False })
        .m(px(-2.))
        .child(
            div()
                .relative()
                .w(px(width))
                .h(px(width * 1.5))
                .bg(rgb(t.hover))
                .children(
                    picture.map(|picture| img(picture).size_full().object_fit(ObjectFit::Cover)),
                )
                .when(on, |d| {
                    d.child(
                        div()
                            .absolute()
                            .top(px(-3.))
                            .left(px(-3.))
                            .right(px(-3.))
                            .bottom(px(-3.))
                            .border_3()
                            .border_color(rgb(t.accent)),
                    )
                }),
        )
        .child(
            folio_num(label, 13.)
                .line_height(px(22.))
                .whitespace_nowrap()
                .text_color(rgb(if on { t.accent } else { t.second })),
        )
        .into_any_element()
    }

    fn cover_steps(&self, chooser: &Chooser, cx: &Context<Self>) -> Div {
        let t = self.theme();
        let last = (chooser.first + PAGES).min(chooser.book.pages);
        let step = |id: &'static str, label: &'static str, step: isize, open: bool| {
            let ahead = step > 0;
            let ink = if ahead { t.ink } else { t.second };
            div().when(!open, |d| d.opacity(0.45)).child(
                self.labeled_trigger(id, label, false, cx, move |s, _, _| s.turn_covers(step))
                    .flex()
                    .items_center()
                    .h(px(34.))
                    .px(px(12.))
                    .gap(px(8.))
                    .rounded(px(4.))
                    .text_color(rgb(ink))
                    .when(ahead, |d| {
                        d.bg(rgb(t.selected)).font_weight(FontWeight::SEMIBOLD)
                    })
                    .children((!ahead).then(|| Icon::Left.draw(14., ink)))
                    .child(self.tr(label))
                    .children(ahead.then(|| Icon::Right.draw(14., ink))),
            )
        };
        row()
            .max_w_full()
            .gap(px(14.))
            .text_color(rgb(t.second))
            .child(
                div().min_w_0().w(px(152.)).text_right().truncate().child(
                    self.tr("{from} to {to} of {n}")
                        .replace("{from}", &grouped(chooser.first + 1))
                        .replace("{to}", &grouped(last))
                        .replace("{n}", &grouped(chooser.book.pages)),
                ),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .whitespace_nowrap()
                    .rounded(px(4.))
                    .bg(rgb(t.hover))
                    .child(step("cover-previous", "Previous", -1, chooser.first > 0))
                    .child(step(
                        "cover-next",
                        "Next",
                        1,
                        chooser.first + PAGES < chooser.book.pages,
                    )),
            )
    }

    pub(super) fn cover_layer(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.layer_open(COVER) {
            self.import.chooser = None;
            return None;
        }
        let focus = self.import.chooser.as_ref()?.focus.clone();
        if !focus.contains_focused(w, cx) {
            cx.defer_in(w, |s, w, cx| {
                if s.layer_open(COVER)
                    && let Some(chooser) = &s.import.chooser
                {
                    chooser.focus.clone().focus(w, cx);
                }
            });
        }
        let chooser = self.import.chooser.as_ref()?;
        let t = self.theme();
        let narrow = self.narrow();
        let inset = if narrow { 24. } else { 120. };
        let pad = if narrow { 24. } else { 36. };
        let width = self.viewport.0 - 2. * inset;
        let height = (self.viewport.1 - 184.).clamp(320., 716.);
        let across = self.cover_across();
        // The cover shrinks with the window, so "Use this cover" stays in sight.
        let preview = if narrow {
            200.
        } else {
            ((height - 2. * pad - 110.) / 1.5).clamp(160., 336.)
        };
        let side = if narrow { 200. } else { 372. };
        let gap = if narrow { 24. } else { 40. };
        let grid = width - 2. * pad - side - gap;
        let cell = (grid - 10. * (across - 1) as f32) / across as f32;
        let last = (chooser.first + PAGES).min(chooser.book.pages);
        let text = chooser
            .pick
            .as_ref()
            .map_or_else(String::new, |pick| self.pick_text(pick));
        let parts = CoverPart::ALL.map(|part| SharedString::from(self.tr(part.label())));
        let chosen = CoverPart::ALL
            .iter()
            .position(|part| *part == chooser.choice.part)
            .unwrap_or(0);
        let left = column()
            .w(px(side))
            .flex_shrink_0()
            .child(self.cover_preview(chooser, preview))
            .child(
                heading(chooser.book.title.clone(), 22.)
                    .mt(px(18.))
                    .line_clamp(2),
            )
            .child(div().mt(px(4.)).text_color(rgb(t.second)).child(text));
        let archive = Path::new(&chooser.book.url)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("zip") || ext.eq_ignore_ascii_case("cbz"));
        let right = column()
            .flex_1()
            .min_h_full()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_y(px(8.))
                    .mb(px(18.))
                    .child(heading(
                        if archive {
                            "Pages in this file"
                        } else {
                            "Pages in this folder"
                        },
                        18.,
                    ))
                    .child(self.cover_steps(chooser, cx)),
            )
            .child(
                div()
                    .id("cover-pages")
                    .role(Role::RadioGroup)
                    .flex()
                    .flex_wrap()
                    .gap_x(px(10.))
                    .gap_y(px(12.))
                    .children(
                        (chooser.first + 1..=last)
                            .map(|page| self.cover_cell(chooser, page, cell, cx)),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .mt(px(26.))
                    .gap_x(px(16.))
                    .gap_y(px(8.))
                    .text_color(rgb(t.second))
                    .child(self.tr("Show"))
                    .child(
                        self.segmented(cx, "cover-part", &parts, chosen, |s, index, _, _| {
                            if let Some(chooser) = &mut s.import.chooser {
                                chooser.choice.part = CoverPart::ALL[index];
                            }
                        }),
                    )
                    .child(self.tr("Halves are for scans of two pages.")),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .mt_auto()
                    .pt(px(24.))
                    .gap(px(26.))
                    .child(self.button(cx, "use-cover", Primary, "Use this cover", Self::use_cover))
                    .child(
                        self.button(cx, "cancel-cover", Quiet, "Cancel", |s, w, cx| {
                            s.close_layer(w, cx);
                        }),
                    ),
            );
        let panel = self
            .popover(
                None,
                div()
                    .id("cover-scroll")
                    .size_full()
                    .overflow_y_scroll()
                    .p(px(pad))
                    .child(
                        div()
                            .flex()
                            .w_full()
                            .min_h(px(height - 2. * pad))
                            .gap(px(gap))
                            .child(left)
                            .child(right),
                    ),
            )
            .id("cover-panel")
            .role(Role::Dialog)
            .aria_label(self.tr("Choose another cover"))
            .track_focus(&chooser.focus)
            .on_key_down(cx.listener(Self::cover_key))
            .w(px(width))
            .max_w(px(width))
            .h(px(height));
        Some(
            div()
                .id("cover-layer")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .flex()
                .justify_center()
                .items_start()
                .pt(px(92.))
                .bg(rgba(t.ground << 8 | 0xad))
                .occlude()
                .child(panel)
                .into_any_element(),
        )
    }
}
