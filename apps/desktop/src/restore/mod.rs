//! Koma's local image runtime: a pinned, private ComfyUI with the MOSS decensor graph
//! and a manga upscaler, installed and supervised by Koma.
//!
//! [`Service`] is what the reader and Settings use. It installs what a job needs the
//! first time it runs, keeps one runtime process for heavy work, runs one job at a time
//! with the visible page first, releases device memory when idle and stops everything it
//! started when Koma quits. All files live below one Koma-owned folder.

pub mod detect;
pub mod fault;
pub mod fetch;
pub mod graph;
pub mod hardware;
pub mod install;
pub mod manifest;
pub mod pipeline;
pub mod process;
pub mod provision;
pub mod runtime;
pub mod store;

pub use detect::{Bounds, Detection, Region};
pub use fault::{Fault, Issue, Update};
pub use hardware::{Choice, Device, Machine};
pub use manifest::{Artifact, Feature, Manifest, Notice};
pub use provision::{Phase, Plan};
pub use store::Installed;

use fetch::{Control, Halt};
use provision::Problem;
use runtime::{Failure, Runtime, execution_error, out_of_memory};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex, MutexGuard},
    thread::JoinHandle,
    time::{Duration, Instant},
};
use store::Store;

#[derive(Clone, Debug, PartialEq)]
pub enum Setup {
    NotInstalled,
    Working(Phase),
    Paused(Phase),
    Ready,
    Failed(Issue),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Engine {
    Stopped,
    Starting,
    Ready,
    Busy,
    Failed(Issue),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Status {
    /// The runtime this computer gets, or why it gets none.
    pub choice: Result<Choice, Fault>,
    pub installed: Option<Installed>,
    pub setup: Setup,
    pub engine: Engine,
    /// The installed runtime's device test.
    pub device: Option<Device>,
    /// Why reconstruction can't run here, once the device is known.
    pub decensor_blocker: Option<Fault>,
    /// Bytes below the runtime folder.
    pub usage: u64,
    /// The outcome of the last update check.
    pub update: Option<Update>,
    /// The outcome of the last [`Service::repair`].
    pub repair: Option<Repair>,
}

/// Checking installed files against what was installed and the manifest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Repair {
    Checking,
    /// Everything matched.
    Intact,
    /// Damaged models (manifest names) were fetched again; `files` damaged runtime
    /// files meant the set was installed again.
    Repaired {
        models: Vec<String>,
        files: usize,
    },
    Failed(Issue),
}

/// How much [`Inner::install`] does when the features are already installed.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Install {
    /// Nothing.
    Missing,
    /// Fetches and links models that are absent.
    Refresh,
    /// Installs the whole set again.
    Rebuild,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Work {
    /// MOSS-I2I decensor V2 on a prepared crop; the output has the graph's canvas size.
    Decensor { seed: u64 },
    /// The prepared crop encodes the selected pixels as inverse alpha.
    DiffusionCream {
        seed: u64,
        kind: koma_restore::Censor,
    },
    /// Real-CUGAN at 2× or 4×.
    Upscale { scale: u32 },
    /// Censored regions on a whole page. The output is a JSON [`Detection`] with one
    /// mask PNG per region beside it, named `<output stem>-<k>.png`.
    Detect { model: DetectModel },
    /// A deblur model's full output for a whole page, at the page's size and in its mode.
    Deblur { model: DeblurModel },
}

/// The detectors Koma can run, by the stable ids results carry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DetectModel {
    /// hent-AI model 268 (Mask R-CNN), classes `bar` and `mosaic`.
    HentaiMrcnn268,
    /// kitsumed YOLOv11m-seg 2D censorship detector (AGPL-3.0, runtime download only),
    /// upstream classes `Censor Bar` and `Pixelation` mapped to `bar` and `mosaic`.
    Yolo11mSeg2d,
}

impl DetectModel {
    pub const ALL: [Self; 2] = [Self::HentaiMrcnn268, Self::Yolo11mSeg2d];

    pub fn id(self) -> &'static str {
        match self {
            Self::HentaiMrcnn268 => "hentai-mrcnn-268",
            Self::Yolo11mSeg2d => "yolo11m-seg-2d",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|m| m.id() == id)
    }
}

/// The deblur models Koma knows, by the stable ids results carry. A profile ships only
/// those its manifest lists; core's evaluation runs the others through `restore-check`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DeblurModel {
    /// Restormer trained on GoPro motion blur.
    RestormerMotion,
    /// Restormer for single-image defocus blur (DPDD, 8-bit).
    RestormerDefocus,
    /// NAFNet width 64 trained on GoPro motion blur.
    NafnetGopro,
    /// NAFNet width 64 trained on REDS (motion blur with JPEG artifacts).
    NafnetReds,
}

/// The blur a deblur model was trained to remove.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Blur {
    Motion,
    Defocus,
}

impl DeblurModel {
    pub const ALL: [Self; 4] = [
        Self::RestormerMotion,
        Self::RestormerDefocus,
        Self::NafnetGopro,
        Self::NafnetReds,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::RestormerMotion => "restormer-motion",
            Self::RestormerDefocus => "restormer-defocus",
            Self::NafnetGopro => "nafnet-gopro",
            Self::NafnetReds => "nafnet-reds",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|m| m.id() == id)
    }

    /// The network in `koma_nodes/deblur_arch.py` the weights run in.
    pub fn arch(self) -> &'static str {
        match self {
            Self::RestormerMotion | Self::RestormerDefocus => "restormer",
            Self::NafnetGopro | Self::NafnetReds => "nafnet-local",
        }
    }

    pub fn blur(self) -> Blur {
        match self {
            Self::RestormerDefocus => Blur::Defocus,
            _ => Blur::Motion,
        }
    }
}

impl Work {
    fn feature(self) -> Feature {
        match self {
            Self::Decensor { .. } => Feature::Decensor,
            Self::DiffusionCream { .. } => Feature::DiffusionCream,
            Self::Upscale { .. } => Feature::Upscale,
            Self::Detect { .. } => Feature::Detect,
            Self::Deblur { .. } => Feature::Deblur,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Job {
    /// A PNG file; it is copied, never changed.
    pub input: PathBuf,
    /// Where the result is written atomically: a PNG, or for [`Work::Detect`] a JSON
    /// file with its masks beside it.
    pub output: PathBuf,
    pub work: Work,
    /// Higher runs first; the visible page should have the highest.
    pub priority: i32,
}

pub type JobId = u64;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JobState {
    Queued,
    /// Waiting for the runtime to be installed.
    Preparing,
    Running {
        value: u64,
        max: u64,
    },
    Done {
        width: u32,
        height: u32,
        seconds: u64,
    },
    Failed(Issue),
    Cancelled,
}

impl JobState {
    pub fn finished(&self) -> bool {
        matches!(self, Self::Done { .. } | Self::Failed(_) | Self::Cancelled)
    }
}

pub type Address = Arc<dyn Fn(&Artifact) -> String + Send + Sync>;

#[derive(Clone)]
pub struct Options {
    pub root: PathBuf,
    pub manifest: Manifest,
    /// Where signed manifest updates are published; `None` turns update checks off.
    pub remote: Option<String>,
    /// The key remote manifests must be signed with (raw Ed25519, base64).
    pub public_key: String,
    pub address: Address,
    pub https_only: bool,
    pub machine: Machine,
    pub idle_unload: Duration,
    pub idle_stop: Duration,
    pub ready_within: Duration,
    pub smoke: bool,
}

impl Options {
    /// The person's own runtime folder, the built-in manifest and this computer.
    pub fn for_user(data_dir: &Path) -> Self {
        Self {
            root: data_dir.join("runtime"),
            manifest: manifest::embedded(),
            remote: Some(manifest::REMOTE.to_owned()),
            public_key: manifest::PUBLIC_KEY.to_owned(),
            address: Arc::new(|artifact: &Artifact| artifact.url.clone()),
            https_only: true,
            machine: hardware::machine(),
            idle_unload: Duration::from_secs(90),
            idle_stop: Duration::from_secs(15 * 60),
            ready_within: Duration::from_secs(600),
            smoke: true,
        }
    }
}

struct Entry {
    job: Job,
    state: JobState,
    cancel: bool,
}

struct Shared {
    status: Status,
    jobs: BTreeMap<JobId, Entry>,
    next: JobId,
    wanted: Option<Vec<Feature>>,
    unload: bool,
    rollback: bool,
    repair: bool,
    shutdown: bool,
}

struct Inner {
    options: Options,
    store: Store,
    agent: ureq::Agent,
    shared: Mutex<Shared>,
    wake: Condvar,
    control: Mutex<Arc<Control>>,
    /// One provisioning run at a time (jobs and update checks).
    installing: Mutex<()>,
}

pub struct Service {
    inner: Arc<Inner>,
    worker: Mutex<Option<JoinHandle<()>>>,
}

const DEVICE_FILE: &str = "device.json";
const RESTARTS: usize = 3;
const RESTART_WINDOW: Duration = Duration::from_secs(600);

impl Service {
    /// Opens the runtime folder, stops a runtime a crashed Koma left behind, removes
    /// interrupted installs and scratch files, and starts the worker.
    pub fn open(options: Options) -> Self {
        let store = Store::new(&options.root);
        if let Some(text) = install::read_small(&store.runtime_record())
            && let Ok(record) = serde_json::from_str::<process::Record>(&text)
        {
            process::reconcile(&record, store.root());
        }
        let _ = fs::remove_file(store.runtime_record());
        let _ = store.tidy();
        let installed = store.active().map(|(installed, _)| installed);
        let device: Option<Device> = install::read_small(&store.root().join(DEVICE_FILE))
            .and_then(|text| serde_json::from_str(&text).ok());
        let choice = hardware::choose(&options.manifest, &options.machine);
        let status = Status {
            choice,
            setup: if installed.is_some() {
                Setup::Ready
            } else {
                Setup::NotInstalled
            },
            installed,
            engine: Engine::Stopped,
            device,
            decensor_blocker: None,
            usage: store.usage(),
            update: None,
            repair: None,
        };
        let inner = Arc::new(Inner {
            agent: fetch::agent(options.https_only),
            store,
            options,
            shared: Mutex::new(Shared {
                status,
                jobs: BTreeMap::new(),
                next: 1,
                wanted: None,
                unload: false,
                rollback: false,
                repair: false,
                shutdown: false,
            }),
            wake: Condvar::new(),
            control: Mutex::new(Control::new()),
            installing: Mutex::new(()),
        });
        inner.refresh_blocker();
        let worker = {
            let inner = inner.clone();
            std::thread::Builder::new()
                .name("koma-runtime".into())
                .spawn(move || Worker::new(inner).run())
                .expect("the runtime worker starts")
        };
        Self {
            inner,
            worker: Mutex::new(Some(worker)),
        }
    }

    pub fn status(&self) -> Status {
        self.inner.lock().status.clone()
    }

    pub(super) fn active_installed(&self) -> Option<(Installed, Manifest)> {
        self.inner.store.active()
    }

    /// License notices for the active runtime manifest, or the target manifest before install.
    pub fn notices(&self) -> Vec<Notice> {
        let mut notices = self
            .inner
            .target()
            .map(|(manifest, _)| manifest.notices)
            .unwrap_or_else(|_| self.inner.options.manifest.notices.clone());
        notices.extend([
            Notice {
                component: "Animagine XL 4.0 Opt".into(),
                license: "OpenRAIL++".into(),
                origin: "https://huggingface.co/cagliostrolab/animagine-xl-4.0".into(),
            },
            Notice {
                component: "ControlNet Union SDXL ProMax".into(),
                license: "Apache-2.0".into(),
                origin: "https://huggingface.co/xinsir/controlnet-union-sdxl-1.0".into(),
            },
        ]);
        notices
    }

    /// What installing `features` would download and occupy.
    pub fn plan(&self, features: &[Feature]) -> Result<Plan, Issue> {
        let (manifest, profile) = self.inner.target()?;
        let profile = manifest.profile(&profile).ok_or(Fault::NoProfile)?;
        Ok(provision::plan(
            &self.inner.store,
            &manifest,
            profile,
            features,
        ))
    }

    /// Installs `features` ahead of use, for offline reading later.
    pub fn provision(&self, features: &[Feature]) {
        let mut shared = self.inner.lock();
        let mut wanted = shared.wanted.take().unwrap_or_default();
        for feature in features {
            if !wanted.contains(feature) {
                wanted.push(*feature);
            }
        }
        shared.wanted = Some(wanted);
        self.inner.wake.notify_all();
    }

    pub fn pause(&self) {
        self.inner.control().pause();
    }

    pub fn resume(&self) {
        self.inner.control().resume();
        self.inner.wake.notify_all();
    }

    /// Stops a running setup; downloaded parts stay for later.
    pub fn stop_setup(&self) {
        self.inner.control().cancel();
        self.inner.wake.notify_all();
    }

    /// Queues `job`, or returns the unfinished identical job already queued.
    pub fn run(&self, job: Job) -> JobId {
        let mut shared = self.inner.lock();
        if let Some((&id, _)) = shared.jobs.iter().find(|(_, e)| {
            e.job.input == job.input
                && e.job.output == job.output
                && e.job.work == job.work
                && !e.state.finished()
        }) {
            if let Some(entry) = shared.jobs.get_mut(&id) {
                entry.job.priority = entry.job.priority.max(job.priority);
            }
            return id;
        }
        let id = shared.next;
        shared.next += 1;
        shared.jobs.insert(
            id,
            Entry {
                job,
                state: JobState::Queued,
                cancel: false,
            },
        );
        self.inner.wake.notify_all();
        id
    }

    pub fn job(&self, id: JobId) -> Option<JobState> {
        self.inner.lock().jobs.get(&id).map(|e| e.state.clone())
    }

    /// Raises or lowers a queued job, e.g. when the reader turns to its page.
    pub fn prioritize(&self, id: JobId, priority: i32) {
        if let Some(entry) = self.inner.lock().jobs.get_mut(&id) {
            entry.job.priority = priority;
        }
    }

    pub fn cancel(&self, id: JobId) {
        let mut shared = self.inner.lock();
        if let Some(entry) = shared.jobs.get_mut(&id) {
            if matches!(entry.state, JobState::Queued | JobState::Preparing) {
                entry.state = JobState::Cancelled;
            }
            entry.cancel = true;
        }
        self.inner.wake.notify_all();
    }

    /// Forgets finished jobs.
    pub fn clear_finished(&self) {
        self.inner.lock().jobs.retain(|_, e| !e.state.finished());
    }

    /// Checks every installed file and fetches or reinstalls what is damaged. The
    /// runtime stops for it; the outcome appears in [`Status::repair`].
    pub fn repair(&self) {
        let mut shared = self.inner.lock();
        shared.repair = true;
        shared.status.repair = Some(Repair::Checking);
        drop(shared);
        self.inner.wake.notify_all();
    }

    /// Releases models and device memory now.
    pub fn unload(&self) {
        self.inner.lock().unload = true;
        self.inner.wake.notify_all();
    }

    /// Switches back to the set used before the last update.
    pub fn rollback(&self) {
        self.inner.lock().rollback = true;
        self.inner.wake.notify_all();
    }

    /// Checks the published manifest and installs a newer set beside the active one; the
    /// worker switches to it between jobs. Runs on the calling thread.
    pub fn check_update(&self) -> Result<Option<Installed>, Issue> {
        let result = self.inner.update();
        let outcome = match &result {
            Ok(Some(installed)) => Update::Installed {
                set: installed.set.clone(),
            },
            Ok(None) => Update::UpToDate,
            Err(issue) => Update::Failed(issue.clone()),
        };
        self.inner.lock().status.update = Some(outcome);
        self.inner.wake.notify_all();
        result
    }

    /// Copies a model file the person already downloaded into Koma's store if it
    /// matches the manifest. Returns its name.
    pub fn import(&self, file: &Path) -> Result<Option<String>, Issue> {
        let (manifest, profile) = self.inner.target()?;
        let profile = manifest.profile(&profile).ok_or(Fault::NoProfile)?;
        let imported = self.inner.store.import(file, profile).map_err(disk)?;
        self.inner.refresh_usage();
        Ok(imported)
    }

    /// Stops the runtime and deletes every runtime file. Returns the bytes freed.
    pub fn remove(&self) -> Result<u64, Issue> {
        self.stop_setup();
        let mut shared = self.inner.lock();
        for entry in shared.jobs.values_mut() {
            entry.cancel = true;
            if !entry.state.finished() {
                entry.state = JobState::Cancelled;
            }
        }
        shared.status.engine = Engine::Stopped;
        drop(shared);
        self.inner.wake.notify_all();
        let _installing = self
            .inner
            .installing
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        // The worker drops its runtime when it sees no installed set.
        let mut shared = self.inner.lock();
        shared.status.installed = None;
        drop(shared);
        self.inner.wake.notify_all();
        std::thread::sleep(Duration::from_millis(50));
        let freed = self.inner.store.remove_all().map_err(disk)?;
        let _ = fs::remove_file(self.inner.store.root().join(DEVICE_FILE));
        let mut shared = self.inner.lock();
        shared.status.setup = Setup::NotInstalled;
        shared.status.device = None;
        shared.status.usage = self.inner.store.usage();
        *self.inner.control.lock().unwrap_or_else(|e| e.into_inner()) = Control::new();
        Ok(freed)
    }

    /// Stops the worker and every process it started.
    pub fn shutdown(&self) {
        {
            let mut shared = self.inner.lock();
            shared.shutdown = true;
        }
        self.inner.control().cancel();
        self.inner.wake.notify_all();
        if let Some(worker) = self.worker.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = worker.join();
        }
    }
}

impl Drop for Service {
    fn drop(&mut self) {
        self.shutdown();
    }
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, Shared> {
        self.shared.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn control(&self) -> Arc<Control> {
        self.control
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// The manifest and profile to install or use: the active set's, else the newest
    /// known manifest's choice for this computer.
    fn target(&self) -> Result<(Manifest, String), Issue> {
        if let Some((installed, manifest)) = self.store.active() {
            return Ok((manifest, installed.profile));
        }
        let choice = hardware::choose(&self.options.manifest, &self.options.machine)?;
        Ok((self.options.manifest.clone(), choice.profile))
    }

    /// Whether the profile Koma would use lists the model `work` names.
    fn offers(&self, work: Work) -> Result<(), Issue> {
        let (manifest, profile) = self.target()?;
        let profile = manifest.profile(&profile).ok_or(Fault::NoProfile)?;
        let missing = match work {
            Work::Detect { model } => {
                (!profile.detect.iter().any(|d| d.id == model.id())).then(|| model.id())
            }
            Work::Deblur { model } => {
                (!profile.deblur.iter().any(|d| d.id == model.id())).then(|| model.id())
            }
            Work::Decensor { .. } | Work::DiffusionCream { .. } | Work::Upscale { .. } => None,
        };
        missing.map_or(Ok(()), |id| {
            Err(Issue::new(Fault::NoProfile, format!("no {id} here")))
        })
    }

    fn refresh_usage(&self) {
        let usage = self.store.usage();
        self.lock().status.usage = usage;
    }

    fn refresh_blocker(&self) {
        let blocker = match (self.target(), self.lock().status.device.clone()) {
            (Ok((manifest, profile)), device) => match manifest.profile(&profile) {
                None => Some(Fault::NoProfile),
                Some(profile) if profile.decensor.is_none() => Some(Fault::ProcessorOnly),
                Some(profile) => device.and_then(|d| hardware::decensor_blocker(&d, profile)),
            },
            (Err(issue), _) => Some(issue.fault),
        };
        self.lock().status.decensor_blocker = blocker;
    }

    fn set_setup(&self, setup: Setup) {
        self.lock().status.setup = setup;
    }

    /// Installs `features` (adding to what is installed). Returns the active set.
    fn install(&self, features: &[Feature], mode: Install) -> Result<Installed, Issue> {
        let _installing = self.installing.lock().unwrap_or_else(|e| e.into_inner());
        let (manifest, profile_id) = self.target()?;
        let profile = manifest
            .profile(&profile_id)
            .ok_or(Fault::NoProfile)?
            .clone();
        let mut wanted: Vec<Feature> = self
            .store
            .active()
            .map(|(installed, _)| installed.features)
            .unwrap_or_default();
        for feature in features {
            if !wanted.contains(feature) {
                wanted.push(*feature);
            }
        }
        wanted.sort();
        if let Some((installed, _)) = self.store.active()
            && mode == Install::Missing
            && wanted.iter().all(|f| installed.features.contains(f))
        {
            return Ok(installed);
        }
        let control = {
            let mut slot = self.control.lock().unwrap_or_else(|e| e.into_inner());
            if slot.is_cancelled() {
                *slot = Control::new();
            }
            slot.clone()
        };
        let report = |phase: Phase| {
            let paused = control.is_paused();
            self.set_setup(if paused {
                Setup::Paused(phase)
            } else {
                Setup::Working(phase)
            });
        };
        let address = self.options.address.clone();
        let address = move |artifact: &Artifact| address(artifact);
        let request = provision::Request {
            store: &self.store,
            manifest: &manifest,
            profile: &profile,
            features: &wanted,
            control: &control,
            agent: &self.agent,
            address: &address,
            report: &report,
            smoke: self.options.smoke,
            rebuild: mode == Install::Rebuild,
            ready_within: self.options.ready_within,
        };
        let outcome = provision::provision(&request);
        self.refresh_usage();
        match outcome {
            Ok((installed, device)) => {
                if let Some(device) = device {
                    let _ = store::write_atomic(
                        &self.store.root().join(DEVICE_FILE),
                        serde_json::to_vec(&device).unwrap_or_default().as_slice(),
                    );
                    self.lock().status.device = Some(device);
                }
                let mut shared = self.lock();
                shared.status.installed = Some(installed.clone());
                shared.status.setup = Setup::Ready;
                drop(shared);
                self.refresh_blocker();
                Ok(installed)
            }
            Err(Problem::Halted(Halt::Paused)) => {
                let phase = match &self.lock().status.setup {
                    Setup::Working(phase) | Setup::Paused(phase) => phase.clone(),
                    _ => Phase::Checking,
                };
                self.set_setup(Setup::Paused(phase));
                Err(Issue::new(Fault::Stopped, "paused"))
            }
            Err(Problem::Halted(Halt::Cancelled)) => {
                let installed = self.store.active().map(|(i, _)| i);
                self.set_setup(if installed.is_some() {
                    Setup::Ready
                } else {
                    Setup::NotInstalled
                });
                Err(Fault::Stopped.into())
            }
            Err(problem) => {
                let issue = problem.issue();
                self.set_setup(Setup::Failed(issue.clone()));
                Err(issue)
            }
        }
    }

    /// Finds damaged models and runtime files of the active set and replaces them.
    fn repair(&self) -> Result<Repair, Issue> {
        let (installed, manifest) = self.store.active().ok_or(Fault::NotInstalled)?;
        let profile = manifest
            .profile(&installed.profile)
            .ok_or(Fault::NoProfile)?
            .clone();
        let set = self.store.set_dir(&installed.id);
        let shipped = provision::damaged_embedded(&set, &profile);
        if !shipped.is_empty() {
            provision::write_embedded(&set, &profile).map_err(disk)?;
        }
        let files = self.store.damaged_files(&installed.id).map_err(disk)?;
        let models = self
            .store
            .damaged_models(&installed.id, &profile, &installed.features);
        if files.is_empty() && models.is_empty() {
            return Ok(if shipped.is_empty() {
                Repair::Intact
            } else {
                Repair::Repaired {
                    models: Vec::new(),
                    files: shipped.len(),
                }
            });
        }
        for name in &models {
            self.store
                .discard_model(&installed.id, &profile, name)
                .map_err(disk)?;
        }
        let mode = if files.is_empty() {
            Install::Refresh
        } else {
            Install::Rebuild
        };
        self.install(&installed.features, mode)?;
        Ok(Repair::Repaired {
            models,
            files: files.len() + shipped.len(),
        })
    }

    fn update(&self) -> Result<Option<Installed>, Issue> {
        let Some(url) = self.options.remote.clone() else {
            return Ok(None);
        };
        let Some((installed, _)) = self.store.active() else {
            return Ok(None);
        };
        // `None` when nothing is published there.
        let fetch_text = |url: &str| -> Result<Option<Vec<u8>>, Issue> {
            let offline = |e: ureq::Error| Issue::new(Fault::Offline, e.to_string());
            let response = self.agent.get(url).call().map_err(offline)?;
            match response.status().as_u16() {
                200 => {}
                404 | 410 => return Ok(None),
                code => {
                    return Err(Issue::new(
                        Fault::Offline,
                        format!("HTTP {code} from {url}"),
                    ));
                }
            }
            response
                .into_body()
                .with_config()
                .limit(4 << 20)
                .read_to_vec()
                .map(Some)
                .map_err(offline)
        };
        let (Some(bytes), Some(signature)) =
            (fetch_text(&url)?, fetch_text(&format!("{url}.sig"))?)
        else {
            return Ok(None);
        };
        let manifest = match manifest::accept(
            &bytes,
            &String::from_utf8_lossy(&signature),
            &self.options.public_key,
            Some(installed.serial),
            env!("CARGO_PKG_VERSION"),
        ) {
            Ok(manifest) => manifest,
            Err(manifest::Refusal::NotNewer { .. }) => return Ok(None),
            Err(manifest::Refusal::NeedsApp(version)) => {
                return Err(Fault::NeedsApp { version }.into());
            }
            Err(refusal) => return Err(Issue::new(Fault::UpdateRefused, refusal.to_string())),
        };
        let profile = manifest
            .profile(&installed.profile)
            .ok_or(Fault::NoProfile)?
            .clone();
        // A set that failed Koma's test isn't fetched again.
        if self
            .store
            .state()
            .refused
            .contains(&provision::set_id(&manifest, &profile))
        {
            let id = provision::set_id(&manifest, &profile);
            return Err(Issue::new(
                Fault::SmokeFailed,
                format!("{id} was refused before"),
            ));
        }
        let _installing = self.installing.lock().unwrap_or_else(|e| e.into_inner());
        let control = Control::new();
        let address = self.options.address.clone();
        let address = move |artifact: &Artifact| address(artifact);
        let report = |_phase: Phase| {};
        let request = provision::Request {
            store: &self.store,
            manifest: &manifest,
            profile: &profile,
            features: &installed.features,
            control: &control,
            agent: &self.agent,
            address: &address,
            report: &report,
            smoke: self.options.smoke,
            rebuild: false,
            ready_within: self.options.ready_within,
        };
        let outcome = provision::provision(&request).map_err(|p| p.issue());
        self.refresh_usage();
        let (installed, device) = outcome?;
        if let Some(device) = device {
            self.lock().status.device = Some(device);
        }
        self.lock().status.installed = Some(installed.clone());
        Ok(Some(installed))
    }
}

/// The worker thread: owns the runtime process and runs jobs one at a time.
struct Worker {
    inner: Arc<Inner>,
    runtime: Option<(String, Runtime)>,
    failures: Vec<Instant>,
    last_work: Instant,
    unloaded: bool,
    rolled_back: bool,
    /// Sets that started at least once since Koma opened.
    proven: Vec<String>,
}

impl Worker {
    fn new(inner: Arc<Inner>) -> Self {
        Self {
            inner,
            runtime: None,
            failures: Vec::new(),
            last_work: Instant::now(),
            unloaded: true,
            rolled_back: false,
            proven: Vec::new(),
        }
    }

    fn run(mut self) {
        loop {
            let mut shared = self.inner.lock();
            if shared.shutdown {
                break;
            }
            if shared.status.installed.is_none() && self.runtime.is_some() {
                drop(shared);
                self.stop_runtime();
                continue;
            }
            if shared.rollback {
                shared.rollback = false;
                drop(shared);
                self.rollback();
                continue;
            }
            if shared.repair {
                shared.repair = false;
                drop(shared);
                self.stop_runtime();
                let outcome = self.inner.repair().unwrap_or_else(Repair::Failed);
                self.inner.lock().status.repair = Some(outcome);
                continue;
            }
            if shared.unload {
                shared.unload = false;
                drop(shared);
                self.unload();
                continue;
            }
            if let Some(wanted) = shared.wanted.clone() {
                let paused = matches!(shared.status.setup, Setup::Paused(_));
                if !(paused && self.inner.control().is_paused()) {
                    drop(shared);
                    self.provision(wanted);
                    continue;
                }
            }
            if let Some(id) = Self::next_job(&shared) {
                drop(shared);
                self.work(id);
                continue;
            }
            let idle = self.last_work.elapsed();
            let tick = Duration::from_millis(500);
            let shared = self
                .inner
                .wake
                .wait_timeout(shared, tick)
                .map(|r| r.0)
                .unwrap_or_else(|e| e.into_inner().0);
            drop(shared);
            self.idle(idle);
        }
        self.stop_runtime();
    }

    fn next_job(shared: &Shared) -> Option<JobId> {
        shared
            .jobs
            .iter()
            .filter(|(_, e)| matches!(e.state, JobState::Queued | JobState::Preparing) && !e.cancel)
            .max_by_key(|(id, e)| (e.job.priority, std::cmp::Reverse(**id)))
            .map(|(id, _)| *id)
    }

    fn set_engine(&self, engine: Engine) {
        self.inner.lock().status.engine = engine;
    }

    fn set_job(&self, id: JobId, state: JobState) {
        if let Some(entry) = self.inner.lock().jobs.get_mut(&id) {
            if entry.state == JobState::Cancelled {
                return;
            }
            entry.state = state;
        }
    }

    fn cancelled(&self, id: JobId) -> bool {
        self.inner.lock().jobs.get(&id).is_none_or(|e| e.cancel)
    }

    fn provision(&mut self, wanted: Vec<Feature>) {
        // Base runtime, upscaling and detection first: the device test decides whether
        // the large reconstruction models are worth downloading.
        let mut light = vec![Feature::Upscale];
        light.extend(wanted.iter().copied().filter(|f| {
            !matches!(
                f,
                Feature::Decensor | Feature::DiffusionCream | Feature::Upscale
            )
        }));
        let mut result = self.inner.install(&light, Install::Missing);
        if result.is_ok()
            && wanted
                .iter()
                .any(|f| matches!(f, Feature::Decensor | Feature::DiffusionCream))
        {
            if wanted.contains(&Feature::DiffusionCream)
                && result
                    .as_ref()
                    .is_ok_and(|i| !i.features.contains(&Feature::DiffusionCream))
            {
                self.stop_runtime(); // Load the extra model paths on the next start.
            }
            self.inner.refresh_blocker();
            let blocker = self.inner.lock().status.decensor_blocker.clone();
            result = match blocker {
                Some(fault) => Err(fault.into()),
                None => self.inner.install(&wanted, Install::Missing),
            };
        }
        let mut shared = self.inner.lock();
        match result {
            Ok(_) => shared.wanted = None,
            Err(_) if matches!(shared.status.setup, Setup::Paused(_)) => {}
            Err(_) => shared.wanted = None,
        }
    }

    fn ensure_installed(&mut self, feature: Feature) -> Result<(), Issue> {
        let installed = self.inner.lock().status.installed.clone();
        if installed
            .as_ref()
            .is_some_and(|i| i.features.contains(&feature))
        {
            if matches!(feature, Feature::Decensor | Feature::DiffusionCream) {
                self.inner.refresh_blocker();
                if let Some(fault) = self.inner.lock().status.decensor_blocker.clone() {
                    return Err(fault.into());
                }
            }
            return Ok(());
        }
        loop {
            let mut wanted = installed
                .as_ref()
                .map(|i| i.features.clone())
                .unwrap_or_default();
            if !wanted.contains(&feature) {
                wanted.push(feature);
            }
            self.provision(wanted);
            let shared = self.inner.lock();
            if shared
                .status
                .installed
                .as_ref()
                .is_some_and(|i| i.features.contains(&feature))
            {
                return Ok(());
            }
            match &shared.status.setup {
                Setup::Paused(_) if !shared.shutdown => {
                    // Wait for resume, cancel or shutdown.
                    let _unused = self
                        .inner
                        .wake
                        .wait_timeout(shared, Duration::from_millis(500))
                        .map(|r| r.0);
                    continue;
                }
                Setup::Failed(issue) => return Err(issue.clone()),
                _ => {}
            }
            if let Some(fault) = shared.status.decensor_blocker.clone()
                && matches!(feature, Feature::Decensor | Feature::DiffusionCream)
            {
                return Err(fault.into());
            }
            return Err(Fault::Stopped.into());
        }
    }

    fn active_set(&self) -> Option<(Installed, Manifest)> {
        self.inner.store.active()
    }

    /// The running runtime for the active set, started or restarted as needed.
    fn runtime(&mut self) -> Result<&mut Runtime, Issue> {
        let (installed, manifest) = self.active_set().ok_or(Fault::NotInstalled)?;
        if let Some((id, runtime)) = &mut self.runtime
            && (*id != installed.id || !runtime.running())
        {
            self.runtime = None;
        }
        if self.runtime.is_none() {
            self.failures.retain(|t| t.elapsed() < RESTART_WINDOW);
            if self.failures.len() >= RESTARTS {
                let issue = Issue::new(
                    Fault::WorkerStopped,
                    format!("{RESTARTS} failed starts within {RESTART_WINDOW:?}"),
                );
                self.set_engine(Engine::Failed(issue.clone()));
                return Err(issue);
            }
            let profile = manifest
                .profile(&installed.profile)
                .ok_or(Fault::NoProfile)?;
            let set = self.inner.store.set_dir(&installed.id);
            let launch = provision::launch(
                &self.inner.store,
                &set,
                profile.accel,
                self.inner.options.ready_within,
            );
            self.set_engine(Engine::Starting);
            match Runtime::start(&launch) {
                Ok(runtime) => {
                    self.set_engine(Engine::Ready);
                    self.unloaded = true;
                    if !self.proven.contains(&installed.id) {
                        self.proven.push(installed.id.clone());
                    }
                    self.runtime = Some((installed.id.clone(), runtime));
                }
                Err(failure) => {
                    self.failures.push(Instant::now());
                    let issue = Issue::new(Fault::StartFailed, failure.to_string());
                    // An updated set that never started goes back to the one before,
                    // which is then started in its place. Once per session.
                    if !self.proven.contains(&installed.id)
                        && self.inner.store.state().previous.is_some()
                        && !self.rolled_back
                    {
                        self.rolled_back = true;
                        self.rollback();
                        return self.runtime();
                    }
                    self.set_engine(Engine::Failed(issue.clone()));
                    return Err(issue);
                }
            }
        }
        Ok(&mut self.runtime.as_mut().expect("started above").1)
    }

    fn stop_runtime(&mut self) {
        if let Some((_, mut runtime)) = self.runtime.take() {
            runtime.stop();
        }
        self.set_engine(Engine::Stopped);
    }

    fn rollback(&mut self) {
        self.stop_runtime();
        if let Ok(Some(previous)) = self.inner.store.rollback() {
            self.failures.clear();
            let mut shared = self.inner.lock();
            shared.status.installed = Some(previous);
            shared.status.update = Some(Update::RolledBack);
        }
    }

    fn unload(&mut self) {
        if let Some((_, runtime)) = &self.runtime {
            let _ = runtime.free();
        }
        self.unloaded = true;
    }

    fn idle(&mut self, idle: Duration) {
        if self.runtime.is_none() {
            return;
        }
        if !self.unloaded && idle >= self.inner.options.idle_unload {
            self.unload();
        }
        if idle >= self.inner.options.idle_stop {
            self.stop_runtime();
        }
    }

    fn work(&mut self, id: JobId) {
        let Some(job) = self.inner.lock().jobs.get(&id).map(|e| e.job.clone()) else {
            return;
        };
        self.set_job(id, JobState::Preparing);
        // A model the profile doesn't list fails here, before anything is downloaded.
        if let Err(why) = self.inner.offers(job.work) {
            self.set_job(id, JobState::Failed(why));
            return;
        }
        if let Err(why) = self.ensure_installed(job.work.feature()) {
            if self.cancelled(id) {
                self.set_job(id, JobState::Cancelled);
            } else {
                self.set_job(id, JobState::Failed(why));
            }
            return;
        }
        let started = Instant::now();
        let outcome = self.execute(id, &job);
        self.last_work = Instant::now();
        self.unloaded = false;
        let state = match outcome {
            Ok((width, height)) => JobState::Done {
                width,
                height,
                seconds: started.elapsed().as_secs(),
            },
            Err(_) if self.cancelled(id) => JobState::Cancelled,
            Err(why) => JobState::Failed(why),
        };
        self.set_job(id, state);
        if self.runtime.is_some() {
            self.set_engine(Engine::Ready);
        }
    }

    fn execute(&mut self, id: JobId, job: &Job) -> Result<(u32, u32), Issue> {
        let head = install::read_head(&job.input, 8).ok_or(Fault::UnreadableInput)?;
        if head != b"\x89PNG\r\n\x1a\n" {
            return Err(Fault::NotPng.into());
        }
        let (installed, manifest) = self.active_set().ok_or(Fault::NotInstalled)?;
        let profile = manifest
            .profile(&installed.profile)
            .ok_or(Fault::NoProfile)?
            .clone();
        let work = self.inner.store.work();
        let stem = format!("koma-{}-{id}", std::process::id());
        let name = format!("{stem}.png");
        let input = work.join("input").join(&name);
        fs::create_dir_all(work.join("input")).map_err(disk)?;
        fs::create_dir_all(work.join("output")).map_err(disk)?;
        fs::copy(&job.input, &input).map_err(disk)?;
        if let Work::Detect { model } = job.work {
            let result = self.detect(id, job, &profile, model, &input, &stem);
            let _ = fs::remove_file(&input);
            return result;
        }
        let produced = work.join("output").join(&name);
        let result = self.execute_graph(id, job, &profile, &name, &produced);
        let _ = fs::remove_file(&input);
        let outcome = result.and_then(|()| {
            let size = provision::png_size(&produced).ok_or(Fault::NoOutput)?;
            if let Some(folder) = job.output.parent() {
                fs::create_dir_all(folder).map_err(disk)?;
            }
            store::publish(&produced, &job.output).map_err(disk)?;
            Ok(size)
        });
        let _ = fs::remove_file(&produced);
        outcome
    }

    fn detect(
        &mut self,
        id: JobId,
        job: &Job,
        profile: &manifest::Profile,
        model: DetectModel,
        input: &Path,
        stem: &str,
    ) -> Result<(u32, u32), Issue> {
        let detector = profile
            .detect
            .iter()
            .find(|d| d.id == model.id())
            .ok_or_else(|| Issue::new(Fault::NoProfile, format!("no {} here", model.id())))?
            .clone();
        let page = provision::png_size(input).ok_or(Fault::UnreadableInput)?;
        let output_dir = self.inner.store.work().join("output");
        let produced = output_dir.join(format!("{stem}.json"));
        let clear = || {
            if let Ok(entries) = fs::read_dir(&output_dir) {
                for entry in entries.flatten() {
                    if entry.file_name().to_string_lossy().starts_with(stem) {
                        let _ = fs::remove_file(entry.path());
                    }
                }
            }
        };
        clear();
        let name = format!("{stem}.png");
        let result = self
            .execute_graph(id, job, profile, &name, &produced)
            .and_then(|()| {
                detect::publish_detection(
                    &produced,
                    &job.output,
                    page,
                    &detector.id,
                    &detector.sha256,
                )
                .map_err(|e| match e.kind() {
                    std::io::ErrorKind::InvalidData | std::io::ErrorKind::NotFound => {
                        Issue::new(Fault::NoOutput, e.to_string())
                    }
                    _ => disk(e),
                })
            });
        clear();
        result.map(|_| page)
    }

    fn execute_graph(
        &mut self,
        id: JobId,
        job: &Job,
        profile: &manifest::Profile,
        name: &str,
        produced: &Path,
    ) -> Result<(), Issue> {
        let mut tile = profile.upscale.tile;
        let mut crashes = 0;
        let mut freed = false;
        loop {
            let graph = match job.work {
                Work::Decensor { seed } => {
                    let settings = profile.decensor.as_ref().ok_or(Fault::ProcessorOnly)?;
                    graph::decensor(settings, name, name, seed)
                }
                Work::DiffusionCream { seed, kind } => {
                    graph::diffusion_cream(kind, name, name, seed)
                }
                Work::Upscale { scale } => {
                    graph::upscale(&profile.upscale, scale, name, name, tile)
                }
                Work::Detect { model } => {
                    let detector = profile
                        .detect
                        .iter()
                        .find(|d| d.id == model.id())
                        .ok_or(Fault::NoProfile)?;
                    let output = produced.file_name().unwrap_or_default().to_string_lossy();
                    graph::detect(detector, name, &output, detect::FLOOR)
                }
                Work::Deblur { model } => {
                    let deblurrer = profile
                        .deblur
                        .iter()
                        .find(|d| d.id == model.id())
                        .ok_or_else(|| {
                            Issue::new(Fault::NoProfile, format!("no {} here", model.id()))
                        })?;
                    graph::deblur(deblurrer, model, name, name)
                }
            }
            .map_err(|e| Issue::new(Fault::Runtime, e.to_string()))?;
            let _ = fs::remove_file(produced);
            self.runtime().map(|_| ())?;
            self.set_engine(Engine::Busy);
            let inner = self.inner.clone();
            let runtime = &mut self.runtime.as_mut().expect("started").1;
            let outcome = run_prompt(
                runtime,
                &graph,
                || self_cancelled(&inner, id),
                |value, max| {
                    if let Some(entry) = inner.lock().jobs.get_mut(&id)
                        && !entry.cancel
                    {
                        entry.state = JobState::Running { value, max };
                    }
                },
            );
            match outcome {
                Ok(()) => return Ok(()),
                Err(Ran::Cancelled) => return Err(Fault::Stopped.into()),
                Err(Ran::Crashed) => {
                    crashes += 1;
                    self.runtime = None;
                    self.failures.push(Instant::now());
                    if crashes >= 2 {
                        return Err(Issue::new(
                            Fault::WorkerStopped,
                            format!("crashed twice in job {id}"),
                        ));
                    }
                }
                Err(Ran::Failed(message)) if out_of_memory(&message) => {
                    let _ = self.runtime.as_ref().map(|(_, r)| r.free());
                    if matches!(job.work, Work::Upscale { .. }) && tile > 128 {
                        tile /= 2;
                        continue;
                    }
                    if freed {
                        return Err(Issue::new(Fault::OutOfMemory, message));
                    }
                    freed = true;
                }
                Err(Ran::Failed(message)) => return Err(Issue::new(Fault::Runtime, message)),
            }
        }
    }
}

fn disk(error: std::io::Error) -> Issue {
    Issue::new(Fault::Disk, error.to_string())
}

fn self_cancelled(inner: &Inner, id: JobId) -> bool {
    inner.lock().jobs.get(&id).is_none_or(|e| e.cancel) || inner.lock().shutdown
}

enum Ran {
    Cancelled,
    Crashed,
    Failed(String),
}

fn run_prompt(
    runtime: &mut Runtime,
    graph: &serde_json::Value,
    cancelled: impl Fn() -> bool,
    progress: impl Fn(u64, u64),
) -> Result<(), Ran> {
    let prompt_id = match runtime.queue(graph) {
        Ok(id) => id,
        // Refused by a live runtime: the job itself is at fault.
        Err(Failure::Request(why)) if runtime.running() => return Err(Ran::Failed(why)),
        // No answer: the runtime died or hangs, and is restarted either way.
        Err(_) => return Err(Ran::Crashed),
    };
    loop {
        if cancelled() {
            runtime.cancel(&prompt_id);
            return Err(Ran::Cancelled);
        }
        if !runtime.running() {
            return Err(Ran::Crashed);
        }
        match runtime.history(&prompt_id) {
            Ok(Some(entry)) => {
                if let Some(error) = execution_error(&entry) {
                    return Err(Ran::Failed(error));
                }
                return Ok(());
            }
            Ok(None) => {}
            Err(_) if !runtime.running() => return Err(Ran::Crashed),
            Err(_) => {}
        }
        if let Some((value, max)) = runtime.progress(&prompt_id) {
            progress(value, max);
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}
