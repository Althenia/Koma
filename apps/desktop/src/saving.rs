use crate::profile::Profile;
use koma_domain::{
    ArchiveRecord, CoverChoice, Gallery, ImportBook, ImportJob, Library, LocalBook, TransferRecord,
};
use std::{
    collections::HashSet,
    fs, mem,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc},
    thread,
    time::{Duration, Instant, SystemTime},
};

pub const QUIET: Duration = Duration::from_secs(5);
pub const LONGEST: Duration = Duration::from_secs(15);
pub const TURN: Duration = Duration::from_millis(2);
pub const REST: Duration = Duration::from_millis(8);
const TOGETHER: usize = 16;
const FRESH_STARTS: u8 = 3;

type Stamp = (SystemTime, u64);

fn stamp(path: &Path) -> Option<Stamp> {
    let file = fs::metadata(path).ok()?;
    Some((file.modified().ok()?, file.len()))
}

#[derive(Default)]
struct Written {
    stamp: Option<Stamp>,
    failed: bool,
}

struct Target {
    path: PathBuf,
    written: Mutex<Written>,
    report: Box<dyn Fn(bool) + Send + Sync>,
}

impl Target {
    fn written(&self) -> MutexGuard<'_, Written> {
        self.written.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn write(&self, lib: &Library) -> bool {
        let mut written = self.written();
        let untouched = written.stamp.is_some() && written.stamp == stamp(&self.path);
        let saved = if untouched {
            Profile::replace(&self.path, lib)
        } else {
            Profile::save(&self.path, lib)
        }
        .is_ok();
        written.stamp = saved.then(|| stamp(&self.path)).flatten();
        written.failed = !saved;
        saved
    }

    fn write_next(&self, lib: &Library) {
        let failed = self.written().failed;
        let saved = self.write(lib);
        if failed || !saved {
            (self.report)(saved);
        }
    }
}

type Reply = Box<dyn FnOnce(Library) + Send>;

struct Job {
    copied: Copied,
    rest: Library,
    scraps: Vec<Copied>,
    write: bool,
    replies: Vec<Reply>,
}

struct Worker {
    queue: mpsc::Sender<Job>,
    thread: thread::JoinHandle<()>,
}

impl Worker {
    fn start(target: Arc<Target>) -> Self {
        let (queue, jobs) = mpsc::channel::<Job>();
        let thread = thread::spawn(move || {
            while let Ok(first) = jobs.recv() {
                let mut batch = vec![first];
                batch.extend(jobs.try_iter());
                let newest = batch.iter().rposition(|job| job.write);
                for (at, job) in batch.into_iter().enumerate() {
                    drop(job.scraps);
                    let lib = job.copied.settle(job.rest);
                    for reply in job.replies {
                        reply(lib.clone());
                    }
                    if newest == Some(at) {
                        target.write_next(&lib);
                    }
                }
            }
        });
        Self { queue, thread }
    }
}

struct Waiting {
    quiet: Instant,
    latest: Instant,
}

impl Waiting {
    fn due(&self) -> Instant {
        self.quiet.min(self.latest)
    }
}

enum Stop {
    Pause,
    Shift,
}

fn copy_on<T, U>(
    copied: &mut Vec<U>,
    live: &[T],
    until: Instant,
    same: impl Fn(&U, &T) -> bool,
    copy: impl Fn(&T) -> U,
) -> Result<(), Stop> {
    if let Some(last) = copied.last()
        && !live
            .get(copied.len() - 1)
            .is_some_and(|item| same(last, item))
    {
        return Err(Stop::Shift);
    }
    copied.reserve(live.len() - copied.len());
    while copied.len() < live.len() {
        if Instant::now() >= until {
            return Err(Stop::Pause);
        }
        let start = copied.len();
        let end = (start + TOGETHER).min(live.len());
        copied.extend(live[start..end].iter().map(&copy));
    }
    Ok(())
}

fn same_book(a: &ImportBook, b: &ImportBook) -> bool {
    a.gallery.url == b.gallery.url
}

fn copy_from_end(
    copied: &mut Vec<ImportBook>,
    live: &[ImportBook],
    until: Instant,
) -> Result<(), Stop> {
    if let Some(last) = copied.last()
        && copied.len() <= live.len()
        && !same_book(last, &live[live.len() - copied.len()])
    {
        return Err(Stop::Shift);
    }
    copied.reserve(live.len().saturating_sub(copied.len()));
    while copied.len() < live.len() {
        if Instant::now() >= until {
            return Err(Stop::Pause);
        }
        let end = live.len() - copied.len();
        let start = end.saturating_sub(TOGETHER);
        copied.extend(live[start..end].iter().rev().cloned());
    }
    Ok(())
}

fn copy_imports(
    copied: &mut Vec<ImportJob>,
    live: &mut [ImportJob],
    until: Instant,
) -> Result<(), Stop> {
    if copied.len() > live.len() {
        return Err(Stop::Shift);
    }
    for (at, job) in live.iter_mut().enumerate() {
        if at == copied.len() {
            let waiting = mem::take(&mut job.waiting);
            let failed = mem::take(&mut job.failed);
            copied.push(job.clone());
            job.waiting = waiting;
            job.failed = failed;
        }
        let copy = &mut copied[at];
        if (&copy.name, copy.total) != (&job.name, job.total) {
            return Err(Stop::Shift);
        }
        copy_from_end(&mut copy.waiting, &job.waiting, until)?;
        copy_on(
            &mut copy.failed,
            &job.failed,
            until,
            same_book,
            ImportBook::clone,
        )?;
    }
    Ok(())
}

fn swap_collections(a: &mut Library, b: &mut Library) {
    mem::swap(&mut a.entries, &mut b.entries);
    mem::swap(&mut a.imports, &mut b.imports);
    mem::swap(&mut a.transfers, &mut b.transfers);
    mem::swap(&mut a.favorites, &mut b.favorites);
    mem::swap(&mut a.later, &mut b.later);
    mem::swap(&mut a.history, &mut b.history);
    mem::swap(&mut a.progress, &mut b.progress);
    mem::swap(&mut a.opened, &mut b.opened);
    mem::swap(&mut a.covers, &mut b.covers);
    mem::swap(&mut a.local_books, &mut b.local_books);
    let (a, b) = (&mut a.transfer_options, &mut b.transfer_options);
    mem::swap(&mut a.archives, &mut b.archives);
    mem::swap(&mut a.local_order, &mut b.local_order);
    mem::swap(&mut a.hidden_local, &mut b.hidden_local);
}

struct Shelved {
    book: Gallery,
    page: Option<usize>,
    opened: Option<i64>,
    cover: Option<CoverChoice>,
    local: Option<LocalBook>,
    hidden: bool,
}

impl Shelved {
    fn new(lib: &Library, book: &Gallery) -> Self {
        let url = &book.url;
        Self {
            book: book.clone(),
            page: lib.progress.get(url).copied(),
            opened: lib.opened.get(url).copied(),
            cover: lib.covers.get(url).copied(),
            local: lib.local_books.get(url).cloned(),
            hidden: lib.transfer_options.hidden_local.contains(url),
        }
    }
}

#[derive(Default)]
struct Copied {
    imports: Vec<ImportJob>,
    transfers: Vec<TransferRecord>,
    archives: Vec<ArchiveRecord>,
    favorites: Vec<String>,
    later: Vec<String>,
    history: Vec<String>,
    local_order: Vec<String>,
    entries: Vec<Shelved>,
}

impl Copied {
    fn go_on(&mut self, lib: &mut Library, until: Instant) -> Result<Library, Stop> {
        copy_imports(&mut self.imports, &mut lib.imports, until)?;
        copy_on(
            &mut self.transfers,
            &lib.transfers,
            until,
            |a, b| a.gallery.url == b.gallery.url,
            TransferRecord::clone,
        )?;
        copy_on(
            &mut self.archives,
            &lib.transfer_options.archives,
            until,
            |a, b| a.book.url == b.book.url,
            ArchiveRecord::clone,
        )?;
        for (copied, live) in [
            (&mut self.favorites, &lib.favorites),
            (&mut self.later, &lib.later),
            (&mut self.history, &lib.history),
            (&mut self.local_order, &lib.transfer_options.local_order),
        ] {
            copy_on(copied, live, until, |a, b| a == b, String::clone)?;
        }
        copy_on(
            &mut self.entries,
            &lib.entries,
            until,
            |a, b| a.book.url == b.url,
            |book| Shelved::new(lib, book),
        )?;
        let mut aside = Library::default();
        swap_collections(lib, &mut aside);
        let rest = lib.clone();
        swap_collections(lib, &mut aside);
        Ok(rest)
    }

    fn settle(self, mut lib: Library) -> Library {
        let mut known = HashSet::new();
        for shelved in self.entries {
            let url = &shelved.book.url;
            known.insert(url.clone());
            if let Some(page) = shelved.page {
                lib.progress.insert(url.clone(), page);
            }
            if let Some(at) = shelved.opened {
                lib.opened.insert(url.clone(), at);
            }
            if let Some(cover) = shelved.cover {
                lib.covers.insert(url.clone(), cover);
            }
            if let Some(local) = shelved.local {
                lib.local_books.insert(url.clone(), local);
            }
            if shelved.hidden {
                lib.transfer_options.hidden_local.insert(url.clone());
            }
            lib.entries.push(shelved.book);
        }
        let listed = |mut urls: Vec<String>| {
            urls.retain(|url| known.contains(url));
            urls
        };
        lib.favorites = listed(self.favorites);
        lib.later = listed(self.later);
        lib.history = listed(self.history);
        lib.transfer_options.local_order = listed(self.local_order);
        lib.transfer_options.archives = self.archives;
        lib.transfers = self.transfers;
        lib.imports = self.imports;
        for job in &mut lib.imports {
            let failed: HashSet<&str> = job
                .failed
                .iter()
                .map(|book| book.gallery.url.as_str())
                .collect();
            job.waiting.reverse();
            job.waiting.retain(|book| {
                let url = &book.gallery.url;
                !known.contains(url) && !failed.contains(url.as_str())
            });
        }
        lib.imports
            .retain(|job| !job.waiting.is_empty() || !job.failed.is_empty());
        lib
    }
}

struct Copying {
    write: bool,
    starts: u8,
    copied: Copied,
    scraps: Vec<Copied>,
}

impl Copying {
    fn new(write: bool) -> Self {
        Self {
            write,
            starts: 0,
            copied: Copied::default(),
            scraps: Vec::new(),
        }
    }

    fn start_over(&mut self) {
        self.scraps.push(mem::take(&mut self.copied));
    }
}

pub struct Saver {
    target: Arc<Target>,
    worker: Option<Worker>,
    waiting: Option<Waiting>,
    copying: Option<Copying>,
    replies: Vec<Reply>,
    changes: u64,
}

impl Saver {
    pub fn new(path: PathBuf, report: impl Fn(bool) + Send + Sync + 'static) -> Self {
        Self {
            target: Arc::new(Target {
                path,
                written: Mutex::default(),
                report: Box::new(report),
            }),
            worker: None,
            waiting: None,
            copying: None,
            replies: Vec::new(),
            changes: 0,
        }
    }

    pub fn changed(&mut self, now: Instant) {
        self.changes += 1;
        if let Some(copying) = &mut self.copying
            && copying.starts < FRESH_STARTS
        {
            copying.starts += 1;
            copying.start_over();
        }
        let latest = self
            .waiting
            .as_ref()
            .map_or(now + LONGEST, |waiting| waiting.latest);
        self.waiting = Some(Waiting {
            quiet: now + QUIET,
            latest,
        });
    }

    pub fn changes(&self) -> u64 {
        self.changes
    }

    pub fn start_over(&mut self) {
        if let Some(copying) = &mut self.copying {
            copying.start_over();
        }
    }

    pub fn copy(&mut self, reply: impl FnOnce(Library) + Send + 'static) {
        self.replies.push(Box::new(reply));
        self.start_over();
    }

    pub fn hurry(&mut self, now: Instant) {
        if let Some(waiting) = &mut self.waiting {
            waiting.latest = now;
        }
    }

    pub fn step(&mut self, lib: &mut Library, now: Instant) -> Option<Duration> {
        let Some(mut copying) = self.copying.take() else {
            let due = self.waiting.as_ref().map(Waiting::due);
            let write = due.is_some_and(|due| now >= due);
            if !write && self.replies.is_empty() {
                return due.map(|due| due - now);
            }
            if write {
                self.waiting = None;
            }
            self.copying = Some(Copying::new(write));
            return Some(Duration::ZERO);
        };
        let rest = match copying.copied.go_on(lib, Instant::now() + TURN) {
            Ok(rest) => rest,
            Err(stop) => {
                if matches!(stop, Stop::Shift) {
                    copying.start_over();
                }
                self.copying = Some(copying);
                return Some(REST);
            }
        };
        let write = copying.write;
        let job = Job {
            copied: copying.copied,
            rest,
            scraps: copying.scraps,
            write,
            replies: mem::take(&mut self.replies),
        };
        let target = &self.target;
        let worker = self
            .worker
            .get_or_insert_with(|| Worker::start(target.clone()));
        if worker.queue.send(job).is_err() {
            self.stop();
            if write {
                self.target.written().failed = true;
                (self.target.report)(false);
            }
        }
        self.waiting
            .as_ref()
            .map(|waiting| waiting.due().saturating_duration_since(now))
    }

    pub fn finish(&mut self, lib: &Library) -> bool {
        self.stop();
        let copying = self.copying.take().is_some_and(|copying| copying.write);
        let waiting = self.waiting.take().is_some();
        let failed = self.target.written().failed;
        !(copying || waiting || failed) || self.target.write(lib)
    }

    fn stop(&mut self) {
        if let Some(Worker { queue, thread }) = self.worker.take() {
            drop(queue);
            if thread.join().is_err() {
                self.target.written().failed = true;
            }
        }
    }
}

impl Drop for Saver {
    fn drop(&mut self) {
        self.stop();
    }
}
