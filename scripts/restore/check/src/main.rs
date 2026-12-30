//! Drives `koma_desktop::restore::Service` the way Koma does, for checks on a real
//! computer. Every line it prints starts with a word and is meant for a log.
//!
//! ```text
//! restore-check <root> plan [upscale|decensor|detect|deblur]...
//! restore-check <root> provision [upscale|decensor|detect|deblur]...
//! restore-check <root> run <decensor|x2|x4|detect:<model>|deblur:<model>> <input.png> <output> [seed] [times] [idle-seconds]
//! restore-check <root> jobs --work <detect:<model>|deblur:<model>|x2|x4> --in <folder of PNG> --out <folder>
//! restore-check <root> repair | rollback | update | status | remove
//! ```
//!
//! `jobs` queues every PNG in `--in` at once and writes one result per page with the
//! same stem in `--out` (`.json` and masks for detect, `.png` otherwise). It exits 0 only
//! when every page finished and prints one `page` line per page and a `summary`.
//!
//! `<root>` is the runtime folder (what Koma keeps below its data folder). Flags before
//! it, for checks only:
//!
//! * `--cpu` hides the GPU, as on a computer without one;
//! * `--offline` sends every download and update check to an unreachable address;
//! * `--remote <http://127.0.0.1:port/manifest.json>` checks for updates at a local
//!   server, still requiring the release signature;
//! * `--evaluate-detect <folder>` adds every `<model id>.onnx` in the folder to this
//!   run's manifest and imports it by its SHA-256, so core's evaluation runs detectors
//!   the signed manifest doesn't ship yet. Nothing is downloaded for them and the signed
//!   manifest is unchanged; the node still checks each file's hash. Use a separate
//!   `<root>` for evaluation: the set it installs remembers these models.
//! * `--evaluate-deblur <folder>` adds every `<model id>.safetensors` in the folder (made
//!   by `scripts/restore/convert_deblur.py`) to this run's manifest and imports it by its
//!   SHA-256, so core's evaluation runs deblur models Koma doesn't ship. Nothing is
//!   downloaded for them and the signed manifest is unchanged; the node still checks
//!   each file's hash and header. Use a separate `<root>` for evaluation: the set it
//!   installs remembers these models.

use koma_desktop::restore::{
    DeblurModel, DetectModel, Feature, Job, JobState, Options, Repair, Service, Setup, Work, fetch,
    manifest::{Artifact, DEBLUR_FOLDER, DETECT_FOLDER, Deblurrer, Detector, ModelFile},
};
use std::{
    path::{Path, PathBuf},
    process::ExitCode,
    thread,
    time::{Duration, Instant},
};

fn main() -> ExitCode {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let mut flags = Flags::default();
    while let Some(flag) = args.first().filter(|a| a.starts_with("--")).cloned() {
        args.remove(0);
        match flag.as_str() {
            "--cpu" => flags.cpu = true,
            "--offline" => flags.offline = true,
            "--remote" if !args.is_empty() => {
                let url = args.remove(0);
                if !url.starts_with("http://127.0.0.1:") {
                    eprintln!("--remote takes only a loopback http address");
                    return ExitCode::from(2);
                }
                flags.remote = Some(url);
            }
            "--evaluate-detect" if !args.is_empty() => {
                flags.evaluate_detect = Some(PathBuf::from(args.remove(0)));
            }
            "--evaluate-deblur" if !args.is_empty() => {
                flags.evaluate_deblur = Some(PathBuf::from(args.remove(0)));
            }
            other => {
                eprintln!("unknown flag {other}");
                return ExitCode::from(2);
            }
        }
    }
    let (Some(root), Some(command)) = (args.first(), args.get(1)) else {
        eprintln!("usage: restore-check <root> <command> [arguments]");
        return ExitCode::from(2);
    };
    let rest = &args[2..];
    let root = PathBuf::from(root);
    let idle = rest
        .get(5)
        .and_then(|s| s.parse::<u64>().ok())
        .map(Duration::from_secs);
    let mut options = options(&root, idle, &flags);
    let evaluated_detect = match flags.evaluate_detect.as_deref().map(evaluation_detectors) {
        None => Vec::new(),
        Some(Ok(models)) => models,
        Some(Err(why)) => {
            eprintln!("--evaluate-detect: {why}");
            return ExitCode::from(2);
        }
    };
    for (_, model, artifact) in &evaluated_detect {
        add_detector(&mut options, *model, artifact);
    }
    let evaluated = match flags.evaluate_deblur.as_deref().map(evaluation_models) {
        None => Vec::new(),
        Some(Ok(models)) => models,
        Some(Err(why)) => {
            eprintln!("--evaluate-deblur: {why}");
            return ExitCode::from(2);
        }
    };
    for (_, model, artifact) in &evaluated {
        add_deblurrer(&mut options, *model, artifact);
    }
    let service = Service::open(options);
    for (path, model, _) in &evaluated_detect {
        let imported = service.import(path);
        println!("evaluate_import {} {imported:?}", model.id());
        if !matches!(imported, Ok(Some(_))) {
            service.shutdown();
            return ExitCode::FAILURE;
        }
    }
    for (path, model, _) in &evaluated {
        let imported = service.import(path);
        println!("evaluate_import {} {imported:?}", model.id());
        if !matches!(imported, Ok(Some(_))) {
            service.shutdown();
            return ExitCode::FAILURE;
        }
    }
    let ok = match command.as_str() {
        "plan" => plan(&service, rest),
        "provision" => provision(&service, rest),
        "run" => run(&service, rest, idle),
        "jobs" => jobs(&service, rest),
        "repair" => repair(&service),
        "rollback" => {
            service.rollback();
            thread::sleep(Duration::from_secs(1));
            true
        }
        "update" => {
            let outcome = service.check_update();
            println!("update {outcome:?}");
            outcome.is_ok()
        }
        "remove" => {
            let outcome = service.remove();
            println!("remove {outcome:?}");
            outcome.is_ok()
        }
        "status" => true,
        other => {
            eprintln!("unknown command {other}");
            false
        }
    };
    print_status(&service);
    let started = Instant::now();
    service.shutdown();
    println!("shutdown_ms {}", started.elapsed().as_millis());
    if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

#[derive(Default)]
struct Flags {
    cpu: bool,
    offline: bool,
    remote: Option<String>,
    evaluate_detect: Option<PathBuf>,
    evaluate_deblur: Option<PathBuf>,
}

/// Every detector ONNX model in `folder`: its path, model and artifact.
fn evaluation_detectors(folder: &Path) -> Result<Vec<(PathBuf, DetectModel, Artifact)>, String> {
    let mut models = Vec::new();
    let entries = std::fs::read_dir(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    for entry in entries {
        let path = entry.map_err(|e| e.to_string())?.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()).map(str::to_owned) else {
            continue;
        };
        let Some(id) = name.strip_suffix(".onnx") else {
            continue;
        };
        let model = DetectModel::from_id(id)
            .ok_or_else(|| format!("{name} is no detect model Koma knows"))?;
        let size = std::fs::metadata(&path).map_err(|e| e.to_string())?.len();
        let sha256 = fetch::sha256_file(&path).map_err(|e| e.to_string())?;
        let artifact = Artifact {
            url: format!("https://127.0.0.1:9/evaluation-only/{name}"),
            name,
            sha256,
            size,
        };
        models.push((path, model, artifact));
    }
    models.sort_by_key(|(_, model, _)| model.id());
    if models.is_empty() {
        return Err(format!("no <model id>.onnx in {}", folder.display()));
    }
    Ok(models)
}

/// Lists `model` in every profile that doesn't ship it.
fn add_detector(options: &mut Options, model: DetectModel, artifact: &Artifact) {
    for profile in &mut options.manifest.profiles {
        if profile.detect.iter().any(|d| d.id == model.id()) {
            continue;
        }
        profile.models.push(ModelFile {
            feature: Feature::Detect,
            artifact: artifact.clone(),
            dest: format!("{DETECT_FOLDER}/{}", artifact.name),
        });
        profile.detect.push(Detector {
            id: model.id().to_owned(),
            file: artifact.name.clone(),
            sha256: artifact.sha256.clone(),
        });
    }
}

/// Every converted deblur model in `folder`: its path, model and artifact.
fn evaluation_models(folder: &Path) -> Result<Vec<(PathBuf, DeblurModel, Artifact)>, String> {
    let mut models = Vec::new();
    let entries = std::fs::read_dir(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    for entry in entries {
        let path = entry.map_err(|e| e.to_string())?.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()).map(str::to_owned) else {
            continue;
        };
        let Some(id) = name.strip_suffix(".safetensors") else {
            continue;
        };
        let model = DeblurModel::from_id(id)
            .ok_or_else(|| format!("{name} is no deblur model Koma knows"))?;
        let size = std::fs::metadata(&path).map_err(|e| e.to_string())?.len();
        let sha256 = fetch::sha256_file(&path).map_err(|e| e.to_string())?;
        let artifact = Artifact {
            url: format!("https://127.0.0.1:9/evaluation-only/{name}"),
            name,
            sha256,
            size,
        };
        models.push((path, model, artifact));
    }
    models.sort_by_key(|(_, model, _)| model.id());
    if models.is_empty() {
        return Err(format!("no <model id>.safetensors in {}", folder.display()));
    }
    Ok(models)
}

/// Lists `model` in every profile that doesn't ship it.
fn add_deblurrer(options: &mut Options, model: DeblurModel, artifact: &Artifact) {
    for profile in &mut options.manifest.profiles {
        if profile.deblur.iter().any(|d| d.id == model.id()) {
            continue;
        }
        profile.models.push(ModelFile {
            feature: Feature::Deblur,
            artifact: artifact.clone(),
            dest: format!("{DEBLUR_FOLDER}/{}", artifact.name),
        });
        profile.deblur.push(Deblurrer {
            id: model.id().to_owned(),
            file: artifact.name.clone(),
            sha256: artifact.sha256.clone(),
        });
    }
}

fn options(root: &Path, idle: Option<Duration>, flags: &Flags) -> Options {
    let mut options = Options::for_user(root);
    options.root = root.to_path_buf();
    if flags.cpu {
        options.machine.gpu = None;
    }
    if flags.offline {
        options.address = std::sync::Arc::new(|_| "https://127.0.0.1:9/offline".to_owned());
        options.remote = Some("https://127.0.0.1:9/manifest.json".to_owned());
    }
    if let Some(remote) = &flags.remote {
        options.remote = Some(remote.clone());
        options.https_only = false;
    }
    if let Some(idle) = idle {
        options.idle_unload = idle;
        options.idle_stop = idle * 3;
    }
    options
}

fn features(names: &[String]) -> Vec<Feature> {
    let mut features: Vec<Feature> = names
        .iter()
        .filter_map(|name| match name.as_str() {
            "upscale" => Some(Feature::Upscale),
            "decensor" => Some(Feature::Decensor),
            "detect" => Some(Feature::Detect),
            "deblur" => Some(Feature::Deblur),
            _ => None,
        })
        .collect();
    if features.is_empty() {
        features.push(Feature::Upscale);
    }
    features
}

fn print_status(service: &Service) {
    let status = service.status();
    println!("choice {:?}", status.choice);
    println!("installed {:?}", status.installed);
    println!("setup {:?}", status.setup);
    println!("engine {:?}", status.engine);
    println!(
        "device {}",
        serde_json::to_string(&status.device).unwrap_or_default()
    );
    println!("decensor_blocker {:?}", status.decensor_blocker);
    println!("usage_bytes {}", status.usage);
    println!("update {:?}", status.update);
    println!("repair {:?}", status.repair);
}

fn plan(service: &Service, names: &[String]) -> bool {
    let plan = service.plan(&features(names));
    println!("plan {plan:?}");
    plan.is_ok()
}

fn provision(service: &Service, names: &[String]) -> bool {
    let features = features(names);
    if let Ok(plan) = service.plan(&features) {
        println!("plan {plan:?}");
    }
    let started = Instant::now();
    service.provision(&features);
    let mut last = String::new();
    let mut printed = Instant::now() - Duration::from_secs(60);
    loop {
        let status = service.status();
        let line = format!("{:?}", status.setup);
        if line != last && printed.elapsed() >= Duration::from_secs(5)
            || status.setup == Setup::Ready
        {
            println!("progress {:.1}s {line}", started.elapsed().as_secs_f64());
            last = line;
            printed = Instant::now();
        }
        let installed = status
            .installed
            .as_ref()
            .is_some_and(|i| features.iter().all(|f| i.features.contains(f)));
        match status.setup {
            Setup::Ready if installed => {
                println!("provisioned_s {:.1}", started.elapsed().as_secs_f64());
                return true;
            }
            Setup::Failed(issue) => {
                println!("provision_failed {issue}");
                return false;
            }
            Setup::Ready | Setup::NotInstalled
                if started.elapsed() > Duration::from_secs(30) && !installed =>
            {
                println!("provision_stopped {:?}", status.decensor_blocker);
                return false;
            }
            _ => {}
        }
        thread::sleep(Duration::from_millis(500));
    }
}

fn parse_work(name: &str, seed: u64) -> Option<Work> {
    match name {
        "decensor" => Some(Work::Decensor { seed }),
        "x2" => Some(Work::Upscale { scale: 2 }),
        "x4" => Some(Work::Upscale { scale: 4 }),
        other => other
            .strip_prefix("detect:")
            .and_then(DetectModel::from_id)
            .map(|model| Work::Detect { model })
            .or_else(|| {
                other
                    .strip_prefix("deblur:")
                    .and_then(DeblurModel::from_id)
                    .map(|model| Work::Deblur { model })
            }),
    }
}

fn jobs(service: &Service, rest: &[String]) -> bool {
    let value = |flag: &str| {
        rest.iter()
            .position(|a| a == flag)
            .and_then(|i| rest.get(i + 1))
            .cloned()
    };
    let (Some(work), Some(input), Some(output)) = (value("--work"), value("--in"), value("--out"))
    else {
        eprintln!("jobs --work <detect:<model>|deblur:<model>|x2|x4> --in <folder> --out <folder>");
        return false;
    };
    let Some(work) = parse_work(&work, 20) else {
        eprintln!("unknown work {work}");
        return false;
    };
    let extension = if matches!(work, Work::Detect { .. }) {
        "json"
    } else {
        "png"
    };
    let mut pages: Vec<PathBuf> = match std::fs::read_dir(&input) {
        Ok(entries) => entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("png")))
            .collect(),
        Err(e) => {
            eprintln!("can't read {input}: {e}");
            return false;
        }
    };
    pages.sort();
    if let Err(e) = std::fs::create_dir_all(&output) {
        eprintln!("can't create {output}: {e}");
        return false;
    }
    let started = Instant::now();
    let ids: Vec<(PathBuf, u64)> = pages
        .iter()
        .map(|page| {
            let stem = page.file_stem().unwrap_or_default().to_string_lossy();
            let id = service.run(Job {
                input: page.clone(),
                output: Path::new(&output).join(format!("{stem}.{extension}")),
                work,
                priority: 0,
            });
            (page.clone(), id)
        })
        .collect();
    let mut finished: Vec<Option<(JobState, Duration)>> = vec![None; ids.len()];
    let mut last = Duration::ZERO;
    while finished.iter().any(Option::is_none) {
        for (k, (_, id)) in ids.iter().enumerate() {
            if finished[k].is_none()
                && let Some(state) = service.job(*id).filter(JobState::finished)
            {
                let now = started.elapsed();
                finished[k] = Some((state, now - last));
                last = now;
            }
        }
        thread::sleep(Duration::from_millis(20));
    }
    let mut failed = Vec::new();
    for ((page, _), result) in ids.iter().zip(&finished) {
        let (state, took) = result.as_ref().expect("every job finished");
        let name = page.file_name().unwrap_or_default().to_string_lossy();
        println!("page {name} ms={} state={state:?}", took.as_millis());
        if !matches!(state, JobState::Done { .. }) {
            failed.push(name.into_owned());
        }
    }
    println!(
        "summary pages={} done={} failed={} seconds={:.2} failures={failed:?}",
        ids.len(),
        ids.len() - failed.len(),
        failed.len(),
        started.elapsed().as_secs_f64()
    );
    failed.is_empty()
}

fn run(service: &Service, rest: &[String], idle: Option<Duration>) -> bool {
    let (Some(work), Some(input), Some(output)) = (rest.first(), rest.get(1), rest.get(2)) else {
        eprintln!("run <decensor|x2|x4> <input.png> <output.png> [seed] [times] [idle-seconds]");
        return false;
    };
    let seed = rest.get(3).and_then(|s| s.parse().ok()).unwrap_or(20);
    let times: u32 = rest.get(4).and_then(|s| s.parse().ok()).unwrap_or(1);
    let Some(work) = parse_work(work, seed) else {
        eprintln!("unknown work {work}");
        return false;
    };
    let mut ok = true;
    for round in 1..=times {
        let output = if times == 1 {
            PathBuf::from(output)
        } else {
            let path = Path::new(output);
            path.with_file_name(format!(
                "{}-{round}.png",
                path.file_stem().unwrap_or_default().to_string_lossy()
            ))
        };
        let started = Instant::now();
        let id = service.run(Job {
            input: input.into(),
            output: output.clone(),
            work,
            priority: 0,
        });
        let mut first_step = None;
        let state = loop {
            match service.job(id) {
                Some(JobState::Running { value, .. }) if value > 0 && first_step.is_none() => {
                    first_step = Some(started.elapsed());
                }
                Some(state) if state.finished() => break state,
                _ => {}
            }
            thread::sleep(Duration::from_millis(100));
        };
        println!(
            "job round={round} seconds={:.2} first_step_s={:.2} state={state:?} output={}",
            started.elapsed().as_secs_f64(),
            first_step.map_or(-1.0, |d| d.as_secs_f64()),
            output.display()
        );
        ok &= matches!(state, JobState::Done { .. });
    }
    if let Some(idle) = idle {
        // Idle unload, then idle stop, observed through the engine state.
        let started = Instant::now();
        let mut engine = String::new();
        while started.elapsed() < idle * 4 {
            let now = format!("{:?}", service.status().engine);
            if now != engine {
                println!("idle {:.0}s engine {now}", started.elapsed().as_secs_f64());
                engine = now;
            }
            thread::sleep(Duration::from_secs(1));
        }
        println!("idle_waited_s {}", started.elapsed().as_secs());
    }
    ok
}

fn repair(service: &Service) -> bool {
    let started = Instant::now();
    service.repair();
    loop {
        match service.status().repair {
            Some(Repair::Checking) | None => thread::sleep(Duration::from_millis(500)),
            Some(outcome) => {
                println!(
                    "repair_s {:.1} {outcome:?}",
                    started.elapsed().as_secs_f64()
                );
                return !matches!(outcome, Repair::Failed(_));
            }
        }
    }
}
