//! The per-page restoration pipeline: detect, rebuild masked areas, deblur, enlarge, store.
//!
//! Pages are read from the library as they are and never written. One worker thread takes the
//! next job from the persisted [`Queue`], the page a person looks at first, and runs the steps of
//! its recipe in their fixed order. Plain-Rust steps run here; reconstruction and enlargement go
//! to a [`Model`], normally the runtime [`super::Service`]. A result lands in the [`Store`] only
//! while its run is still current, so a cancelled, paused or superseded run never shows up, and
//! reconstruction never calls the model when no mask is accepted.

use koma_restore::{
    Censor, ExportItem, ExportReport, ExportTarget, Mask, ModelSize, Op, PageId, PageMasks, Queue,
    Raster, Recipe, Revisions, Store, Usage, VariantKey, composite, deblur, digest,
    job::JobState,
    store::{Kind, write_atomic},
};
use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex, MutexGuard},
    thread::JoinHandle,
};

/// Why a page did not get a result. Each has its own words in the app and its own way back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    /// The original page could not be read.
    SourceMissing,
    /// The original changed since the job was queued; old results for it were removed.
    SourceChanged,
    /// The page is not a picture Koma can decode.
    Unreadable,
    /// The runtime or its models are not installed yet.
    NotInstalled,
    /// The graphics device ran out of memory.
    GraphicsMemory,
    /// The runtime process stopped while working.
    WorkerStopped,
    /// The model ran but returned no usable picture.
    ModelOutput,
    /// The results folder could not be written.
    Storage,
    /// This computer can't run the step, such as reconstruction without a capable graphics card.
    Unsupported,
}

impl Failure {
    /// Retrying the same job may succeed.
    pub fn retryable(self) -> bool {
        matches!(
            self,
            Self::GraphicsMemory | Self::WorkerStopped | Self::Storage
        )
    }
    pub fn code(self) -> &'static str {
        match self {
            Self::SourceMissing => "source-missing",
            Self::SourceChanged => "source-changed",
            Self::Unreadable => "unreadable",
            Self::NotInstalled => "not-installed",
            Self::GraphicsMemory => "graphics-memory",
            Self::WorkerStopped => "worker-stopped",
            Self::ModelOutput => "model-output",
            Self::Storage => "storage",
            Self::Unsupported => "unsupported",
        }
    }
    pub fn from_code(code: &str) -> Option<Self> {
        [
            Self::SourceMissing,
            Self::SourceChanged,
            Self::Unreadable,
            Self::NotInstalled,
            Self::GraphicsMemory,
            Self::WorkerStopped,
            Self::ModelOutput,
            Self::Storage,
            Self::Unsupported,
        ]
        .into_iter()
        .find(|f| f.code() == code)
    }
}

impl Failure {
    /// What a runtime fault means for one page.
    pub fn of(fault: &super::Fault) -> Self {
        use super::Fault as F;
        match fault {
            F::OutOfMemory | F::GraphicsMemory { .. } => Self::GraphicsMemory,
            F::Disk => Self::Storage,
            F::UnreadableInput | F::NotPng | F::NoOutput | F::Runtime => Self::ModelOutput,
            F::Stopped | F::StartFailed | F::WorkerStopped => Self::WorkerStopped,
            F::Unsupported
            | F::OsTooOld { .. }
            | F::NoGpu
            | F::Driver { .. }
            | F::GpuTooOld { .. }
            | F::DeviceTest
            | F::ProcessorOnly => Self::Unsupported,
            _ => Self::NotInstalled,
        }
    }
}

/// Model work the pipeline hands out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Work {
    Detect,
    Reconstruct { seed: u64 },
    DiffusionCream { seed: u64, kind: Censor },
    Deblur,
    Upscale { scale: u32 },
}

/// Runs a model on a PNG file and writes a PNG file.
pub trait Model: Send + Sync {
    /// Blocks until the output is written. `progress` takes values from 0 to 1; once `stop`
    /// says so the model gives up and returns any failure.
    fn run(
        &self,
        work: Work,
        input: &Path,
        output: &Path,
        visible: bool,
        progress: &dyn Fn(f32),
        stop: &dyn Fn() -> bool,
    ) -> Result<(), Failure>;
    /// Revisions of the installed models, which enter every result's key.
    fn revisions(&self) -> Revisions;
    /// Whether a step that needs a model can run now. Jobs that need a missing step wait
    /// without starting, so they show as waiting rather than as stuck.
    fn ready(&self, _op: Op) -> bool {
        true
    }
    fn cream_ready(&self) -> bool {
        self.ready(Op::Reconstruct)
    }
}

/// The next job to start: the page on screen first, then in order, skipping jobs whose
/// model steps can't run yet.
fn next_runnable(queue: &Queue, model: &dyn Model) -> Option<u64> {
    if queue.held {
        return None;
    }
    queue
        .jobs()
        .iter()
        .filter(|j| j.state == JobState::Queued)
        .filter(|j| {
            j.recipe
                .ops()
                .into_iter()
                .filter(|op| op.needs_model())
                .all(|op| match op {
                    Op::Reconstruct if j.recipe.uses_diffusion_cream() => model.cream_ready(),
                    _ => model.ready(op),
                })
        })
        .min_by_key(|j| (queue.priority(j), j.id))
        .map(|j| j.id)
}

/// Reads the bytes of page `index` (from 1) of a book, as stored.
pub type Source = Arc<dyn Fn(&str, usize) -> io::Result<Vec<u8>> + Send + Sync>;

/// Why a page was finished without a picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Skip {
    /// Detection alone ran; its masks are kept for review.
    MasksOnly,
    /// Detection found regions to review, but no image was requested or generated.
    Review,
    /// Nothing on the page needed a change.
    Clean,
}

impl Skip {
    fn code(self) -> &'static str {
        match self {
            Self::MasksOnly => "masks-only",
            Self::Review => "review",
            Self::Clean => "clean",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BatchState {
    Running,
    Queued,
    Paused,
    Done,
    Failed(Failure),
    Cancelled,
}

/// One request: a page, a range or a book.
#[derive(Clone, Debug, PartialEq)]
pub struct Batch {
    pub id: u64,
    pub book: String,
    pub recipe: Recipe,
    pub total: usize,
    pub finished: usize,
    pub done: usize,
    pub skipped: usize,
    /// A page in this batch with detections to inspect, even without a preview.
    pub review_page: Option<usize>,
    /// First page whose preview from this batch still exists.
    pub compare_page: Option<usize>,
    /// Available previews whose pages do not have a chosen version yet.
    pub unused: usize,
    pub failed: usize,
    pub state: BatchState,
    /// The page being worked on, from 1, and its progress from 0 to 1.
    pub current: Option<(usize, f32)>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snapshot {
    pub batches: Vec<Batch>,
    pub usage: Usage,
    pub limit: Option<u64>,
}

/// A stored result of one page.
#[derive(Clone, Debug, PartialEq)]
pub struct Variant {
    pub id: String,
    pub accepted: bool,
    pub ops: Vec<Op>,
    pub seed: u64,
    pub width: u32,
    pub height: u32,
    pub bytes: u64,
    pub path: PathBuf,
}

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
struct Books {
    /// Only the direct Decen action opts into automatic activation, including after restart.
    #[serde(default)]
    automatic: std::collections::BTreeSet<u64>,
    /// Batch id to book and recipe.
    batches: BTreeMap<u64, (String, Recipe)>,
    next: u64,
    /// SHA-256 of each job's original when it was queued.
    #[serde(default)]
    sources: BTreeMap<u64, String>,
}

struct State {
    queue: Queue,
    books: Books,
    store: Store,
    shutdown: bool,
}

struct Inner {
    root: PathBuf,
    model: Arc<dyn Model>,
    source: Source,
    state: Mutex<State>,
    wake: Condvar,
    changed: async_channel::Sender<()>,
}

pub struct Pipeline {
    inner: Arc<Inner>,
    worker: Option<JoinHandle<()>>,
    /// Fires after any change a view may show.
    pub changed: async_channel::Receiver<()>,
}

/// The id of page `page` (from 1) of `book`. Pages are known by their place in reading order.
pub fn page_id(book: &str, page: usize) -> PageId {
    let index = page.saturating_sub(1);
    PageId::new(book, index as u32, index.to_string())
}

fn masks_path(root: &Path, page: &PageId) -> PathBuf {
    root.join("masks").join(format!(
        "{}.json",
        digest(format!("{}\n{}", page.book, page.index).as_bytes())
    ))
}

fn read_masks(root: &Path, page: &PageId) -> Option<PageMasks> {
    serde_json::from_slice(&fs::read(masks_path(root, page)).ok()?).ok()
}

fn write_masks(root: &Path, page: &PageId, masks: &PageMasks) -> koma_restore::Result<()> {
    write_atomic(&masks_path(root, page), &serde_json::to_vec(masks)?)
}

/// The mask that enters a result's key: a person's edits when there are any, otherwise the
/// detection, which the key names on its own.
fn keyed_mask(masks: Option<&PageMasks>) -> Option<Mask> {
    masks
        .filter(|m| !m.edits.is_empty())
        .map(PageMasks::accepted)
}

/// A bar and a mosaic with the same outline use different conditioning and samplers.
fn result_key(
    source: &str,
    page: &PageId,
    recipe: &Recipe,
    mask: Option<&Mask>,
    masks: Option<&PageMasks>,
    revisions: &Revisions,
) -> VariantKey {
    let mut key = VariantKey::new(source, page, recipe, mask, revisions);
    // Do not reuse a batch result from before the output check, even on an unedited page.
    if recipe.uses_diffusion_cream() && recipe.detect.is_some() {
        key.runtime.push_str(":bar-check-1");
    }
    if recipe.uses_diffusion_cream()
        && let (Some(selection), Some(masks)) = (mask, masks)
    {
        let [(_, bars), (_, mosaics)] = masks.cream_masks(selection);
        key.mask = digest(format!("{}:{}", bars.digest(), mosaics.digest()).as_bytes());
        let [checkpoint, union] = &*super::manifest::CREAM_MODELS;
        if let Some((_, revision)) = key.models.iter_mut().find(|(op, _)| *op == Op::Reconstruct) {
            *revision = format!(
                "DiffusionCreamPy/1:{}:{}",
                checkpoint.artifact.sha256, union.artifact.sha256
            );
        }
    }
    key
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
    fn changed(&self) {
        let _ = self.changed.try_send(());
    }
    fn save(&self, state: &State) {
        let _ = state.queue.save(&self.root.join("queue.json"));
        if let Ok(bytes) = serde_json::to_vec(&state.books) {
            let _ = write_atomic(&self.root.join("batches.json"), &bytes);
        }
    }
    fn running(&self, id: u64, run: u64) -> bool {
        self.lock()
            .queue
            .get(id)
            .is_some_and(|j| matches!(j.state, JobState::Running { run: r, .. } if r == run))
    }
}

impl Pipeline {
    /// Opens the results below `root` and starts the worker. Jobs a crash interrupted are
    /// queued again.
    pub fn open(root: &Path, model: Arc<dyn Model>, source: Source) -> koma_restore::Result<Self> {
        fs::create_dir_all(root)?;
        let (store, _) = Store::open(&root.join("results"))?;
        let (queue, _) = Queue::load(&root.join("queue.json"))?;
        let books = fs::read(root.join("batches.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        let _ = fs::remove_dir_all(root.join("work"));
        let (tx, rx) = async_channel::bounded(1);
        let inner = Arc::new(Inner {
            root: root.to_path_buf(),
            model,
            source,
            state: Mutex::new(State {
                queue,
                books,
                store,
                shutdown: false,
            }),
            wake: Condvar::new(),
            changed: tx,
        });
        let worker = {
            let inner = inner.clone();
            std::thread::Builder::new()
                .name("koma-restore".into())
                .spawn(move || work(inner))?
        };
        Ok(Self {
            inner,
            worker: Some(worker),
            changed: rx,
        })
    }

    /// Queues pages of books with one recipe, one batch per book. The page on screen, if it is
    /// among them, runs first. Work already done or queued with the same key is reused.
    pub fn enqueue(
        &self,
        books: &[(String, Vec<usize>)],
        recipe: &Recipe,
        visible: Option<(String, usize)>,
    ) -> Vec<u64> {
        self.submit(books, recipe, visible, false)
    }

    pub fn decen_books(
        &self,
        books: &[(String, Vec<usize>)],
        visible: Option<(String, usize)>,
    ) -> Vec<u64> {
        self.submit(books, &Recipe::decensor_book(), visible, true)
    }

    fn submit(
        &self,
        books: &[(String, Vec<usize>)],
        recipe: &Recipe,
        visible: Option<(String, usize)>,
        automatic: bool,
    ) -> Vec<u64> {
        let revisions = self.inner.model.revisions();
        let mut keyed = vec![];
        for (book, pages) in books {
            let mut jobs = vec![];
            for &page in pages {
                let id = page_id(book, page);
                // A missing page belongs in the batch too. The worker reports it as a
                // failure instead of silently decreasing the requested page count.
                let source = (self.inner.source)(book, page)
                    .ok()
                    .map(|bytes| digest(&bytes));
                let masks = read_masks(&self.inner.root, &id)
                    .filter(|m| m.source.is_none() || m.source == source);
                let key = result_key(
                    source.as_deref().unwrap_or("missing"),
                    &id,
                    recipe,
                    keyed_mask(masks.as_ref()).as_ref(),
                    masks.as_ref(),
                    &revisions,
                );
                let reviewed = if recipe.uses_diffusion_cream() {
                    masks
                } else {
                    None
                };
                let request = if automatic {
                    format!("direct:{}", key.id())
                } else {
                    key.id()
                };
                jobs.push((id, request, source, reviewed));
            }
            keyed.push((book.clone(), jobs));
        }
        let mut state = self.inner.lock();
        let mut batches = vec![];
        for (book, jobs) in keyed {
            if jobs.is_empty() {
                continue;
            }
            let batch = state.books.next + 1;
            let mut added = false;
            for (id, key, source, reviewed) in jobs {
                let State { queue, store, .. } = &mut *state;
                let job = queue.enqueue_page(&key, &id, recipe, batch, reviewed.as_ref(), |v| {
                    store.get(v).is_some()
                });
                added |= queue.get(job).is_some_and(|j| j.batch == batch);
                if let Some(source) = source {
                    state.books.sources.entry(job).or_insert(source);
                }
            }
            if added {
                if automatic {
                    state.books.automatic.insert(batch);
                }
                state.books.next = batch;
                state.books.batches.insert(batch, (book, recipe.clone()));
                batches.push(batch);
            }
        }
        if let Some((book, page)) = visible {
            state.queue.set_visible(Some(page_id(&book, page)));
        }
        self.inner.save(&state);
        drop(state);
        self.inner.wake.notify_all();
        self.inner.changed();
        batches
    }

    /// The page a person looks at runs before everything else.
    pub fn set_visible(&self, visible: Option<(String, usize)>) {
        self.inner
            .lock()
            .queue
            .set_visible(visible.map(|(book, page)| page_id(&book, page)));
    }

    /// Saves a person's mask edits for a page.
    pub fn save_masks(
        &self,
        book: &str,
        page: usize,
        masks: &PageMasks,
    ) -> koma_restore::Result<()> {
        write_masks(&self.inner.root, &page_id(book, page), masks)
    }

    /// Detected regions and edits of a page, once detection ran.
    pub fn masks(&self, book: &str, page: usize) -> Option<PageMasks> {
        read_masks(&self.inner.root, &page_id(book, page))
    }

    pub fn has_masks(&self, book: &str, page: usize) -> bool {
        masks_path(&self.inner.root, &page_id(book, page)).is_file()
    }

    pub fn job_state(&self, id: u64) -> Option<JobState> {
        self.inner.lock().queue.get(id).map(|j| j.state.clone())
    }

    /// Runs a page again with corrected masks and a seed, ahead of other work. Older unfinished
    /// work on the page is cancelled so it can't land after this.
    pub fn rerun_region(
        &self,
        book: &str,
        page: usize,
        masks: &PageMasks,
        recipe: &Recipe,
        seed: u64,
    ) -> koma_restore::Result<u64> {
        let id = page_id(book, page);
        let bytes = (self.inner.source)(book, page)?;
        let source = digest(&bytes);
        if masks.source.as_ref().is_some_and(|s| s != &source) {
            return Err(koma_restore::Error::Invalid(
                Failure::SourceChanged.code().into(),
            ));
        }
        let accepted = masks.accepted();
        if accepted.is_empty() {
            return Err(koma_restore::Error::Invalid("empty mask".into()));
        }
        write_masks(&self.inner.root, &id, masks)?;
        let recipe = recipe.with_seed(seed);
        let key = result_key(
            &source,
            &id,
            &recipe,
            Some(&accepted),
            Some(masks),
            &self.inner.model.revisions(),
        )
        .id();
        let mut state = self.inner.lock();
        state.queue.supersede(&id, &key);
        let batch = state.books.next + 1;
        let State { queue, store, .. } = &mut *state;
        let job = queue.enqueue_page(&key, &id, &recipe, batch, Some(masks), |v| {
            store.get(v).is_some()
        });
        if state.queue.get(job).is_some_and(|j| j.batch == batch) {
            state.books.next = batch;
            state.books.batches.insert(batch, (book.to_owned(), recipe));
        }
        state.books.sources.entry(job).or_insert(source);
        state.queue.set_visible(Some(id));
        self.inner.save(&state);
        drop(state);
        self.inner.wake.notify_all();
        self.inner.changed();
        Ok(job)
    }

    fn with_batch(&self, f: impl FnOnce(&mut Queue)) {
        let mut state = self.inner.lock();
        f(&mut state.queue);
        self.inner.save(&state);
        drop(state);
        self.inner.wake.notify_all();
        self.inner.changed();
    }
    pub fn pause(&self, batch: u64) {
        self.with_batch(|q| {
            q.pause_batch(batch);
        });
    }
    pub fn resume(&self, batch: u64) {
        self.with_batch(|q| {
            q.resume_batch(batch);
        });
    }
    pub fn cancel(&self, batch: u64) {
        self.with_batch(|q| {
            q.cancel_batch(batch);
        });
    }
    pub fn retry_failed(&self, batch: u64) {
        self.with_batch(|q| {
            q.retry_failed(Some(batch));
        });
    }

    pub fn snapshot(&self) -> Snapshot {
        let state = self.inner.lock();
        let chosen: std::collections::HashSet<_> = state
            .store
            .entries()
            .filter(|e| e.kind == Kind::Accepted)
            .map(|e| e.page())
            .collect();
        let mut batches = vec![];
        for (&id, (book, recipe)) in state.books.batches.iter().rev() {
            let s = state.queue.summary(Some(id));
            if s.total() == 0 {
                continue;
            }
            let jobs = state.queue.jobs().iter().filter(|j| j.batch == id);
            let current = jobs.clone().find_map(|j| match j.state {
                JobState::Running { progress, .. } => Some((j.page.index as usize + 1, progress)),
                _ => None,
            });
            let failure = jobs.clone().find_map(|j| match &j.state {
                JobState::Failed { error } => Failure::from_code(error),
                _ => None,
            });
            let mut unused = 0;
            let compare_page = jobs
                .clone()
                .filter_map(|j| match &j.state {
                    JobState::Done { variant } if state.store.get(variant).is_some() => {
                        if !chosen.contains(&j.page) {
                            unused += 1;
                        }
                        Some(j.page.index as usize + 1)
                    }
                    _ => None,
                })
                .min();
            let review_page = jobs
                .filter_map(|j| match &j.state {
                    JobState::Skipped { reason }
                        if reason == Skip::Review.code() || reason == Skip::MasksOnly.code() =>
                    {
                        Some((reason != Skip::Review.code(), j.page.index as usize + 1))
                    }
                    _ => None,
                })
                .min()
                .map(|(_, page)| page);
            let state = if s.running > 0 {
                BatchState::Running
            } else if s.queued > 0 {
                BatchState::Queued
            } else if s.paused > 0 {
                BatchState::Paused
            } else if s.done + s.skipped == 0 && s.failed > 0 {
                BatchState::Failed(failure.unwrap_or(Failure::WorkerStopped))
            } else if s.cancelled == s.total() {
                BatchState::Cancelled
            } else {
                BatchState::Done
            };
            batches.push(Batch {
                id,
                book: book.clone(),
                recipe: recipe.clone(),
                total: s.total(),
                finished: s.finished(),
                done: s.done,
                skipped: s.skipped,
                review_page,
                compare_page,
                unused,
                failed: s.failed,
                state,
                current,
            });
        }
        Snapshot {
            batches,
            usage: state.store.usage(),
            limit: state.store.limit(),
        }
    }

    /// Stored results of a page, most recent first.
    pub fn variants(&self, book: &str, page: usize) -> Vec<Variant> {
        let id = page_id(book, page);
        let state = self.inner.lock();
        let mut found: Vec<_> = state.store.for_page(&id).cloned().collect();
        found.sort_by_key(|e| std::cmp::Reverse(e.used));
        found
            .into_iter()
            .map(|e| Variant {
                path: state.store.path(&e.id),
                accepted: e.kind == Kind::Accepted,
                ops: e.key.settings.iter().map(|(op, _)| *op).collect(),
                seed: e.key.seed,
                width: e.width,
                height: e.height,
                bytes: e.bytes,
                id: e.id,
            })
            .collect()
    }

    /// The result a person chose for a page.
    pub fn accepted(&self, book: &str, page: usize) -> Option<Variant> {
        self.variants(book, page).into_iter().find(|v| v.accepted)
    }

    /// Whether any page of a book has a stored result.
    pub fn has_results(&self, book: &str) -> bool {
        self.inner
            .lock()
            .store
            .entries()
            .any(|e| e.page().book == book)
    }

    /// Accept only this finished batch's still-available previews. Validate files off
    /// the queue lock and recheck the user's choices before one atomic index write.
    pub fn use_previews(&self, batch: u64, expected: usize) -> Result<(), Failure> {
        let entries = {
            let state = self.inner.lock();
            let (_, recipe) = state
                .books
                .batches
                .get(&batch)
                .ok_or(Failure::ModelOutput)?;
            if !recipe.uses_diffusion_cream() || recipe.detect.is_none() {
                return Err(Failure::Unsupported);
            }
            let mut entries = Vec::new();
            for job in state.queue.jobs().iter().filter(|j| j.batch == batch) {
                if !job.state.is_final() {
                    return Err(Failure::ModelOutput);
                }
                if let JobState::Done { variant } = &job.state
                    && let Some(entry) = state.store.get(variant)
                    && entry.page() == &job.page
                    && state.store.accepted(entry.page()).is_none()
                {
                    entries.push((entry.clone(), state.store.path(variant)));
                }
            }
            entries
        };
        if entries.is_empty() || entries.len() != expected {
            return Err(Failure::ModelOutput);
        }
        let mut ids = Vec::with_capacity(expected);
        for (entry, path) in entries {
            let page = entry.page();
            let source = (self.inner.source)(&page.book, page.index as usize + 1)
                .map_err(|_| Failure::SourceMissing)?;
            if digest(&source) != entry.key.source {
                return Err(Failure::SourceChanged);
            }
            if digest(&fs::read(path).map_err(|_| Failure::Storage)?) != entry.sha256 {
                return Err(Failure::ModelOutput);
            }
            ids.push(entry.id);
        }
        self.inner
            .lock()
            .store
            .accept_previews(&ids)
            .map_err(|_| Failure::Storage)?;
        self.inner.changed();
        Ok(())
    }

    /// Keeps a result for good and makes it the page's only accepted one.
    pub fn accept(&self, id: &str) -> koma_restore::Result<()> {
        let mut state = self.inner.lock();
        let page = state
            .store
            .get(id)
            .map(|e| e.page().clone())
            .ok_or_else(|| koma_restore::Error::NotFound(format!("result {id}")))?;
        let others: Vec<String> = state
            .store
            .for_page(&page)
            .filter(|e| e.id != id && e.kind == Kind::Accepted)
            .map(|e| e.id.clone())
            .collect();
        for other in others {
            state.store.unaccept(&other)?;
        }
        state.store.accept(id)?;
        drop(state);
        self.inner.changed();
        Ok(())
    }

    pub fn discard(&self, id: &str) -> koma_restore::Result<()> {
        self.inner.lock().store.discard(id)?;
        self.inner.changed();
        Ok(())
    }

    /// Removes every result of a book and stops its unfinished work. Originals were never
    /// touched, so the book reads as it did before.
    pub fn revert_book(&self, book: &str) -> koma_restore::Result<()> {
        let mut state = self.inner.lock();
        let batches: Vec<u64> = state
            .books
            .batches
            .iter()
            .filter(|(_, (b, _))| b == book)
            .map(|(id, _)| *id)
            .collect();
        for batch in batches {
            state.queue.cancel_batch(batch);
        }
        state.store.revert_book(book)?;
        self.inner.save(&state);
        drop(state);
        self.inner.changed();
        Ok(())
    }

    pub fn clear_previews(&self) -> koma_restore::Result<()> {
        self.inner.lock().store.clear_previews()?;
        self.inner.changed();
        Ok(())
    }

    pub fn set_limit(&self, limit: Option<u64>) -> koma_restore::Result<()> {
        self.inner.lock().store.set_limit(limit)?;
        self.inner.changed();
        Ok(())
    }

    /// Writes `pages` pages of a book in reading order to a new folder or CBZ: each accepted
    /// result as stored, every other page as its original. Nothing is re-encoded.
    pub fn export(
        &self,
        book: &str,
        pages: usize,
        target: &ExportTarget,
    ) -> koma_restore::Result<ExportReport> {
        let accepted: Vec<Option<PathBuf>> = (1..=pages)
            .map(|p| self.accepted(book, p).map(|v| v.path))
            .collect();
        koma_restore::export::export(target, pages, |i| {
            if let Some(path) = &accepted[i] {
                return Ok(ExportItem {
                    bytes: fs::read(path)?,
                    extension: "png".into(),
                    restored: true,
                });
            }
            let bytes = (self.inner.source)(book, i + 1)?;
            let extension = ::image::guess_format(&bytes)
                .ok()
                .and_then(|f| f.extensions_str().first().copied())
                .unwrap_or("jpg")
                .to_owned();
            Ok(ExportItem {
                bytes,
                extension,
                restored: false,
            })
        })
    }

    /// Asks the worker to stop after the page it is on; its result is still kept.
    pub fn stop(&self) {
        self.inner.lock().shutdown = true;
        self.inner.wake.notify_all();
    }

    pub fn shutdown(&mut self) {
        self.stop();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl Drop for Pipeline {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn work(inner: Arc<Inner>) {
    loop {
        let mut state = inner.lock();
        let (job, run) = loop {
            if state.shutdown {
                return;
            }
            if let Some(id) = next_runnable(&state.queue, inner.model.as_ref())
                && let Ok(run) = state.queue.start(id)
                && let Some(job) = state.queue.get(id).cloned()
            {
                break (job, run);
            }
            // Setup finishing has no event here, so look again now and then.
            state = inner
                .wake
                .wait_timeout(state, std::time::Duration::from_secs(2))
                .map_or_else(|e| e.into_inner().0, |(s, _)| s);
        };
        let visible = state.queue.priority(&job) == koma_restore::Priority::Visible;
        let queued = state.books.sources.get(&job.id).cloned();
        let automatic = state.books.automatic.contains(&job.batch);
        inner.save(&state);
        drop(state);
        inner.changed();
        let outcome = process(&inner, &job, run, visible, queued.as_deref(), automatic);
        let mut state = inner.lock();
        let still = matches!(
            state.queue.get(job.id).map(|j| &j.state),
            Some(JobState::Running { run: r, .. }) if *r == run
        );
        if still {
            let _ = match outcome {
                Ok(Outcome::Result(result)) => {
                    let kind = if automatic && state.store.accepted(&job.page).is_none() {
                        Kind::Accepted
                    } else {
                        Kind::Preview
                    };
                    match state.store.commit(&result.0, &result.1, kind) {
                        Ok(entry) => state.queue.finish(job.id, run, &entry.id),
                        Err(_) => state.queue.fail(job.id, run, Failure::Storage.code(), true),
                    }
                }
                Ok(Outcome::Skipped(skip)) => state.queue.skip(job.id, run, skip.code()),
                Err(Failure::SourceChanged) => {
                    if let Ok(bytes) = (inner.source)(&job.page.book, job.page.index as usize + 1) {
                        let _ = state.store.drop_changed_source(&job.page, &digest(&bytes));
                    }
                    state
                        .queue
                        .fail(job.id, run, Failure::SourceChanged.code(), false)
                }
                Err(failure) => state
                    .queue
                    .fail(job.id, run, failure.code(), failure.retryable()),
            };
        }
        inner.save(&state);
        drop(state);
        let _ = fs::remove_dir_all(inner.root.join("work").join(job.id.to_string()));
        inner.changed();
    }
}

enum Outcome {
    Result(Box<(VariantKey, Raster)>),
    Skipped(Skip),
}

/// Where and how one job's model steps run.
struct Call<'a> {
    inner: &'a Inner,
    folder: &'a Path,
    visible: bool,
    stop: &'a dyn Fn() -> bool,
}

fn model_step(
    call: &Call,
    name: &str,
    work: Work,
    input: &Raster,
    progress: &dyn Fn(f32),
) -> Result<Raster, Failure> {
    let Call {
        inner,
        folder,
        visible,
        stop,
    } = *call;
    fs::create_dir_all(folder).map_err(|_| Failure::Storage)?;
    let source = folder.join(format!("{name}-in.png"));
    let output = folder.join(format!("{name}-out.png"));
    let png = input.encode_png().map_err(|_| Failure::Storage)?;
    fs::write(&source, png).map_err(|_| Failure::Storage)?;
    inner
        .model
        .run(work, &source, &output, visible, progress, stop)?;
    let bytes = fs::read(&output).map_err(|_| Failure::ModelOutput)?;
    let mut raster = Raster::decode(&bytes).map_err(|_| Failure::ModelOutput)?;
    if raster.layout != input.layout {
        raster = Raster::from_image(match input.layout.channels() {
            1 => ::image::DynamicImage::ImageLuma8(raster.to_image().to_luma8()),
            2 => ::image::DynamicImage::ImageLumaA8(raster.to_image().to_luma_alpha8()),
            3 => ::image::DynamicImage::ImageRgb8(raster.to_image().to_rgb8()),
            _ => ::image::DynamicImage::ImageRgba8(raster.to_image().to_rgba8()),
        });
    }
    Ok(raster)
}

fn detect_step(
    call: &Call,
    name: &str,
    input: &Raster,
    settings: &koma_restore::DetectSettings,
    progress: &dyn Fn(f32),
) -> Result<PageMasks, Failure> {
    let Call {
        inner,
        folder,
        visible,
        stop,
    } = *call;
    fs::create_dir_all(folder).map_err(|_| Failure::Storage)?;
    let source = folder.join(format!("{name}-in.png"));
    let output = folder.join(format!("{name}-out.json"));
    let png = input.encode_png().map_err(|_| Failure::Storage)?;
    fs::write(&source, png).map_err(|_| Failure::Storage)?;
    inner
        .model
        .run(Work::Detect, &source, &output, visible, progress, stop)?;
    let raw = koma_restore::detect::ModelOutput::read(&output).map_err(|_| Failure::ModelOutput)?;
    raw.check(input).map_err(|_| Failure::ModelOutput)?;
    koma_restore::Detection::from_model(&raw, settings)
        .map(koma_restore::Detection::into_masks)
        .map_err(|_| Failure::ModelOutput)
}

/// Pack the prepared selection for ComfyUI LoadImage. Its mask is 1 - alpha;
/// the final compositor always retains the page's own alpha channel.
fn cream_input(input: &Raster, mask: &Raster) -> Raster {
    let mut rgba = input.to_image().to_rgba8();
    for (pixel, coverage) in rgba.pixels_mut().zip(&mask.data) {
        pixel[3] = 255 - coverage;
    }
    Raster::from_image(::image::DynamicImage::ImageRgba8(rgba))
}

fn rebuild(
    call: &Call,
    page: &mut Raster,
    regions: &PageMasks,
    mask: &Mask,
    settings: koma_restore::ReconstructSettings,
    progress: &dyn Fn(f32),
) -> Result<(), Failure> {
    let seed = settings.seed;
    let passes = if settings.diffusion_cream {
        regions
            .cream_masks(mask)
            .into_iter()
            .filter(|(_, m)| !m.is_empty())
            .map(|(kind, m)| (Work::DiffusionCream { seed, kind }, m))
            .collect::<Vec<_>>()
    } else {
        vec![(Work::Reconstruct { seed }, mask.clone())]
    };
    let mut part = 0;
    let count = passes.len() as f32;
    for (index, (work, selection)) in passes.into_iter().enumerate() {
        if (call.stop)() {
            return Err(Failure::WorkerStopped);
        }
        let rebuilt = composite::reconstruct(
            page,
            &selection,
            settings.context,
            ModelSize::default(),
            settings.feather,
            |input, model_mask| {
                part += 1;
                let packed = settings
                    .diffusion_cream
                    .then(|| cream_input(input, model_mask));
                let out = model_step(
                    call,
                    &format!("rebuild-{part}"),
                    work,
                    packed.as_ref().unwrap_or(input),
                    &|p| progress((index as f32 + p) / count),
                )
                .map_err(|f| koma_restore::Error::Invalid(f.code().into()))?;
                // MOSS may return a different canvas. SDXL must decode at input size.
                if settings.diffusion_cream
                    && (out.width, out.height) != (input.width, input.height)
                {
                    return Err(koma_restore::Error::Invalid(
                        Failure::ModelOutput.code().into(),
                    ));
                }
                Ok(
                    if out.width.is_multiple_of(input.width)
                        && out.height.is_multiple_of(input.height)
                    {
                        out
                    } else {
                        out.resize(input.width, input.height)
                    },
                )
            },
        )
        .map_err(|e| match e {
            koma_restore::Error::Invalid(code) => {
                Failure::from_code(&code).unwrap_or(Failure::ModelOutput)
            }
            _ => Failure::ModelOutput,
        })?;
        *page = rebuilt.ok_or(Failure::ModelOutput)?;
    }
    Ok(())
}

fn process(
    inner: &Inner,
    job: &koma_restore::Job,
    run: u64,
    visible: bool,
    queued: Option<&str>,
    automatic: bool,
) -> Result<Outcome, Failure> {
    let page = job.page.index as usize + 1;
    let bytes = (inner.source)(&job.page.book, page).map_err(|_| Failure::SourceMissing)?;
    let source = digest(&bytes);
    if queued.is_some_and(|q| q != source) {
        return Err(Failure::SourceChanged);
    }
    let recipe = &job.recipe;
    let stop = || !inner.running(job.id, run);
    let step = |done: f32| {
        let mut state = inner.lock();
        let _ = state.queue.progress(job.id, run, done);
        drop(state);
        inner.changed();
    };
    let mut raster = Raster::decode(&bytes).map_err(|_| Failure::Unreadable)?;
    let folder = inner.root.join("work").join(job.id.to_string());
    let call = Call {
        inner,
        folder: &folder,
        visible,
        stop: &stop,
    };
    let ops = recipe.ops();
    let verify = recipe.detect.filter(|_| recipe.uses_diffusion_cream());
    let total = (ops.len() + usize::from(verify.is_some())).max(1) as f32;
    let mut done_steps = 0f32;
    let mut masks = job
        .reviewed
        .clone()
        .filter(|m| (m.width, m.height) == (raster.width, raster.height))
        .or_else(|| {
            read_masks(&inner.root, &job.page).filter(|m| {
                (m.width, m.height) == (raster.width, raster.height)
                    && m.source.as_ref().is_none_or(|s| s == &source)
            })
        });
    if automatic {
        return direct::run(&call, job, raster, masks, source, &step);
    }
    if let Some(settings) = recipe.detect {
        if masks.is_none() {
            let mut found = detect_step(&call, "detect", &raster, &settings, &|p| {
                step((done_steps + p) / total)
            })?;
            found.source = Some(source.clone());
            write_masks(&inner.root, &job.page, &found).map_err(|_| Failure::Storage)?;
            masks = Some(found);
        }
        done_steps += 1.;
        step(done_steps / total);
    }
    let accepted = masks
        .as_ref()
        .filter(|_| recipe.reconstruct.is_some())
        .map(PageMasks::accepted);
    let keyed = accepted.as_ref().filter(|_| {
        job.reviewed.is_some()
            || recipe.uses_diffusion_cream()
            || masks.as_ref().is_some_and(|m| !m.edits.is_empty())
    });
    let mut changed = false;
    if let Some(settings) = recipe.reconstruct {
        if let (Some(regions), Some(mask)) =
            (masks.as_ref(), accepted.as_ref().filter(|m| !m.is_empty()))
        {
            rebuild(&call, &mut raster, regions, mask, settings, &|p| {
                step((done_steps + p) / total)
            })?;
            // Check the composite at source resolution, before any optional enlargement.
            // Never replace the source masks with detections from generated pixels.
            if let Some(check) = verify {
                if stop() {
                    return Err(Failure::WorkerStopped);
                }
                done_steps += 1.;
                let output = detect_step(&call, "verify", &raster, &check, &|p| {
                    step((done_steps + p) / total)
                })?;
                let original = regions.regions();
                if output.detected.iter().any(|bar| {
                    bar.censor() == Some(Censor::Bar)
                        && !original.iter().any(|r| {
                            r.review == koma_restore::Review::Rejected
                                && r.mask.intersection_area(&bar.mask) == bar.mask.area()
                        })
                }) {
                    return Ok(Outcome::Skipped(Skip::Review));
                }
            }
            changed = true;
        }
        done_steps += 1.;
        step(done_steps / total);
    }
    if stop() {
        return Err(Failure::WorkerStopped);
    }
    if let Some(settings) = recipe.deblur.filter(|d| d.strength > 0.) {
        let sharper = match settings.scope {
            koma_restore::Scope::Area(area) => {
                let area = area.clamp(raster.width, raster.height);
                if area.width == 0 || area.height == 0 {
                    raster.clone()
                } else {
                    let context = area.pad(64, raster.width, raster.height);
                    let sub = raster.crop(context).map_err(|_| Failure::Unreadable)?;
                    let out = model_step(&call, "deblur", Work::Deblur, &sub, &|p| {
                        step((done_steps + p) / total)
                    })?;
                    deblur::apply_area(&raster, area, &out, context, settings.strength)
                        .map_err(|_| Failure::ModelOutput)?
                }
            }
            koma_restore::Scope::Global | koma_restore::Scope::Local => {
                let out = model_step(&call, "deblur", Work::Deblur, &raster, &|p| {
                    step((done_steps + p) / total)
                })?;
                deblur::apply(&raster, &out, settings.strength).map_err(|_| Failure::ModelOutput)?
            }
        };
        if sharper.data != raster.data {
            raster = sharper;
            changed = true;
        }
        done_steps += 1.;
        step(done_steps / total);
    }
    if stop() {
        return Err(Failure::WorkerStopped);
    }
    if let Some(upscale) = recipe.upscale {
        raster = model_step(
            &call,
            "enlarge",
            Work::Upscale {
                scale: upscale.scale.factor(),
            },
            &raster,
            &|p| step((done_steps + p) / total),
        )?;
        changed = true;
        done_steps += 1.;
        step(done_steps / total);
    }
    if !changed
        && recipe.enabled(Op::Detect)
        && masks
            .as_ref()
            .is_some_and(|m| !m.detected.is_empty() || !m.edits.is_empty())
    {
        return Ok(Outcome::Skipped(Skip::Review));
    }
    if !changed {
        return Ok(Outcome::Skipped(Skip::Clean));
    }
    let key = result_key(
        &source,
        &job.page,
        recipe,
        keyed,
        masks.as_ref(),
        &inner.model.revisions(),
    );
    Ok(Outcome::Result(Box::new((key, raster))))
}

/// The runtime as the pipeline's model: one runtime job per step, polled until it settles.
mod direct;

impl Model for super::Service {
    fn run(
        &self,
        work: Work,
        input: &Path,
        output: &Path,
        visible: bool,
        progress: &dyn Fn(f32),
        stop: &dyn Fn() -> bool,
    ) -> Result<(), Failure> {
        let work = match work {
            Work::Detect => super::Work::Detect {
                model: super::DetectModel::HentaiMrcnn268,
            },
            Work::Reconstruct { seed } => super::Work::Decensor { seed },
            Work::DiffusionCream { seed, kind } => super::Work::DiffusionCream { seed, kind },
            Work::Deblur => super::Work::Deblur {
                model: super::DeblurModel::RestormerMotion,
            },
            Work::Upscale { scale } => super::Work::Upscale { scale },
        };
        let id = super::Service::run(
            self,
            super::Job {
                input: input.to_path_buf(),
                output: output.to_path_buf(),
                work,
                priority: if visible { 10 } else { 0 },
            },
        );
        loop {
            if stop() {
                self.cancel(id);
                return Err(Failure::WorkerStopped);
            }
            match self.job(id) {
                Some(super::JobState::Done { .. }) => return Ok(()),
                Some(super::JobState::Running { value, max }) if max > 0 => {
                    progress(value as f32 / max as f32)
                }
                Some(super::JobState::Failed(issue)) => return Err(Failure::of(&issue.fault)),
                Some(super::JobState::Cancelled) | None => return Err(Failure::WorkerStopped),
                _ => {}
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    }

    fn cream_ready(&self) -> bool {
        let status = self.status();
        status.setup == super::Setup::Ready
            && status
                .installed
                .is_some_and(|i| i.features.contains(&super::Feature::DiffusionCream))
    }

    fn ready(&self, op: Op) -> bool {
        let status = self.status();
        let feature = match op {
            Op::Detect => super::Feature::Detect,
            Op::Reconstruct => super::Feature::Decensor,
            Op::Deblur => super::Feature::Deblur,
            Op::Upscale => super::Feature::Upscale,
        };
        status.setup == super::Setup::Ready
            && status
                .installed
                .is_some_and(|i| i.features.contains(&feature))
    }

    fn revisions(&self) -> Revisions {
        let mut revisions = Revisions::default();
        if let Some((installed, manifest)) = self.active_installed() {
            let profile = manifest.profile(&installed.profile);
            let detect = profile
                .and_then(|p| {
                    p.detect
                        .iter()
                        .find(|d| d.id == super::DetectModel::HentaiMrcnn268.id())
                })
                .map(|d| format!("{}:{}", d.id, d.sha256))
                .unwrap_or_else(|| installed.set.clone());
            let reconstruct = profile
                .and_then(|p| p.decensor.as_ref())
                .map(|d| format!("{}:{}", d.adapter, d.adapter_sha256))
                .unwrap_or_else(|| installed.set.clone());
            let deblur = profile
                .and_then(|p| {
                    p.deblur
                        .iter()
                        .find(|d| d.id == super::DeblurModel::RestormerMotion.id())
                })
                .map(|d| format!("{}:{}", d.id, d.sha256))
                .unwrap_or_else(|| installed.set.clone());
            let upscale = profile
                .map(|p| format!("{}:{}", p.upscale.x2_sha256, p.upscale.x4_sha256))
                .unwrap_or_else(|| installed.set.clone());
            revisions.models.insert(Op::Detect, detect);
            revisions.models.insert(Op::Reconstruct, reconstruct);
            revisions.models.insert(Op::Deblur, deblur);
            revisions.models.insert(Op::Upscale, upscale);
            revisions.runtime = installed.id;
        }
        revisions
    }
}
