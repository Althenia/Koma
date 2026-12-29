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

const OPENED: &str = "Opened in your torrent app";

pub fn open_torrent(link: &str, system: impl FnOnce(&str) -> bool) -> bool {
    let magnet = link
        .strip_prefix("magnet:?xt=urn:btih:")
        .is_some_and(|hash| hash.len() == 40 && hash.bytes().all(|c| c.is_ascii_hexdigit()));
    magnet && system(link)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ask {
    Pay(String),
    GoOn,
    NewLink,
}

struct Quote {
    listing: Listing,
    index: usize,
    ask: Ask,
}

pub struct Entry {
    pub id: u64,
    pub book: Gallery,
    pub offer: String,
    pub state: JobState,
    pub message: String,
    pub saved: Option<Gallery>,
    pub pages: Option<Gallery>,
    pub link: Option<String>,
    pub opened: bool,
    pub paid: bool,
    pub received: u64,
    pub total: Option<u64>,
    quote: Option<Quote>,
    asked: bool,
    job: Option<ArchiveJob>,
    stop: Option<Arc<AtomicBool>>,
    remove: bool,
}

impl Entry {
    fn new(id: u64, book: Gallery, offer: String, state: JobState, message: &str) -> Self {
        Self {
            id,
            book,
            offer,
            state,
            message: message.into(),
            saved: None,
            pages: None,
            link: None,
            opened: false,
            paid: false,
            received: 0,
            total: None,
            quote: None,
            asked: false,
            job: None,
            stop: None,
            remove: false,
        }
    }
    pub fn ask(&self) -> Option<&Ask> {
        self.quote.as_ref().map(|quote| &quote.ask)
    }
    pub fn unanswered(&self) -> bool {
        self.asked && self.quote.is_none()
    }
    fn forget_quote(&mut self) {
        self.quote = None;
        self.asked = false;
    }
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
    fn push(&mut self, book: Gallery, offer: String, state: JobState, message: &str) -> &mut Entry {
        self.serial += 1;
        self.entries
            .push(Entry::new(self.serial, book, offer, state, message));
        let last = self.entries.len() - 1;
        &mut self.entries[last]
    }
    pub fn kept(&self) -> Vec<KeptArchive> {
        self.entries
            .iter()
            .filter(|e| {
                e.state != Complete || e.link.is_some() || e.saved.is_some() || e.pages.is_some()
            })
            .map(|e| KeptArchive {
                book: e.book.clone(),
                offer: e.offer.clone(),
                link: e.link.clone(),
                opened: e.opened,
                paid: e.paid,
                saved: e.saved.clone(),
                pages: e.pages.clone(),
            })
            .collect()
    }
    pub fn restore(&mut self, kept: KeptArchive) {
        let torrent = kept.link.is_some();
        if self
            .entries
            .iter()
            .any(|e| e.book.url == kept.book.url && e.link.is_some() == torrent)
            || identity(&kept.book).is_err()
        {
            return;
        }
        let done = torrent || kept.saved.is_some() || kept.pages.is_some();
        let (state, message) = if torrent && kept.opened {
            (Complete, OPENED)
        } else if torrent {
            (Complete, "Torrent link kept")
        } else if done {
            (
                Complete,
                "Original archive retained. Pages added to Library.",
            )
        } else if kept.paid {
            (
                Review,
                "The site took the payment before Koma closed. Checking your archive session.",
            )
        } else {
            (
                Review,
                "Interrupted. Check the provider and saved files before re-authorizing. No request was repeated.",
            )
        };
        let entry = self.push(kept.book, kept.offer, state, message);
        entry.link = kept.link;
        entry.opened = kept.opened;
        entry.paid = kept.paid;
        entry.saved = kept.saved;
        entry.pages = kept.pages;
    }
    pub fn keep_torrent(&mut self, book: Gallery, link: String) {
        self.entries
            .retain(|e| e.book.url != book.url || e.link.is_none());
        self.push(book, "Torrent".into(), Complete, "Magnet link copied")
            .link = Some(link);
    }
    pub fn torrent_opened(&mut self, link: &str, accepted: bool) {
        if let Some(entry) = self
            .entries
            .iter_mut()
            .find(|e| e.link.as_deref() == Some(link))
        {
            entry.opened = accepted;
            entry.message = if accepted {
                OPENED.into()
            } else {
                "No torrent app found. The link is copied.".into()
            };
        }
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
        self.entries
            .retain(|e| e.book.url != book.url || e.link.is_some());
        let offer = job.listing.offers[job.index].title.clone();
        let entry = self.push(book, offer, Queued, "Waiting for an archive slot");
        entry.job = Some(job);
        entry.remove = remove;
        Ok(())
    }
    pub fn next_quote(&mut self) -> Option<(u64, Gallery)> {
        let entry = self
            .entries
            .iter_mut()
            .find(|e| e.state == Review && !e.asked)?;
        entry.asked = true;
        Some((entry.id, entry.book.clone()))
    }
    pub fn ask_again(&mut self, id: u64) {
        if let Some(entry) = self.entries.iter_mut().find(|e| e.id == id) {
            entry.forget_quote();
        }
    }
    pub fn quoted(&mut self, id: u64, listing: Result<Listing>, original: bool) {
        let Some(entry) = self
            .entries
            .iter_mut()
            .find(|e| e.id == id && e.state == Review)
        else {
            return;
        };
        let listing = match listing {
            Ok(listing) => listing,
            Err(error) => {
                entry.message = error.to_string();
                return;
            }
        };
        let offers = &listing.offers;
        let index = offers
            .iter()
            .position(|o| matches!(o.action, Action::Continue(_)))
            .or_else(|| offers.iter().position(|o| o.title == entry.offer))
            .or_else(|| listing.preferred(original));
        let Some(index) = index else {
            entry.message = "No archive is offered now. Check your funds and access.".into();
            return;
        };
        let offer = &offers[index];
        let ask = match offer.action {
            Action::Continue(_) => Ask::GoOn,
            Action::Unlock(_) => Ask::Pay(
                offer
                    .detail
                    .rsplit(" · ")
                    .next()
                    .unwrap_or_default()
                    .to_owned(),
            ),
            _ => Ask::NewLink,
        };
        entry.quote = Some(Quote {
            listing,
            index,
            ask,
        });
    }
    pub fn pay(
        &mut self,
        id: u64,
        agreed: &Ask,
        folder: &Path,
        tags_in_zip: bool,
        record: impl FnOnce(&[KeptArchive]) -> Result<()>,
    ) -> Result<bool> {
        let Some(at) = self
            .entries
            .iter()
            .position(|e| e.id == id && e.state == Review && e.ask() == Some(agreed))
        else {
            return Ok(false);
        };
        let Some(quote) = self.entries[at].quote.take() else {
            return Ok(false);
        };
        self.entries[at].asked = false;
        if quote.listing.loaded.elapsed().as_secs() >= 300 {
            return Ok(false);
        }
        let paid = std::mem::take(&mut self.entries[at].paid);
        if let Err(error) = record(&self.kept()) {
            self.entries[at].paid = paid;
            self.entries[at].asked = false;
            return Err(error);
        }
        let offer = quote.listing.offers.get(quote.index);
        let title = offer
            .filter(|o| !matches!(o.action, Action::Continue(_)))
            .map(|o| o.title.clone());
        let job = quote.listing.job(quote.index, folder, tags_in_zip)?;
        let entry = &mut self.entries[at];
        if let Some(title) = title {
            entry.offer = title;
        }
        entry.job = Some(job);
        entry.state = Queued;
        entry.received = 0;
        entry.total = None;
        entry.message = "Waiting for an archive slot".into();
        Ok(true)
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
            e.forget_quote();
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
        if matches!(progress, Progress::Paid) {
            if let Some(e) = self.entries.iter_mut().find(|e| e.id == id) {
                e.paid = true;
            }
            return;
        }
        if let Some(e) = self
            .entries
            .iter_mut()
            .find(|e| e.id == id && e.state == Running)
        {
            e.message = match progress {
                Progress::Waiting => "Waiting for the provider…".into(),
                Progress::Total(n) => {
                    e.total = Some(n);
                    return;
                }
                Progress::Bytes(n) => {
                    e.received = n;
                    format!("Downloaded {:.2} MiB", n as f64 / 1048576.)
                }
                Progress::Paid => return,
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
                        e.link = Some(
                            task.job.listing.offers[task.job.index]
                                .magnet()
                                .unwrap_or_else(|| path.display().to_string()),
                        );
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
