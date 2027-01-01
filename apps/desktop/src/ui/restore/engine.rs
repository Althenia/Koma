//! The connection to the local runtime and the page pipeline. Requests go to one background
//! thread so the window never waits on files or the runtime; views read a snapshot that is
//! refreshed whenever the pipeline reports a change or setup moves on.

use super::*;
use koma_desktop::restore::{
    Fault, Feature, Notice, Options, Repair, Service, Setup,
    hardware::Device,
    pipeline::{Batch, Failure, Model, Pipeline, Source, Variant, Work},
};
use koma_restore::{PageMasks, Recipe, Revisions};
use std::sync::{
    Mutex, OnceLock,
    atomic::{AtomicBool, Ordering},
    mpsc,
};

pub(super) use koma_desktop::restore::{Phase, Plan};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Disk {
    pub(super) accepted: u64,
    pub(super) previews: u64,
    pub(super) limit: Option<u64>,
    pub(super) free: Option<u64>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) enum SetupView {
    #[default]
    NotInstalled,
    Working(Phase),
    Paused(Phase),
    Ready,
    Failed(Fault),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum ImportState {
    Importing,
    Imported(String),
    Unmatched,
    Failed(Fault),
}

fn embedded_notices() -> Vec<Notice> {
    static NOTICES: OnceLock<Vec<Notice>> = OnceLock::new();
    NOTICES
        .get_or_init(|| koma_desktop::restore::manifest::embedded().notices)
        .clone()
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Snapshot {
    pub(super) setup: SetupView,
    /// Installed and usable steps.
    pub(super) features: Vec<Feature>,
    /// What installing the missing steps would take.
    pub(super) plan: Option<Plan>,
    pub(super) device: Option<Device>,
    /// Why reconstruction can't run on this computer.
    pub(super) blocker: Option<Fault>,
    /// Why no runtime fits this computer at all.
    pub(super) unsupported: Option<Fault>,
    pub(super) runtime_bytes: u64,
    pub(super) notices: Vec<Notice>,
    pub(super) repair: Option<Repair>,
    pub(super) import: Option<ImportState>,
    pub(super) batches: Vec<Batch>,
    pub(super) disk: Disk,
}

impl Snapshot {
    pub(super) fn ready_for(&self, features: &[Feature]) -> bool {
        self.setup == SetupView::Ready && features.iter().all(|f| self.features.contains(f))
    }

    /// The steps worth installing here: rebuilding is left out when the runtime reports
    /// why it can't run on this computer, such as a processor without graphics.
    pub(super) fn installable(&self, features: &[Feature]) -> Vec<Feature> {
        plan::installable(features, self.blocker.is_none())
    }
}

#[derive(Clone, Debug)]
pub(super) enum Request {
    Provision(Vec<Feature>),
    PauseSetup,
    ResumeSetup,
    CancelSetup,
    Repair,
    RemoveRuntime,
    ImportFile(PathBuf),
    Enqueue {
        automatic: bool,
        books: Vec<(Gallery, Vec<usize>)>,
        recipe: Recipe,
        visible: Option<(String, usize)>,
    },
    Visible(Option<(String, usize)>),
    PauseBatch(u64),
    ResumeBatch(u64),
    CancelBatch(u64),
    RetryFailed(u64),
    Rerun {
        book: Gallery,
        page: usize,
        masks: PageMasks,
        recipe: Recipe,
        reply: mpsc::Sender<Result<u64, Failure>>,
    },
    SaveMasks {
        book: String,
        page: usize,
        masks: PageMasks,
    },
    Accept(String),
    Discard(String),
    RevertBook(String),
    ClearPreviews,
    Limit(Option<u64>),
    Unload,
}

/// Books the pipeline may read, and where downloads live.
#[derive(Default)]
struct Shelf {
    books: HashMap<String, Gallery>,
    folder: PathBuf,
}

/// The runtime, started on the request thread the first time anything needs it.
struct Lazy(Arc<OnceLock<Service>>);

impl Lazy {
    fn get(&self) -> &Service {
        self.0
            .get_or_init(|| Service::open(Options::for_user(&root())))
    }
}

impl Model for Lazy {
    fn run(
        &self,
        work: Work,
        input: &std::path::Path,
        output: &std::path::Path,
        visible: bool,
        progress: &dyn Fn(f32),
        stop: &dyn Fn() -> bool,
    ) -> Result<(), Failure> {
        Model::run(self.get(), work, input, output, visible, progress, stop)
    }
    fn revisions(&self) -> Revisions {
        self.get().revisions()
    }
    fn ready(&self, op: koma_restore::Op) -> bool {
        Model::ready(self.get(), op)
    }
    fn cream_ready(&self) -> bool {
        Model::cream_ready(self.get())
    }
}

pub(super) struct Probe {
    pipeline: Option<Arc<Pipeline>>,
    service: Arc<OnceLock<Service>>,
    repair_pending: Arc<AtomicBool>,
    import: Arc<Mutex<Option<ImportState>>>,
}

impl Probe {
    /// Reads the current state of setup, the device, jobs and storage.
    pub(super) fn read(&self, wanted: &[Feature]) -> Snapshot {
        let mut snap = Snapshot {
            notices: embedded_notices(),
            import: self
                .import
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone(),
            ..Snapshot::default()
        };
        if let Some(service) = self.service.get() {
            let status = service.status();
            snap.setup = match status.setup {
                Setup::NotInstalled => SetupView::NotInstalled,
                Setup::Working(p) => SetupView::Working(p),
                Setup::Paused(p) => SetupView::Paused(p),
                Setup::Ready => SetupView::Ready,
                Setup::Failed(issue) => SetupView::Failed(issue.fault),
            };
            snap.features = status
                .installed
                .as_ref()
                .map(|i| i.features.clone())
                .unwrap_or_default();
            snap.device = status.device;
            snap.blocker = status.decensor_blocker;
            snap.unsupported = status.choice.err();
            snap.runtime_bytes = status.usage;
            snap.notices = service.notices();
            snap.repair = if self.repair_pending.load(Ordering::Acquire) {
                Some(Repair::Checking)
            } else {
                status.repair
            };
            let missing: Vec<_> = snap
                .installable(wanted)
                .into_iter()
                .filter(|f| !snap.features.contains(f))
                .collect();
            if !missing.is_empty() {
                snap.plan = service.plan(&missing).ok();
            }
        }
        if let Some(p) = &self.pipeline {
            let s = p.snapshot();
            snap.batches = s.batches;
            snap.disk = Disk {
                accepted: s.usage.accepted,
                previews: s.usage.previews,
                limit: s.limit,
                free: koma_desktop::restore::hardware::free_space(&root()),
            };
        }
        snap
    }
}

pub(in crate::ui) struct Engine {
    pub(super) snapshot: Snapshot,
    pipeline: Option<Arc<Pipeline>>,
    service: Arc<OnceLock<Service>>,
    repair_pending: Arc<AtomicBool>,
    import: Arc<Mutex<Option<ImportState>>>,
    shelf: Arc<Mutex<Shelf>>,
    requests: Option<mpsc::Sender<Request>>,
    /// Set when the request thread changed something a view shows.
    pub(super) changed: Option<async_channel::Receiver<()>>,
    registered: bool,
    waking: std::cell::Cell<bool>,
}

impl Default for Engine {
    fn default() -> Self {
        Self::open()
    }
}

fn handle(
    request: Request,
    pipeline: &Pipeline,
    service: &Lazy,
    repair_pending: &AtomicBool,
    import: &Mutex<Option<ImportState>>,
) {
    let s = || service.get();
    match request {
        Request::Provision(features) => s().provision(&features),
        Request::PauseSetup => s().pause(),
        Request::ResumeSetup => s().resume(),
        Request::CancelSetup => s().stop_setup(),
        Request::Repair => {
            s().repair();
            repair_pending.store(false, Ordering::Release);
        }
        Request::RemoveRuntime => {
            let _ = s().remove();
        }
        Request::ImportFile(path) => {
            let outcome = match s().import(&path) {
                Ok(Some(name)) => ImportState::Imported(name),
                Ok(None) => ImportState::Unmatched,
                Err(issue) => ImportState::Failed(issue.fault),
            };
            *import.lock().unwrap_or_else(|e| e.into_inner()) = Some(outcome);
        }
        Request::Enqueue {
            automatic,
            books,
            recipe,
            visible,
        } => {
            let books: Vec<_> = books.into_iter().map(|(g, pages)| (g.url, pages)).collect();
            if automatic {
                pipeline.decen_books(&books, visible);
            } else {
                pipeline.enqueue(&books, &recipe, visible);
            }
        }
        Request::Visible(visible) => pipeline.set_visible(visible),
        Request::PauseBatch(b) => pipeline.pause(b),
        Request::ResumeBatch(b) => pipeline.resume(b),
        Request::CancelBatch(b) => pipeline.cancel(b),
        Request::RetryFailed(b) => pipeline.retry_failed(b),
        Request::Rerun {
            book,
            page,
            masks,
            recipe,
            reply,
        } => {
            let result = pipeline
                .rerun_region(&book.url, page, &masks, &recipe, recipe.seed())
                .map_err(|error| match error {
                    koma_restore::Error::Invalid(code) => {
                        Failure::from_code(&code).unwrap_or(Failure::ModelOutput)
                    }
                    koma_restore::Error::Io(e) if e.kind() == std::io::ErrorKind::NotFound => {
                        Failure::SourceMissing
                    }
                    _ => Failure::Storage,
                });
            if let Ok(id) = result
                && matches!(pipeline.job_state(id), Some(koma_restore::JobState::Queued))
                && !service.cream_ready()
            {
                s().provision(&[Feature::DiffusionCream]);
            }
            let _ = reply.send(result);
        }
        Request::SaveMasks { book, page, masks } => {
            let _ = pipeline.save_masks(&book, page, &masks);
        }
        Request::Accept(id) => {
            let _ = pipeline.accept(&id);
        }
        Request::Discard(id) => {
            let _ = pipeline.discard(&id);
        }
        Request::RevertBook(book) => {
            let _ = pipeline.revert_book(&book);
        }
        Request::ClearPreviews => {
            let _ = pipeline.clear_previews();
        }
        Request::Limit(limit) => {
            let _ = pipeline.set_limit(limit);
        }
        Request::Unload => s().unload(),
    }
}

impl Engine {
    fn open() -> Self {
        let service = Arc::new(OnceLock::new());
        let repair_pending = Arc::new(AtomicBool::new(false));
        let import = Arc::new(Mutex::new(None));
        let shelf = Arc::new(Mutex::new(Shelf::default()));
        let reader = shelf.clone();
        let source: Source = Arc::new(move |book: &str, page: usize| {
            let (g, folder) = {
                let shelf = reader.lock().unwrap_or_else(|e| e.into_inner());
                let g = shelf.books.get(book).cloned();
                (g, shelf.folder.clone())
            };
            let g = g.ok_or_else(|| std::io::Error::from(std::io::ErrorKind::NotFound))?;
            net::read_page(&g, page, &folder).map_err(std::io::Error::other)
        });
        let model = Arc::new(Lazy(service.clone()));
        let Ok(pipeline) = Pipeline::open(&root().join("Restoration"), model, source) else {
            return Self {
                snapshot: Snapshot {
                    notices: embedded_notices(),
                    ..Snapshot::default()
                },
                pipeline: None,
                service,
                repair_pending,
                import,
                shelf,
                requests: None,
                changed: None,
                registered: false,
                waking: Default::default(),
            };
        };
        let pipeline = Arc::new(pipeline);
        let changed = pipeline.changed.clone();
        let (tx, rx) = mpsc::channel::<Request>();
        let worker = pipeline.clone();
        let lazy = Lazy(service.clone());
        let pending = repair_pending.clone();
        let imported = import.clone();
        let _ = std::thread::Builder::new()
            .name("koma-restore-requests".into())
            .spawn(move || {
                while let Ok(request) = rx.recv() {
                    handle(request, &worker, &lazy, &pending, &imported);
                }
            });
        Self {
            snapshot: Snapshot {
                notices: embedded_notices(),
                ..Snapshot::default()
            },
            pipeline: Some(pipeline),
            service,
            repair_pending,
            import,
            shelf,
            requests: Some(tx),
            changed: Some(changed),
            registered: false,
            waking: Default::default(),
        }
    }

    pub(super) fn send(&mut self, request: Request) {
        let books: Vec<Gallery> = match &request {
            Request::Enqueue { books, .. } => books.iter().map(|(g, _)| g.clone()).collect(),
            Request::Rerun { book, .. } => vec![book.clone()],
            _ => vec![],
        };
        if !books.is_empty() {
            let mut shelf = self.shelf.lock().unwrap_or_else(|e| e.into_inner());
            for g in books {
                shelf.books.insert(g.url.clone(), g);
            }
        }
        let mark = match &request {
            Request::Repair => Some(true),
            Request::ImportFile(_) => Some(false),
            _ => None,
        };
        if let Some(tx) = &self.requests {
            if let Some(is_repair) = mark {
                if is_repair {
                    self.repair_pending.store(true, Ordering::Release);
                    self.snapshot.repair = Some(Repair::Checking);
                } else {
                    *self.import.lock().unwrap_or_else(|e| e.into_inner()) =
                        Some(ImportState::Importing);
                    self.snapshot.import = Some(ImportState::Importing);
                }
            }
            if tx.send(request).is_err()
                && let Some(is_repair) = mark
            {
                if is_repair {
                    self.repair_pending.store(false, Ordering::Release);
                    self.snapshot.repair = None;
                } else {
                    *self.import.lock().unwrap_or_else(|e| e.into_inner()) = None;
                    self.snapshot.import = None;
                }
            }
        }
    }

    /// Lets the pipeline read the books of the library, including work queued before a restart.
    pub(super) fn register(&mut self, books: &[Gallery], folder: PathBuf) {
        let mut shelf = self.shelf.lock().unwrap_or_else(|e| e.into_inner());
        shelf.folder = folder;
        if !self.registered {
            self.registered = true;
            for g in books {
                shelf.books.insert(g.url.clone(), g.clone());
            }
        }
    }

    /// What reads the state off the window's thread.
    pub(super) fn probe(&self) -> Probe {
        Probe {
            pipeline: self.pipeline.clone(),
            service: self.service.clone(),
            repair_pending: self.repair_pending.clone(),
            import: self.import.clone(),
        }
    }

    /// Starts the runtime in the background so its state can be shown.
    pub(in crate::ui) fn wake(&self) {
        let service = self.service.clone();
        if service.get().is_none() && !self.waking.replace(true) {
            std::thread::spawn(move || {
                Lazy(service).get();
            });
        }
    }

    /// Stored results of a page, newest first.
    pub(in crate::ui) fn variants(&self, book: &str, page: usize) -> Vec<Variant> {
        self.pipeline
            .as_ref()
            .map(|p| p.variants(book, page))
            .unwrap_or_default()
    }
    pub(in crate::ui) fn has_page(&self, book: &str, page: usize) -> bool {
        !self.variants(book, page).is_empty()
    }
    pub(in crate::ui) fn has_masks(&self, book: &str, page: usize) -> bool {
        self.pipeline
            .as_ref()
            .is_some_and(|p| p.has_masks(book, page))
    }
    pub(super) fn job_state(&self, id: u64) -> Option<koma_restore::JobState> {
        self.pipeline.as_ref()?.job_state(id)
    }
    pub(super) fn accepted(&self, book: &str, page: usize) -> Option<Variant> {
        self.pipeline.as_ref()?.accepted(book, page)
    }
    pub(super) fn masks(&self, book: &str, page: usize) -> Option<PageMasks> {
        self.pipeline.as_ref()?.masks(book, page)
    }
    pub(in crate::ui) fn latest_batch(&self, book: &str) -> Option<&Batch> {
        self.snapshot
            .batches
            .iter()
            .find(|batch| batch.book == book)
    }
    pub(in crate::ui) fn has_results(&self, book: &str) -> bool {
        self.pipeline.as_ref().is_some_and(|p| p.has_results(book))
    }
    /// Runs on a background thread: it reads every page.
    pub(super) fn exporter(&self) -> Option<Arc<Pipeline>> {
        self.pipeline.clone()
    }

    /// Stops the runtime and every process it started, before Koma quits.
    pub(in crate::ui) fn shutdown(&mut self) {
        self.requests = None;
        if let Some(p) = self.pipeline.take() {
            p.stop();
        }
        if let Some(service) = self.service.get() {
            service.shutdown();
        }
    }
}
