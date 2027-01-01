//! Installing one runtime set: download, unpack, smoke-test, activate.

use super::fault::{Fault, Issue};
use super::{
    fetch::{self, Control, Halt},
    hardware::{self, Device},
    install::{self, below},
    manifest::{Accel, Artifact, Deblurrer, Detector, Feature, Manifest, Profile},
    runtime::{Failure, Launch, Runtime, execution_error},
    store::{Installed, Store, remove_tree, write_atomic},
};
use sha2::{Digest, Sha256};
use std::{
    ffi::OsString,
    fs, io,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::Ordering,
    time::{Duration, Instant},
};

pub const NODES_INIT: &str = include_str!("../../assets/restore/koma_nodes/__init__.py");
pub const NODES_FORMAT: &str = include_str!("../../assets/restore/koma_nodes/conditioning_file.py");
pub const NODES_MRCNN: &str = include_str!("../../assets/restore/koma_nodes/mrcnn.py");
pub const NODES_YOLO: &str = include_str!("../../assets/restore/koma_nodes/yolo.py");
pub const NODES_DEBLUR: &str = include_str!("../../assets/restore/koma_nodes/deblur_arch.py");
pub const POSITIVE: &[u8] =
    include_bytes!("../../assets/restore/conditioning/decensor_positive.safetensors");
pub const NEGATIVE: &[u8] =
    include_bytes!("../../assets/restore/conditioning/decensor_negative.safetensors");
/// Real-CUGAN weights converted from the official files by scripts/restore/convert_cugan.py.
pub const UP2X: &[u8] =
    include_bytes!("../../assets/restore/upscale/up2x-latest-conservative.safetensors");
pub const UP4X: &[u8] =
    include_bytes!("../../assets/restore/upscale/up4x-latest-conservative.safetensors");

/// Files Koma ships for `profile`, as (folder below `models`, name, SHA-256, bytes).
fn embedded(profile: &Profile) -> Vec<(&'static str, &str, &str, &'static [u8])> {
    let upscale = &profile.upscale;
    let mut files = vec![
        (
            "upscale_models",
            upscale.x2.as_str(),
            upscale.x2_sha256.as_str(),
            UP2X,
        ),
        (
            "upscale_models",
            upscale.x4.as_str(),
            upscale.x4_sha256.as_str(),
            UP4X,
        ),
    ];
    if let Some(decensor) = &profile.decensor {
        files.push((
            "koma_conditioning",
            decensor.positive.as_str(),
            decensor.positive_sha256.as_str(),
            POSITIVE,
        ));
        files.push((
            "koma_conditioning",
            decensor.negative.as_str(),
            decensor.negative_sha256.as_str(),
            NEGATIVE,
        ));
    }
    files
}

/// Writes the files Koma ships into `set`, refusing any whose bytes don't match the
/// manifest's SHA-256.
pub fn write_embedded(set: &Path, profile: &Profile) -> io::Result<()> {
    for (folder, name, sum, bytes) in embedded(profile) {
        if fetch::hex(&Sha256::digest(bytes)) != sum {
            return Err(io::Error::other(format!(
                "{name} in this Koma doesn't match the runtime list"
            )));
        }
        let folder = set.join("models").join(folder);
        fs::create_dir_all(&folder)?;
        let path = below(&folder, name)?;
        write_atomic(&path, bytes)?;
    }
    Ok(())
}

/// Shipped files of `set` that are missing or changed.
pub fn damaged_embedded(set: &Path, profile: &Profile) -> Vec<String> {
    embedded(profile)
        .into_iter()
        .filter(|(folder, name, sum, _)| {
            let path = set.join("models").join(folder).join(name);
            fetch::sha256_file(&path).map_or(true, |found| found != *sum)
        })
        .map(|(_, name, _, _)| name.to_owned())
        .collect()
}

/// Folders ComfyUI reads models from, relative to `extra_model_paths.yaml` in the set.
const MODEL_PATHS: &str = "koma:\n  base_path: models\n  loras: loras\n  moss_image: moss_image\n  diffusion_models: diffusion_models\n  vae: vae\n  upscale_models: upscale_models\n  koma_conditioning: koma_conditioning\n  koma_detect: koma_detect\n  koma_deblur: koma_deblur\n";

/// The folder ComfyUI is unpacked to inside a set.
pub const COMFY: &str = "comfy";

#[derive(Debug, Clone, PartialEq)]
pub enum Phase {
    Checking,
    Downloading { done: u64, total: u64, item: String },
    Installing { step: String },
    Testing,
    Activating,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Problem {
    Halted(Halt),
    NoRoom {
        needed: u64,
        free: u64,
    },
    /// A download never matched its checksum; the artifact's name.
    Damaged(String),
    Install(String),
    Smoke(String),
}

impl Problem {
    pub fn issue(&self) -> Issue {
        match self {
            Self::Halted(Halt::Paused | Halt::Cancelled) => Fault::Stopped.into(),
            Self::Halted(Halt::Network(why)) => Issue::new(Fault::Offline, why.clone()),
            Self::Halted(Halt::Mismatch) => Fault::Damaged {
                component: String::new(),
            }
            .into(),
            Self::Halted(Halt::Disk(why)) => Issue::new(Fault::Disk, why.clone()),
            Self::NoRoom { needed, free } => Fault::NoRoom {
                needed: *needed,
                free: *free,
            }
            .into(),
            Self::Damaged(name) => Fault::Damaged {
                component: name.clone(),
            }
            .into(),
            Self::Install(why) => Issue::new(Fault::Install, why.clone()),
            Self::Smoke(why) => Issue::new(Fault::SmokeFailed, why.clone()),
        }
    }
}

impl std::fmt::Display for Problem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Halted(halt) => halt.fmt(f),
            Self::NoRoom { needed, free } => {
                write!(f, "no room: needs {needed} bytes, {free} free")
            }
            Self::Damaged(name) => write!(f, "checksum mismatch: {name}"),
            Self::Install(why) => write!(f, "install: {why}"),
            Self::Smoke(why) => write!(f, "smoke test: {why}"),
        }
    }
}

impl From<Halt> for Problem {
    fn from(halt: Halt) -> Self {
        Self::Halted(halt)
    }
}

fn io(error: impl std::fmt::Display) -> Problem {
    Problem::Install(error.to_string())
}

/// What a provisioning run will download and occupy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub set_id: String,
    pub profile: String,
    pub features: Vec<Feature>,
    /// Bytes still to download, after what is already on disk.
    pub download: u64,
    /// Bytes the finished install occupies, including models.
    pub disk: u64,
    /// Whether the active set is reused and only models are added.
    pub reuse: bool,
}

pub fn set_id(manifest: &Manifest, profile: &Profile) -> String {
    format!("{}-{}", manifest.set, profile.id)
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '-'
            }
        })
        .collect()
}

fn present(store: &Store, artifact: &Artifact, model: bool) -> u64 {
    let done = if model {
        store.blob(artifact)
    } else {
        store.download(artifact)
    };
    if fs::metadata(&done).is_ok_and(|m| m.len() == artifact.size) {
        return artifact.size;
    }
    fs::metadata(store.part(artifact))
        .map(|m| m.len().min(artifact.size))
        .unwrap_or(0)
}

pub fn plan(store: &Store, manifest: &Manifest, profile: &Profile, features: &[Feature]) -> Plan {
    let id = set_id(manifest, profile);
    let reuse = store.active().is_some_and(|(active, _)| {
        active.id == id && store.set_dir(&id).join("set.json").is_file()
    });
    let mut download = 0;
    let mut disk = 0;
    if !reuse {
        for artifact in profile.base() {
            download += artifact.size - present(store, artifact, false);
            // Unpacked wheels and archives take about three times their download.
            disk += artifact.size * 3;
        }
    }
    for model in profile.models_for(features) {
        download += model.artifact.size - present(store, &model.artifact, true);
        disk += model.artifact.size;
    }
    Plan {
        set_id: id,
        profile: profile.id.clone(),
        features: features.to_vec(),
        download,
        disk,
        reuse,
    }
}

/// Address overrides for tests and mirrors: `(artifact name, url)`.
pub type Addresses<'a> = &'a dyn Fn(&Artifact) -> String;

pub struct Request<'a> {
    pub store: &'a Store,
    pub manifest: &'a Manifest,
    pub profile: &'a Profile,
    pub features: &'a [Feature],
    pub control: &'a Control,
    pub agent: &'a ureq::Agent,
    pub address: Addresses<'a>,
    pub report: &'a (dyn Fn(Phase) + Sync),
    /// Whether to start the staged runtime and test it before activation.
    pub smoke: bool,
    /// Installs the set again even when it is the active one (repair).
    pub rebuild: bool,
    pub ready_within: Duration,
}

/// Brings the profile's set and the features' models onto disk and activates the set.
pub fn provision(request: &Request) -> Result<(Installed, Option<Device>), Problem> {
    let Request {
        store,
        manifest,
        profile,
        features,
        control,
        agent,
        address,
        report,
        ..
    } = request;
    report(Phase::Checking);
    let mut plan = plan(store, manifest, profile, features);
    plan.reuse &= !request.rebuild;
    let free = hardware::free_space(store.root()).unwrap_or(u64::MAX);
    let needed = plan.download + if plan.reuse { 0 } else { plan.disk };
    let margin = 1 << 30;
    if free < needed.saturating_add(margin) {
        return Err(Problem::NoRoom {
            needed: needed + margin,
            free,
        });
    }

    let mut wanted: Vec<(&Artifact, PathBuf)> = Vec::new();
    if !plan.reuse {
        wanted.extend(profile.base().map(|a| (a, store.download(a))));
    }
    wanted.extend(
        profile
            .models_for(features)
            .map(|m| (&m.artifact, store.blob(&m.artifact))),
    );
    let total: u64 = wanted.iter().map(|(a, _)| a.size).sum();
    control.done.store(0, Ordering::SeqCst);
    for (artifact, target) in &wanted {
        report(Phase::Downloading {
            done: control.done.load(Ordering::SeqCst),
            total,
            item: artifact.name.clone(),
        });
        let url = address(artifact);
        let finished = std::sync::atomic::AtomicBool::new(false);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                while !finished.load(Ordering::SeqCst) {
                    report(Phase::Downloading {
                        done: control.done.load(Ordering::SeqCst),
                        total,
                        item: artifact.name.clone(),
                    });
                    std::thread::sleep(Duration::from_millis(250));
                }
            });
            let result = fetch::fetch(
                agent,
                artifact,
                &url,
                &store.part(artifact),
                target,
                control,
            );
            finished.store(true, Ordering::SeqCst);
            result
        })
        .map_err(|halt| match halt {
            Halt::Mismatch => Problem::Damaged(artifact.name.clone()),
            other => Problem::Halted(other),
        })?;
    }
    report(Phase::Downloading {
        done: total,
        total,
        item: String::new(),
    });

    if plan.reuse {
        let (mut active, _) = store.active().ok_or_else(|| {
            io(format!(
                "active set missing from {}",
                store.root().display()
            ))
        })?;
        store
            .link_models(&store.set_dir(&active.id), profile, features)
            .map_err(io)?;
        for feature in features.iter() {
            if !active.features.contains(feature) {
                active.features.push(*feature);
            }
        }
        active.features.sort();
        store.activate(active.clone()).map_err(io)?;
        return Ok((active, None));
    }

    let staged = store.staging().join(&plan.set_id);
    remove_tree(&staged).map_err(io)?;
    fs::create_dir_all(&staged).map_err(io)?;
    let outcome = stage(store, profile, features, &staged, report).and_then(|()| {
        if !request.smoke {
            return Ok(None);
        }
        report(Phase::Testing);
        smoke(store, profile, features, &staged, request.ready_within).map(Some)
    });
    let device = match outcome {
        Ok(device) => device,
        Err(problem) if request.rebuild => {
            // The set in use stays as it is; only the attempt goes.
            let _ = remove_tree(&staged);
            return Err(problem);
        }
        Err(problem) => {
            let _ = store.refuse(&plan.set_id);
            return Err(problem);
        }
    };
    report(Phase::Activating);
    store.commit_staged(&plan.set_id, manifest).map_err(io)?;
    let mut installed_features = features.to_vec();
    installed_features.sort();
    let installed = Installed {
        id: plan.set_id.clone(),
        set: manifest.set.clone(),
        profile: profile.id.clone(),
        serial: manifest.serial,
        features: installed_features,
    };
    store.activate(installed.clone()).map_err(io)?;
    store.clear_downloads(true).map_err(io)?;
    Ok((installed, device))
}

pub fn python(set: &Path) -> PathBuf {
    if cfg!(windows) {
        set.join("python").join("python.exe")
    } else {
        set.join("python").join("bin").join("python3")
    }
}

fn site_packages(set: &Path) -> Result<PathBuf, Problem> {
    // `Lib` on Windows, whose file names ignore case.
    let windows = set.join("python").join("lib").join("site-packages");
    if windows.is_dir() {
        return Ok(windows);
    }
    let lib = set.join("python").join("lib");
    fs::read_dir(&lib)
        .map_err(io)?
        .flatten()
        .map(|e| e.path().join("site-packages"))
        .find(|p| p.is_dir())
        .ok_or_else(|| io("the interpreter has no site-packages folder"))
}

fn stage(
    store: &Store,
    profile: &Profile,
    features: &[Feature],
    staged: &Path,
    report: &(dyn Fn(Phase) + Sync),
) -> Result<(), Problem> {
    report(Phase::Installing {
        step: profile.python.name.clone(),
    });
    // python-build-standalone archives hold one top folder, `python`.
    install::untar_gz(&store.download(&profile.python), staged, "").map_err(io)?;
    let site = site_packages(staged)?;
    let prefix = staged.join("python");
    for wheel in &profile.wheels {
        report(Phase::Installing {
            step: wheel.name.clone(),
        });
        install::wheel(&store.download(wheel), &site, &prefix).map_err(io)?;
    }
    for source in &profile.sources {
        report(Phase::Installing {
            step: source.artifact.name.clone(),
        });
        let dest = below(staged, &source.dest).map_err(io)?;
        install::unzip(&store.download(&source.artifact), &dest, &source.strip).map_err(io)?;
    }
    report(Phase::Installing {
        step: "koma_nodes".into(),
    });
    let nodes = staged.join(COMFY).join("custom_nodes").join("koma_nodes");
    fs::create_dir_all(&nodes).map_err(io)?;
    fs::write(nodes.join("__init__.py"), NODES_INIT).map_err(io)?;
    fs::write(nodes.join("conditioning_file.py"), NODES_FORMAT).map_err(io)?;
    fs::write(nodes.join("mrcnn.py"), NODES_MRCNN).map_err(io)?;
    fs::write(nodes.join("yolo.py"), NODES_YOLO).map_err(io)?;
    fs::write(nodes.join("deblur_arch.py"), NODES_DEBLUR).map_err(io)?;
    write_embedded(staged, profile).map_err(io)?;
    fs::create_dir_all(staged.join("web")).map_err(io)?;
    write_atomic(
        &staged.join("extra_model_paths.yaml"),
        MODEL_PATHS.as_bytes(),
    )
    .map_err(io)?;
    store.link_models(staged, profile, features).map_err(io)?;
    Ok(())
}

/// The launch description for a set: Koma's interpreter running ComfyUI's `main.py`
/// headless on loopback with its own folders and a minimal environment.
pub fn launch(store: &Store, set: &Path, accel: Accel, ready_within: Duration) -> Launch {
    let work = store.work();
    let dirs = ["input", "output", "temp", "user", "home", "cache", "logs"];
    for dir in dirs {
        let _ = fs::create_dir_all(work.join(dir));
    }
    let os = |p: PathBuf| p.into_os_string();
    let mut args: Vec<OsString> = vec![
        "-s".into(),
        "-E".into(),
        "main.py".into(),
        "--listen".into(),
        "127.0.0.1".into(),
        "--front-end-root".into(),
        os(set.join("web")),
        "--input-directory".into(),
        os(work.join("input")),
        "--output-directory".into(),
        os(work.join("output")),
        "--temp-directory".into(),
        os(work.join("temp")),
        "--user-directory".into(),
        os(work.join("user")),
        "--extra-model-paths-config".into(),
        os(set.join("extra_model_paths.yaml")),
        "--disable-auto-launch".into(),
        "--offline".into(),
        "--dont-print-server".into(),
    ];
    let cream_paths = set.join("models/cream.yaml");
    if cream_paths.is_file() {
        args.extend(["--extra-model-paths-config".into(), os(cream_paths)]);
    }
    match accel {
        Accel::Cpu => args.push("--cpu".into()),
        // Leave room for the desktop, the browser and games on the same card.
        Accel::Cuda => args.extend(["--reserve-vram".into(), "1.0".into()]),
        Accel::Mps => {}
    }
    let mut env: Vec<(OsString, OsString)> = vec![
        ("PYTHONNOUSERSITE".into(), "1".into()),
        ("PYTHONUTF8".into(), "1".into()),
        ("PYTHONIOENCODING".into(), "utf-8".into()),
        ("HF_HUB_OFFLINE".into(), "1".into()),
        ("TRANSFORMERS_OFFLINE".into(), "1".into()),
        ("DO_NOT_TRACK".into(), "1".into()),
        ("HF_HOME".into(), os(work.join("cache").join("huggingface"))),
        ("TORCH_HOME".into(), os(work.join("cache").join("torch"))),
        ("XDG_CACHE_HOME".into(), os(work.join("cache"))),
    ];
    if cfg!(windows) {
        let root = std::env::var_os("SystemRoot").unwrap_or_default();
        let system = PathBuf::from(&root).join("System32");
        let mut path = OsString::from(system.as_os_str());
        path.push(";");
        path.push(&root);
        for name in [
            "NUMBER_OF_PROCESSORS",
            "PROCESSOR_ARCHITECTURE",
            "PROCESSOR_IDENTIFIER",
            "OS",
        ] {
            if let Some(value) = std::env::var_os(name) {
                env.push((name.into(), value));
            }
        }
        env.extend([
            ("SystemRoot".into(), root.clone()),
            ("windir".into(), root),
            ("PATH".into(), path),
            ("TEMP".into(), os(work.join("temp"))),
            ("TMP".into(), os(work.join("temp"))),
            ("USERPROFILE".into(), os(work.join("home"))),
            ("LOCALAPPDATA".into(), os(work.join("home"))),
            ("APPDATA".into(), os(work.join("home"))),
        ]);
    } else {
        env.extend([
            ("PATH".into(), "/usr/bin:/bin:/usr/sbin:/sbin".into()),
            ("HOME".into(), os(work.join("home"))),
            ("TMPDIR".into(), os(work.join("temp"))),
            ("PYTORCH_ENABLE_MPS_FALLBACK".into(), "1".into()),
        ]);
    }
    Launch {
        program: python(set),
        args,
        env,
        cwd: set.join(COMFY),
        log: work.join("logs").join("runtime.log"),
        record: store.runtime_record(),
        ready_within,
    }
}

/// Runs the device test with the set's interpreter.
pub fn probe(set: &Path, env: &[(OsString, OsString)]) -> Option<Device> {
    let mut command = Command::new(python(set));
    command
        .args(["-s", "-E", "-c", hardware::PROBE])
        .env_clear()
        .envs(env.iter().map(|(k, v)| (k, v)))
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let output = command.output().ok()?;
    hardware::parse_probe(&String::from_utf8_lossy(&output.stdout))
}

/// Starts the staged runtime, checks its nodes and device, and upscales a small test
/// page when the upscale models are present. Stops the runtime afterwards.
pub fn smoke(
    store: &Store,
    profile: &Profile,
    features: &[Feature],
    staged: &Path,
    ready_within: Duration,
) -> Result<Device, Problem> {
    let launch = launch(store, staged, profile.accel, ready_within);
    let device = probe(staged, &launch.env)
        .ok_or_else(|| Problem::Smoke("the device test didn't answer".into()))?;
    if let Some(error) = &device.error {
        return Err(Problem::Smoke(error.clone()));
    }
    if profile.accel != Accel::Cpu && !device.accelerated() {
        return Err(Problem::Smoke(format!(
            "the {} device didn't compute correctly",
            device.backend
        )));
    }
    let mut runtime =
        Runtime::start(&launch).map_err(|e: Failure| Problem::Smoke(e.to_string()))?;
    let info = runtime
        .get("/object_info")
        .map_err(|e| Problem::Smoke(e.to_string()))?;
    let missing: Vec<String> = super::graph::required_nodes()
        .into_iter()
        .filter(|n| info.get(n).is_none())
        .collect();
    if !missing.is_empty() {
        runtime.stop();
        return Err(Problem::Smoke(format!("missing nodes {missing:?}")));
    }
    if features.contains(&Feature::Upscale) {
        let outcome = smoke_upscale(store, profile, &runtime);
        if let Err(problem) = outcome {
            runtime.stop();
            return Err(problem);
        }
    }
    if features.contains(&Feature::Detect) {
        for detector in &profile.detect {
            if let Err(problem) = smoke_detect(store, detector, &runtime) {
                runtime.stop();
                return Err(problem);
            }
        }
    }
    if features.contains(&Feature::Deblur) {
        for deblurrer in &profile.deblur {
            if let Err(problem) = smoke_deblur(store, deblurrer, &runtime) {
                runtime.stop();
                return Err(problem);
            }
        }
    }
    runtime.stop();
    Ok(device)
}

fn smoke_upscale(store: &Store, profile: &Profile, runtime: &Runtime) -> Result<(), Problem> {
    let name = format!("koma-smoke-{}.png", std::process::id());
    let input = store.work().join("input").join(&name);
    let output = store.work().join("output").join(&name);
    fs::write(&input, image_bytes(32, 32)).map_err(io)?;
    let graph = super::graph::upscale(&profile.upscale, 2, &name, &name, 128)
        .map_err(|e| Problem::Smoke(e.to_string()))?;
    let result = (|| {
        let id = runtime
            .queue(&graph)
            .map_err(|e| Problem::Smoke(e.to_string()))?;
        let deadline = Instant::now() + Duration::from_secs(300);
        loop {
            if let Some(entry) = runtime
                .history(&id)
                .map_err(|e| Problem::Smoke(e.to_string()))?
            {
                if let Some(error) = execution_error(&entry) {
                    return Err(Problem::Smoke(error));
                }
                break;
            }
            if Instant::now() > deadline {
                return Err(Problem::Smoke(format!(
                    "no result for {id} before the deadline"
                )));
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        let (width, height) = png_size(&output)
            .ok_or_else(|| Problem::Smoke(format!("no image at {}", output.display())))?;
        if (width, height) != (64, 64) {
            return Err(Problem::Smoke(format!(
                "the test output is {width}×{height}, not 64×64"
            )));
        }
        Ok(())
    })();
    let _ = fs::remove_file(&input);
    let _ = fs::remove_file(&output);
    result
}

/// Runs a detector on a small blank page: its session starts on the device and its
/// result is well formed.
fn smoke_detect(store: &Store, detector: &Detector, runtime: &Runtime) -> Result<(), Problem> {
    let stem = format!("koma-smoke-{}-{}", std::process::id(), detector.id);
    let input = store.work().join("input").join(format!("{stem}.png"));
    let output = store.work().join("output").join(format!("{stem}.json"));
    fs::write(&input, image_bytes(64, 64)).map_err(io)?;
    let graph = super::graph::detect(
        detector,
        &format!("{stem}.png"),
        &format!("{stem}.json"),
        super::detect::FLOOR,
    )
    .map_err(|e| Problem::Smoke(e.to_string()))?;
    let result = wait_for(runtime, &graph).and_then(|()| {
        let text = fs::read_to_string(&output)
            .map_err(|e| Problem::Smoke(format!("no detection result: {e}")))?;
        let detection: super::Detection =
            serde_json::from_str(&text).map_err(|e| Problem::Smoke(e.to_string()))?;
        if (detection.width, detection.height) != (64, 64) || detection.revision != detector.sha256
        {
            return Err(Problem::Smoke(format!(
                "the test detection is wrong: {text}"
            )));
        }
        Ok(())
    });
    let _ = fs::remove_file(&input);
    if let Ok(entries) = fs::read_dir(store.work().join("output")) {
        for entry in entries.flatten() {
            if entry.file_name().to_string_lossy().starts_with(&stem) {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
    result
}

/// Runs a deblur model on a small blank page: its weights load into the network and
/// the result has the page's size.
fn smoke_deblur(store: &Store, deblurrer: &Deblurrer, runtime: &Runtime) -> Result<(), Problem> {
    let model = super::DeblurModel::from_id(&deblurrer.id)
        .ok_or_else(|| Problem::Smoke(format!("unknown deblur model {}", deblurrer.id)))?;
    let name = format!("koma-smoke-{}-{}.png", std::process::id(), deblurrer.id);
    let input = store.work().join("input").join(&name);
    let output = store.work().join("output").join(&name);
    fs::write(&input, image_bytes(64, 64)).map_err(io)?;
    let graph = super::graph::deblur(deblurrer, model, &name, &name)
        .map_err(|e| Problem::Smoke(e.to_string()))?;
    let result = wait_for(runtime, &graph).and_then(|()| match png_size(&output) {
        Some((64, 64)) => Ok(()),
        Some((width, height)) => Err(Problem::Smoke(format!(
            "the test deblur is {width}×{height}, not 64×64"
        ))),
        None => Err(Problem::Smoke(format!("no image at {}", output.display()))),
    });
    let _ = fs::remove_file(&input);
    let _ = fs::remove_file(&output);
    result
}

fn wait_for(runtime: &Runtime, graph: &serde_json::Value) -> Result<(), Problem> {
    let id = runtime
        .queue(graph)
        .map_err(|e| Problem::Smoke(e.to_string()))?;
    let deadline = Instant::now() + Duration::from_secs(300);
    loop {
        if let Some(entry) = runtime
            .history(&id)
            .map_err(|e| Problem::Smoke(e.to_string()))?
        {
            if let Some(error) = execution_error(&entry) {
                return Err(Problem::Smoke(error));
            }
            return Ok(());
        }
        if Instant::now() > deadline {
            return Err(Problem::Smoke(format!(
                "no result for {id} before the deadline"
            )));
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// A small gray test page with a diagonal line, as PNG bytes.
pub fn image_bytes(width: u32, height: u32) -> Vec<u8> {
    let mut raw = Vec::with_capacity(((width + 1) * height) as usize);
    for y in 0..height {
        raw.push(0u8);
        for x in 0..width {
            raw.push(if x == y { 20 } else { 200 });
        }
    }
    png_gray(width, height, &raw)
}

fn png_gray(width: u32, height: u32, filtered: &[u8]) -> Vec<u8> {
    use flate2::{Compression, write::ZlibEncoder};
    use std::io::Write;
    fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
        out.extend((data.len() as u32).to_be_bytes());
        let start = out.len();
        out.extend(kind);
        out.extend(data);
        let crc = crc32(&out[start..]);
        out.extend(crc.to_be_bytes());
    }
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut header = Vec::new();
    header.extend(width.to_be_bytes());
    header.extend(height.to_be_bytes());
    header.extend([8, 0, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &header);
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(filtered).expect("in memory");
    chunk(&mut out, b"IDAT", &encoder.finish().expect("in memory"));
    chunk(&mut out, b"IEND", &[]);
    out
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xedb8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

/// Width and height from a PNG header.
pub fn png_size(path: &Path) -> Option<(u32, u32)> {
    let bytes = install::read_head(path, 24)?;
    if bytes.len() < 24 || &bytes[..8] != b"\x89PNG\r\n\x1a\n" {
        return None;
    }
    Some((
        u32::from_be_bytes(bytes[16..20].try_into().ok()?),
        u32::from_be_bytes(bytes[20..24].try_into().ok()?),
    ))
}
