use super::*;
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobState {
    Queued,
    Running,
    Pausing,
    Resetting,
    Paused,
    Canceling,
    Failed,
    Review,
    Complete,
}
use JobState::*;

pub struct Entry {
    pub id: u64,
    pub book: Gallery,
    pub offer: String,
    pub state: JobState,
    pub message: String,
    pub saved: Option<Gallery>,
    pub pages: Option<Gallery>,
    job: Option<ArchiveJob>,
    stop: Option<Arc<AtomicBool>>,
    remove: bool,
}

pub struct RunningJob {
    pub id: u64,
    job: ArchiveJob,
    stop: Arc<AtomicBool>,
    remove: bool,
}
impl RunningJob {
    pub fn stopped(&self) -> bool {
        self.stop.load(Ordering::Acquire)
    }
    pub fn run(&mut self, workers: usize, progress: impl FnMut(Progress)) -> Result<Outcome> {
        self.job
            .run(&self.stop, workers.clamp(1, 4), self.remove, progress)
    }
}

#[derive(Default)]
pub struct ArchiveQueue {
    entries: Vec<Entry>,
    serial: u64,
}
impl Drop for ArchiveQueue {
    fn drop(&mut self) {
        self.pause(None);
    }
}
impl ArchiveQueue {
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }
    pub fn busy(&self) -> bool {
        self.entries
            .iter()
            .any(|e| e.job.is_some() || e.stop.is_some())
    }
    pub fn restore(&mut self, book: Gallery, offer: String) {
        if self.entries.iter().any(|e| e.book.url == book.url) || identity(&book).is_err() {
            return;
        }
        self.serial += 1;
        self.entries.push(Entry{id:self.serial,book,offer,state:Review,message:"Interrupted. Check the provider and saved files before re-authorizing. No request was repeated.".into(),saved:None,pages:None,job:None,stop:None,remove:false});
    }
    pub fn add(&mut self, job: ArchiveJob, remove: bool) -> Result<()> {
        let book = job.listing.book.clone();
        ensure!(
            !self
                .entries
                .iter()
                .any(|e| e.book.url == book.url && !matches!(e.state, Failed | Review | Complete)),
            "This gallery already has a site task. Cancel it before changing sources."
        );
        self.entries.retain(|e| e.book.url != book.url);
        self.serial += 1;
        let item = &job.listing.offers[job.index];
        self.entries.push(Entry {
            id: self.serial,
            book,
            offer: item.title.clone(),
            state: Queued,
            message: "Waiting for an archive slot".into(),
            saved: None,
            pages: None,
            job: Some(job),
            stop: None,
            remove,
        });
        Ok(())
    }
    pub fn next_job(&mut self, limit: usize) -> Option<RunningJob> {
        if self.entries.iter().filter(|e| e.stop.is_some()).count() >= limit.min(4) {
            return None;
        }
        let entry = self.entries.iter_mut().find(|e| e.state == Queued)?;
        let job = entry.job.take()?;
        let stop = Arc::new(AtomicBool::new(false));
        entry.stop = Some(stop.clone());
        entry.state = Running;
        entry.message = "Waiting for the provider…".into();
        Some(RunningJob {
            id: entry.id,
            stop,
            job,
            remove: entry.remove,
        })
    }
    pub fn account_changed(&mut self) {
        for e in &mut self.entries {
            if matches!(e.state, Complete | Review | Canceling) {
                continue;
            }
            e.job = None;
            e.message="Account changed. Check existing access and review the current price before authorizing again.".into();
            if let Some(stop) = &e.stop {
                e.state = Resetting;
                stop.store(true, Ordering::Release);
            } else {
                e.state = Review;
            }
        }
    }
    pub fn pause(&mut self, id: Option<u64>) {
        for e in self
            .entries
            .iter_mut()
            .filter(|e| id.is_none_or(|id| e.id == id))
        {
            match e.state {
                Queued => e.state = Paused,
                Running => {
                    e.state = Pausing;
                    if let Some(stop) = &e.stop {
                        stop.store(true, Ordering::Release);
                    }
                }
                _ => (),
            }
        }
    }
    pub fn resume(&mut self, id: Option<u64>) {
        for e in self
            .entries
            .iter_mut()
            .filter(|e| id.is_none_or(|id| e.id == id))
        {
            if e.state == Paused || (id.is_some() && e.state == Failed) {
                e.state = Queued;
            }
        }
    }
    pub fn cancel(&mut self, id: u64) {
        self.entries.retain_mut(|e| {
            if e.id != id {
                return true;
            }
            if let Some(stop) = &e.stop {
                e.state = Canceling;
                stop.store(true, Ordering::Release);
                true
            } else {
                false
            }
        });
    }
    pub fn progress(&mut self, id: u64, progress: Progress) {
        if let Some(e) = self
            .entries
            .iter_mut()
            .find(|e| e.id == id && e.state == Running)
        {
            e.message = match progress {
                Progress::Waiting => "Waiting for the provider…".into(),
                Progress::Bytes(n) => format!("Downloaded {:.2} MiB", n as f64 / 1048576.),
                Progress::Verifying => "Checking original bytes and page order…".into(),
                Progress::Extracting => "Extracting and checking pages…".into(),
            };
        }
    }
    pub fn finish(&mut self, task: RunningJob, result: Result<Outcome>) {
        let Some(e) = self.entries.iter_mut().find(|e| {
            e.id == task.id && e.stop.as_ref().is_some_and(|s| Arc::ptr_eq(s, &task.stop))
        }) else {
            return;
        };
        e.stop = None;
        match result {
            Ok(outcome) => {
                e.state = Complete;
                e.pages = task.job.pages;
                e.message = match outcome {
                    Outcome::Book(book) => {
                        e.saved = Some(book);
                        "Original archive retained. Pages added to Library.".into()
                    }
                    Outcome::Pages(pages) => {
                        e.pages = Some(pages);
                        "Extracted to Library. Archive not retained.".into()
                    }
                    Outcome::Provider(message) => format!("Provider response: {message}"),
                    Outcome::Torrent(path) => {
                        format!("Saved {}. No client was started.", path.display())
                    }
                };
                if let Some(warning) = task.job.warning {
                    e.message = warning;
                }
            }
            Err(_) if e.state == Canceling => self.cancel(task.id),
            Err(_) if e.state == Resetting => e.state = Review,
            Err(error) => {
                if !task.job.can_resume() {
                    e.state = Review;
                    e.message =
                        format!("Paused: {error} Check provider status before authorizing again.");
                } else {
                    if e.state == Pausing {
                        e.state = Paused;
                    } else {
                        e.state = Failed;
                        e.message = error.to_string();
                    }
                    e.job = Some(task.job);
                }
            }
        }
    }
}
