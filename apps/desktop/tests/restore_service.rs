#![cfg(target_os = "macos")]
//! The restoration service end to end with a stand-in runtime.
//!
//! The stand-in is this test binary itself: the installed "python3" is a shell script
//! that re-runs the binary with `fake_runtime` selected, and that test serves the parts
//! of ComfyUI's HTTP interface Koma uses. Downloads come from a local HTTP server. No
//! real model, interpreter or network is involved; the real runtime is checked by
//! scripts/restore/reference.py and the platform reports.

use ed25519_dalek::{Signer, SigningKey};
use koma_desktop::restore::{
    DeblurModel, DetectModel, Detection, Engine, Fault, Feature, Job, JobState, Machine, Options,
    Repair, Service, Setup, Update, Work, fetch,
    manifest::{self, Accel, Artifact, Manifest, ModelFile, Os, Profile, Source},
    process::{self, Owned, Record},
};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};
use tempfile::TempDir;

// ------------------------------------------------------------ stand-in runtime

/// A runtime left by a crashed Koma: runs only with KOMA_LEFTOVER, starts a child in
/// its process group and waits.
#[test]
fn leftover_stand_in() {
    if std::env::var_os("KOMA_LEFTOVER").is_none() {
        return;
    }
    let child = Command::new("/bin/sleep").arg("300").spawn().unwrap();
    std::mem::forget(child);
    thread::sleep(Duration::from_secs(300));
}

/// Runs only when the stand-in script starts this binary with KOMA_FAKE_ARGS.
#[test]
fn fake_runtime() {
    let Ok(args) = std::env::var("KOMA_FAKE_ARGS") else {
        return;
    };
    let mode = std::env::var("KOMA_FAKE_MODE").unwrap_or_default();
    let set = PathBuf::from(std::env::var("KOMA_FAKE_SET").unwrap());
    let args: Vec<String> = args.split('\u{1f}').map(str::to_owned).collect();
    if args.iter().any(|a| a == "-c") {
        if mode.contains("bad_probe") {
            println!(
                r#"{{"backend":"mps","ok":false,"error":"RuntimeError: fake device failure"}}"#
            );
        } else {
            println!(
                r#"{{"backend":"mps","ok":true,"bf16":true,"name":"Fake GPU","total":68719476736}}"#
            );
        }
        std::process::exit(0);
    }
    if mode.contains("no_start") {
        eprintln!("fake runtime refuses to start");
        std::process::exit(7);
    }
    let value = |flag: &str| {
        args.iter()
            .position(|a| a == flag)
            .and_then(|i| args.get(i + 1))
            .cloned()
            .unwrap()
    };
    let port: u16 = value("--port").parse().unwrap();
    let input = PathBuf::from(value("--input-directory"));
    let output = PathBuf::from(value("--output-directory"));
    let token = format!("Bearer {}", std::env::var("KOMA_RUNTIME_TOKEN").unwrap());
    let listener = TcpListener::bind(("127.0.0.1", port)).unwrap();
    fs::write(set.join("fake.pid"), std::process::id().to_string()).unwrap();
    // A child process like ComfyUI's helpers, to prove the whole tree stops.
    // It is never waited for: it dies with the stand-in's process group.
    let child = Command::new("/bin/sleep").arg("300").spawn().unwrap();
    fs::write(set.join("fake-child.pid"), child.id().to_string()).unwrap();
    std::mem::forget(child);
    // Like koma_nodes: exit when Koma is gone, even if it was killed outright.
    if let Some(parent) = std::env::var("KOMA_PARENT_PID")
        .ok()
        .and_then(|p| p.parse::<i32>().ok())
    {
        thread::spawn(move || {
            while unsafe { libc::kill(parent, 0) } == 0 {
                thread::sleep(Duration::from_millis(500));
            }
            // Its helper child goes too: the stand-in leads its own process group.
            unsafe {
                libc::signal(libc::SIGTERM, libc::SIG_IGN);
                libc::killpg(libc::getpgrp(), libc::SIGTERM);
            }
            std::process::exit(0);
        });
    }
    let state = Arc::new(Mutex::new(FakeState::default()));
    for stream in listener.incoming().flatten() {
        let state = state.clone();
        let (input, output, token, set, mode) = (
            input.clone(),
            output.clone(),
            token.clone(),
            set.clone(),
            mode.clone(),
        );
        thread::spawn(move || fake_answer(stream, &state, &input, &output, &token, &set, &mode));
    }
}

#[derive(Default)]
struct FakeState {
    next: u64,
    /// Start, delay and whether the image is written, by prompt id.
    jobs: HashMap<String, (Instant, u64, bool)>,
    interrupted: bool,
}

/// Method, path, lower-case headers and body.
type Request = (String, String, HashMap<String, String>, Vec<u8>);

fn read_request(stream: &TcpStream) -> Option<Request> {
    let mut reader = BufReader::new(stream.try_clone().ok()?);
    let mut line = String::new();
    reader.read_line(&mut line).ok()?;
    let mut parts = line.split_whitespace();
    let method = parts.next()?.to_owned();
    let path = parts.next()?.to_owned();
    let mut headers = HashMap::new();
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).ok()? == 0 || line == "\r\n" {
            break;
        }
        if let Some((k, v)) = line.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_owned());
        }
    }
    let length: usize = headers
        .get("content-length")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let mut body = vec![0; length];
    reader.read_exact(&mut body).ok()?;
    Some((method, path, headers, body))
}

fn respond(mut stream: TcpStream, status: u16, body: &str) {
    let _ = write!(
        stream,
        "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
}

fn fake_answer(
    stream: TcpStream,
    state: &Arc<Mutex<FakeState>>,
    input: &Path,
    output: &Path,
    token: &str,
    set: &Path,
    mode: &str,
) {
    let Some((method, path, headers, body)) = read_request(&stream) else {
        return;
    };
    if headers.get("authorization").map(String::as_str) != Some(token) {
        return respond(stream, 403, "{}");
    }
    let log = |line: &str| {
        let mut file = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(set.join("fake.log"))
            .unwrap();
        writeln!(file, "{line}").unwrap();
    };
    match (method.as_str(), path.as_str()) {
        ("GET", "/system_stats") => respond(
            stream,
            200,
            r#"{"system":{},"devices":[{"vram_total":68719476736,"vram_free":60000000000}]}"#,
        ),
        ("GET", "/object_info") => {
            let nodes: serde_json::Map<String, serde_json::Value> =
                koma_desktop::restore::graph::required_nodes()
                    .into_iter()
                    .map(|n| (n, serde_json::json!({})))
                    .collect();
            respond(stream, 200, &serde_json::Value::Object(nodes).to_string())
        }
        ("POST", "/prompt") => {
            let staged = set.components().any(|c| c.as_os_str() == "staging");
            if mode.contains("crash_once") && !staged && !set.join("crashed").exists() {
                fs::write(set.join("crashed"), "").unwrap();
                log("crash");
                std::process::exit(9);
            }
            let request: serde_json::Value = serde_json::from_slice(&body).unwrap();
            let graph = &request["prompt"];
            let nodes: Vec<&serde_json::Value> = graph.as_object().unwrap().values().collect();
            let find = |class: &str| {
                nodes
                    .iter()
                    .find(|n| n["class_type"] == class)
                    .map(|n| &n["inputs"])
            };
            if let Some(detect) = find("KomaDetect") {
                // Like the detector: one mosaic over the page's top-left quarter.
                let source = detect["name"].as_str().unwrap();
                let picture = image::open(input.join(source)).unwrap();
                let (w, h) = (picture.width(), picture.height());
                let target = detect["output"].as_str().unwrap().to_owned();
                let stem = target.trim_end_matches(".json").to_owned();
                log(&format!(
                    "detect model={} sha256={} floor={}",
                    detect["model"], detect["sha256"], detect["floor"]
                ));
                image::GrayImage::from_pixel((w / 2).max(1), (h / 2).max(1), image::Luma([255]))
                    .save(output.join(format!("{stem}-0.png")))
                    .unwrap();
                let result = serde_json::json!({
                    "model": detect["model_id"], "revision": detect["sha256"],
                    "width": w, "height": h,
                    "regions": [{"class": "mosaic", "score": 0.91,
                        "bounds": {"x": 0, "y": 0, "width": (w / 2).max(1), "height": (h / 2).max(1)},
                        "mask": format!("{stem}-0.png")}]
                });
                fs::write(output.join(&target), result.to_string()).unwrap();
                let id = {
                    let mut state = state.lock().unwrap();
                    state.next += 1;
                    let id = format!("p{}", state.next);
                    state.jobs.insert(id.clone(), (Instant::now(), 1, true));
                    id
                };
                return respond(stream, 200, &format!(r#"{{"prompt_id":"{id}"}}"#));
            }
            let source = find("KomaLoadImage").unwrap()["name"]
                .as_str()
                .unwrap()
                .to_owned();
            let target = find("KomaSaveImage").unwrap()["name"]
                .as_str()
                .unwrap()
                .to_owned();
            let scale = match find("UpscaleModelLoader") {
                Some(inputs) if inputs["model_name"].as_str().unwrap().contains("up4x") => 4,
                Some(_) => 2,
                None => 1,
            };
            if let Some(deblur) = find("KomaDeblur") {
                log(&format!(
                    "deblur model={} model_id={} arch={} sha256={}",
                    deblur["model"], deblur["model_id"], deblur["arch"], deblur["sha256"]
                ));
            }
            if let Some(reference) = find("KomaDecensorReference") {
                log(&format!(
                    "decensor adapter={} sha256={}",
                    reference["lora_name"], reference["sha256"]
                ));
            }
            let picture = image::open(input.join(&source)).unwrap();
            let delay = if mode.contains("slow") { 3000 } else { 200 };
            let id = {
                let mut state = state.lock().unwrap();
                state.next += 1;
                let id = format!("p{}", state.next);
                state
                    .jobs
                    .insert(id.clone(), (Instant::now(), delay, false));
                id
            };
            let out = output.join(target);
            let (w, h) = (picture.width() * scale, picture.height() * scale);
            let state = state.clone();
            let written = id.clone();
            // Like ComfyUI, a prompt succeeds only after its image is on disk.
            thread::spawn(move || {
                thread::sleep(Duration::from_millis(delay));
                image::RgbImage::new(w, h).save(&out).unwrap();
                if let Some(job) = state.lock().unwrap().jobs.get_mut(&written) {
                    job.2 = true;
                }
            });
            respond(stream, 200, &format!(r#"{{"prompt_id":"{id}"}}"#))
        }
        ("GET", p) if p.starts_with("/history/") => {
            let id = &p["/history/".len()..];
            let state = state.lock().unwrap();
            match state.jobs.get(id) {
                Some((start, delay, _)) if state.interrupted => {
                    let _ = (start, delay);
                    respond(
                        stream,
                        200,
                        &format!(
                            r#"{{"{id}":{{"status":{{"status_str":"error","messages":[["execution_interrupted",{{}}]]}}}}}}"#
                        ),
                    )
                }
                Some((_, _, true)) => respond(
                    stream,
                    200,
                    &format!(
                        r#"{{"{id}":{{"status":{{"status_str":"success"}},"outputs":{{}}}}}}"#
                    ),
                ),
                _ => respond(stream, 200, "{}"),
            }
        }
        ("GET", "/koma/progress") => {
            let state = state.lock().unwrap();
            let current = state.jobs.iter().max_by_key(|(k, _)| (*k).clone());
            match current {
                Some((id, (start, delay, _))) => {
                    let value = (start.elapsed().as_millis() as u64 * 50 / delay.max(&1)).min(50);
                    respond(
                        stream,
                        200,
                        &format!(r#"{{"prompt_id":"{id}","value":{value},"max":50}}"#),
                    )
                }
                None => respond(stream, 200, r#"{"prompt_id":null,"value":0,"max":0}"#),
            }
        }
        ("POST", "/free") => {
            log("free");
            respond(stream, 200, "{}")
        }
        ("POST", "/interrupt") => {
            log("interrupt");
            state.lock().unwrap().interrupted = true;
            respond(stream, 200, "{}")
        }
        ("POST", "/queue") => respond(stream, 200, "{}"),
        _ => respond(stream, 404, "{}"),
    }
}

fn stand_in_script(mode: &str) -> String {
    let exe = std::env::current_exe().unwrap();
    format!(
        "#!/bin/sh\nset_dir=\"$(cd \"$(dirname \"$0\")/../..\" && pwd)\"\nargs=\"\"\nfor a in \"$@\"; do args=\"$args$(printf '\\037')$a\"; done\nargs=\"${{args#?}}\"\nKOMA_FAKE_ARGS=\"$args\" KOMA_FAKE_MODE=\"{mode}\" KOMA_FAKE_SET=\"$set_dir\" exec \"{}\" --exact fake_runtime --nocapture --test-threads=1 --quiet\n",
        exe.display()
    )
}

// ------------------------------------------------------------ artifacts over HTTP

struct Files {
    port: u16,
    files: Arc<Mutex<HashMap<String, Vec<u8>>>>,
}

fn file_server() -> Files {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let files: Arc<Mutex<HashMap<String, Vec<u8>>>> = Arc::default();
    let shared = files.clone();
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let files = shared.clone();
            thread::spawn(move || {
                let Some((_, path, headers, _)) = read_request(&stream) else {
                    return;
                };
                let body = files
                    .lock()
                    .unwrap()
                    .get(path.trim_start_matches('/'))
                    .cloned();
                let mut stream = stream;
                match body {
                    None => {
                        let _ = stream.write_all(
                            b"HTTP/1.1 404 X\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                        );
                    }
                    Some(body) => {
                        let start: usize = headers
                            .get("range")
                            .and_then(|r| r.strip_prefix("bytes="))
                            .and_then(|r| r.trim_end_matches('-').parse().ok())
                            .unwrap_or(0);
                        let status = if start > 0 { "206 Partial" } else { "200 OK" };
                        let _ = write!(
                            stream,
                            "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len() - start
                        );
                        let _ = stream.write_all(&body[start..]);
                    }
                }
            });
        }
    });
    Files { port, files }
}

impl Files {
    fn add(&self, name: &str, bytes: Vec<u8>) -> Artifact {
        let artifact = Artifact {
            name: name.into(),
            url: format!("http://127.0.0.1:{}/{name}", self.port),
            sha256: fetch::hex(&Sha256::digest(&bytes)),
            size: bytes.len() as u64,
        };
        self.files.lock().unwrap().insert(name.into(), bytes);
        artifact
    }
}

fn targz(entries: &[(&str, &[u8], u32)]) -> Vec<u8> {
    let gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    let mut tar = tar::Builder::new(gz);
    for (name, data, mode) in entries {
        let mut header = tar::Header::new_gnu();
        header.set_size(data.len() as u64);
        header.set_mode(*mode);
        header.set_cksum();
        tar.append_data(&mut header, name, *data).unwrap();
    }
    tar.into_inner().unwrap().finish().unwrap()
}

fn zipped(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, data) in entries {
        writer
            .start_file(*name, zip::write::SimpleFileOptions::default())
            .unwrap();
        writer.write_all(data).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

fn test_manifest(files: &Files, serial: u64, mode: &str) -> Manifest {
    let script = stand_in_script(mode);
    let python = files.add(
        &format!("python-{serial}.tar.gz"),
        targz(&[
            ("python/bin/python3", script.as_bytes(), 0o755),
            ("python/lib/python3.12/site-packages/.keep", b"", 0o644),
        ]),
    );
    let wheel = files.add(
        &format!("demo-{serial}.0-py3-none-any.whl"),
        zipped(&[
            ("demo/__init__.py", b""),
            (
                &format!("demo-{serial}.0.dist-info/METADATA"),
                b"Name: demo\n",
            ),
        ]),
    );
    let comfy = files.add(
        &format!("ComfyUI-{serial}.zip"),
        zipped(&[("ComfyUI-x/main.py", b"# stand-in\n")]),
    );
    let x2 = files.add("up2x.pth", vec![2; 1000]);
    let x4 = files.add("up4x.pth", vec![4; 1000]);
    let adapter = files.add("moss_i2i_decensor_v2.safetensors", vec![9; 2000]);
    let detector = files.add("hentai-mrcnn-268.onnx", vec![6; 1500]);
    let deblurrer = files.add("nafnet-gopro.safetensors", vec![7; 1700]);
    let mut decensor = manifest::embedded().profiles[0].decensor.clone().unwrap();
    decensor.min_memory = 1;
    decensor.adapter_sha256 = adapter.sha256.clone();
    Manifest {
        schema: 1,
        serial,
        set: format!("test-{serial}"),
        min_app: "0.1.0".into(),
        notices: vec![],
        profiles: vec![Profile {
            id: "macos-arm64-mps".into(),
            os: Os::Macos,
            arch: "aarch64".into(),
            accel: Accel::Mps,
            min_os: Some("14.0".into()),
            min_driver: None,
            python,
            wheels: vec![wheel],
            sources: vec![Source {
                artifact: comfy,
                dest: "comfy".into(),
                strip: "ComfyUI-x".into(),
            }],
            models: vec![
                ModelFile {
                    feature: Feature::Upscale,
                    artifact: x2,
                    dest: "upscale_models/up2x.pth".into(),
                },
                ModelFile {
                    feature: Feature::Upscale,
                    artifact: x4,
                    dest: "upscale_models/up4x.pth".into(),
                },
                ModelFile {
                    feature: Feature::Decensor,
                    artifact: adapter,
                    dest: "loras/moss_i2i_decensor_v2.safetensors".into(),
                },
                ModelFile {
                    feature: Feature::Detect,
                    artifact: detector.clone(),
                    dest: "koma_detect/hentai-mrcnn-268.onnx".into(),
                },
                ModelFile {
                    feature: Feature::Deblur,
                    artifact: deblurrer.clone(),
                    dest: "koma_deblur/nafnet-gopro.safetensors".into(),
                },
            ],
            decensor: Some(decensor),
            upscale: manifest::embedded().profiles[0].upscale.clone(),
            detect: vec![manifest::Detector {
                id: "hentai-mrcnn-268".into(),
                file: "hentai-mrcnn-268.onnx".into(),
                sha256: detector.sha256.clone(),
            }],
            deblur: vec![manifest::Deblurrer {
                id: "nafnet-gopro".into(),
                file: "nafnet-gopro.safetensors".into(),
                sha256: deblurrer.sha256.clone(),
            }],
        }],
    }
}

fn options(root: &Path, manifest: Manifest) -> Options {
    let mut options = Options::for_user(root);
    options.root = root.join("Runtime");
    options.manifest = manifest;
    options.remote = None;
    options.https_only = false;
    options.machine = Machine {
        os: Some(Os::Macos),
        arch: "aarch64".into(),
        os_version: "15.0".into(),
        memory: 32 << 30,
        gpu: None,
    };
    options.idle_unload = Duration::from_secs(3600);
    options.idle_stop = Duration::from_secs(3600);
    options.ready_within = Duration::from_secs(60);
    options
}

fn wait<T>(what: &str, limit: Duration, mut check: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + limit;
    loop {
        if let Some(value) = check() {
            return value;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        thread::sleep(Duration::from_millis(50));
    }
}

fn finished(service: &Service, id: u64) -> JobState {
    wait("the job", Duration::from_secs(120), || {
        service.job(id).filter(JobState::finished)
    })
}

fn page(dir: &Path, name: &str, w: u32, h: u32) -> PathBuf {
    let path = dir.join(name);
    image::GrayImage::new(w, h).save(&path).unwrap();
    path
}

fn alive(pid: u32) -> bool {
    unsafe { libc::kill(pid as i32, 0) == 0 }
}

fn set_dir(root: &Path, service: &Service) -> PathBuf {
    root.join("Runtime/sets")
        .join(service.status().installed.unwrap().id)
}

// ------------------------------------------------------------ process tree

#[test]
fn stopping_the_runtime_stops_its_whole_process_tree() {
    let mut command = Command::new("/bin/sh");
    command.args(["-c", "/bin/sleep 300 & /bin/sleep 300 & wait"]);
    let mut owned = Owned::spawn(command).unwrap();
    let group = owned.id();
    let members = |g: u32| {
        let output = Command::new("/usr/bin/pgrep")
            .args(["-g", &g.to_string()])
            .output()
            .unwrap();
        String::from_utf8_lossy(&output.stdout).lines().count()
    };
    wait(
        "the shell and both children",
        Duration::from_secs(10),
        || (members(group) == 3).then_some(()),
    );
    owned.stop(Duration::from_secs(2));
    assert_eq!(members(group), 0);
}

#[test]
fn dropping_the_handle_also_stops_the_tree() {
    let mut command = Command::new("/bin/sh");
    command.args(["-c", "/bin/sleep 300 & wait"]);
    let owned = Owned::spawn(command).unwrap();
    let group = owned.id();
    wait("the child", Duration::from_secs(10), || {
        let output = Command::new("/usr/bin/pgrep")
            .args(["-g", &group.to_string()])
            .output()
            .unwrap();
        (String::from_utf8_lossy(&output.stdout).lines().count() == 2).then_some(())
    });
    drop(owned);
    assert!(unsafe { libc::kill(-(group as i32), 0) } != 0);
}

#[test]
fn a_leftover_runtime_is_stopped_only_if_it_runs_koma_s_own_interpreter() {
    let root = TempDir::new().unwrap();
    let ours = root.path().join("sets/a/python/bin/sleep");
    fs::create_dir_all(ours.parent().unwrap()).unwrap();
    fs::copy("/bin/sleep", &ours).unwrap();
    let mut mine = Command::new(&ours).arg("300").spawn().unwrap();
    let mut foreign = Command::new("/bin/sleep").arg("300").spawn().unwrap();
    // A record naming an outside program is ignored even if the process runs it.
    let outside = Record {
        pid: foreign.id(),
        program: "/bin/sleep".into(),
        port: 1,
    };
    assert!(!process::reconcile(&outside, root.path()));
    // A record naming our program but a process running something else is ignored.
    let mismatched = Record {
        pid: foreign.id(),
        program: ours.clone(),
        port: 1,
    };
    assert!(!process::reconcile(&mismatched, root.path()));
    assert!(alive(foreign.id()));
    let record = Record {
        pid: mine.id(),
        program: ours.clone(),
        port: 1,
    };
    assert!(process::reconcile(&record, root.path()));
    let _ = mine.wait();
    assert!(
        foreign.try_wait().unwrap().is_none(),
        "an unrelated process was stopped"
    );
    foreign.kill().unwrap();
    let _ = foreign.wait();
}

// ------------------------------------------------------------ the service

#[test]
fn first_use_installs_the_runtime_and_finishes_the_job() {
    let files = file_server();
    let manifest = test_manifest(&files, 1, "");
    let root = TempDir::new().unwrap();
    let service = Service::open(options(root.path(), manifest));
    assert_eq!(service.status().setup, Setup::NotInstalled);
    let plan = service.plan(&[Feature::Upscale]).unwrap();
    assert!(plan.download > 0 && !plan.reuse);
    let input = page(root.path(), "page.png", 40, 30);
    let output = root.path().join("out/page-2x.png");
    let id = service.run(Job {
        input: input.clone(),
        output: output.clone(),
        work: Work::Upscale { scale: 2 },
        priority: 1,
    });
    match finished(&service, id) {
        JobState::Done { width, height, .. } => assert_eq!((width, height), (80, 60)),
        other => panic!("{other:?}"),
    }
    assert_eq!(image::image_dimensions(&output).unwrap(), (80, 60));
    let status = service.status();
    assert_eq!(status.setup, Setup::Ready);
    assert_eq!(
        status.installed.as_ref().unwrap().features,
        vec![Feature::Upscale]
    );
    assert!(status.device.as_ref().unwrap().accelerated());
    let set = set_dir(root.path(), &service);
    assert!(
        set.join("comfy/custom_nodes/koma_nodes/__init__.py")
            .is_file()
    );
    assert!(set.join("models/upscale_models/up2x.pth").is_file());
    for shipped in [
        "up2x-latest-conservative.safetensors",
        "up4x-latest-conservative.safetensors",
    ] {
        assert!(set.join("models/upscale_models").join(shipped).is_file());
    }
    assert!(
        set.join("python/lib/python3.12/site-packages/demo/__init__.py")
            .is_file()
    );
    // Only Koma's folder was written, and the downloads were cleared after install.
    let runtime = root.path().join("Runtime");
    assert_eq!(
        fs::read_dir(runtime.join("downloads"))
            .map(|d| d.count())
            .unwrap_or(0),
        0
    );
    let names: Vec<_> = fs::read_dir(root.path())
        .unwrap()
        .flatten()
        .map(|e| e.file_name())
        .collect();
    assert_eq!(names.len(), 3, "{names:?}");
    // Temporary inputs and outputs are gone.
    assert_eq!(fs::read_dir(runtime.join("work/input")).unwrap().count(), 0);
    assert_eq!(
        fs::read_dir(runtime.join("work/output")).unwrap().count(),
        0
    );
    assert_eq!(fs::read(&input).unwrap(), fs::read(&input).unwrap());
}

#[test]
fn quitting_leaves_no_runtime_process_behind() {
    let files = file_server();
    let root = TempDir::new().unwrap();
    let service = Service::open(options(root.path(), test_manifest(&files, 1, "")));
    let input = page(root.path(), "p.png", 8, 8);
    let id = service.run(Job {
        input,
        output: root.path().join("o.png"),
        work: Work::Upscale { scale: 4 },
        priority: 0,
    });
    assert!(matches!(
        finished(&service, id),
        JobState::Done {
            width: 32,
            height: 32,
            ..
        }
    ));
    let set = set_dir(root.path(), &service);
    let pid: u32 = fs::read_to_string(set.join("fake.pid"))
        .unwrap()
        .parse()
        .unwrap();
    let child: u32 = fs::read_to_string(set.join("fake-child.pid"))
        .unwrap()
        .parse()
        .unwrap();
    assert!(alive(pid) && alive(child));
    assert!(root.path().join("Runtime/runtime.json").is_file());
    drop(service);
    assert!(!alive(pid), "runtime still running");
    assert!(!alive(child), "runtime child still running");
    assert!(!root.path().join("Runtime/runtime.json").exists());
}

#[test]
fn a_runtime_left_by_a_crashed_koma_is_stopped_at_the_next_start() {
    use std::os::unix::process::CommandExt;
    let files = file_server();
    let root = TempDir::new().unwrap();
    let service = Service::open(options(root.path(), test_manifest(&files, 1, "")));
    service.provision(&[Feature::Upscale]);
    wait("setup", Duration::from_secs(60), || {
        (service.status().setup == Setup::Ready).then_some(())
    });
    let set = set_dir(root.path(), &service);
    drop(service);
    // What a crashed Koma leaves: a runtime record for a process running a program from
    // Koma's folder, leading its own process group, plus a child in that group. A copy
    // of this test binary stands in: copied system programs such as /bin/sh don't run.
    let program = set.join("python/bin/leftover");
    fs::copy(std::env::current_exe().unwrap(), &program).unwrap();
    let mut command = Command::new(&program);
    command
        .args([
            "--exact",
            "leftover_stand_in",
            "--nocapture",
            "--test-threads=1",
            "--quiet",
        ])
        .env("KOMA_LEFTOVER", "1")
        .stdout(std::process::Stdio::null())
        .process_group(0);
    let mut leftover = command.spawn().unwrap();
    let mut unrelated = Command::new("/bin/sleep").arg("300").spawn().unwrap();
    let leader = leftover.id().to_string();
    wait(
        "the leftover and its child",
        Duration::from_secs(10),
        || {
            let output = Command::new("/usr/bin/pgrep")
                .args(["-g", &leader])
                .output()
                .unwrap();
            (String::from_utf8_lossy(&output.stdout).lines().count() == 2).then_some(())
        },
    );
    let record = Record {
        pid: leftover.id(),
        program: program.clone(),
        port: 1,
    };
    fs::write(
        root.path().join("Runtime/runtime.json"),
        serde_json::to_vec(&record).unwrap(),
    )
    .unwrap();
    let reopened = Service::open(options(root.path(), test_manifest(&files, 1, "")));
    wait("the leftover to stop", Duration::from_secs(10), || {
        leftover.try_wait().unwrap().map(|_| ())
    });
    let group = Command::new("/usr/bin/pgrep")
        .args(["-g", &leftover.id().to_string()])
        .output()
        .unwrap();
    assert!(group.stdout.is_empty(), "the leftover's child survived");
    assert!(
        unrelated.try_wait().unwrap().is_none(),
        "an unrelated process was stopped"
    );
    assert!(!root.path().join("Runtime/runtime.json").exists());
    assert_eq!(reopened.status().setup, Setup::Ready);
    unrelated.kill().unwrap();
    let _ = unrelated.wait();
}

#[test]
fn installed_runtime_works_offline_after_restart() {
    let files = file_server();
    let root = TempDir::new().unwrap();
    {
        let service = Service::open(options(root.path(), test_manifest(&files, 1, "")));
        service.provision(&[Feature::Upscale]);
        wait("setup", Duration::from_secs(60), || {
            (service.status().setup == Setup::Ready).then_some(())
        });
    }
    files.files.lock().unwrap().clear();
    let service = Service::open(options(root.path(), test_manifest(&files, 1, "")));
    let id = service.run(Job {
        input: page(root.path(), "p.png", 10, 10),
        output: root.path().join("o.png"),
        work: Work::Upscale { scale: 2 },
        priority: 0,
    });
    assert!(matches!(
        finished(&service, id),
        JobState::Done {
            width: 20,
            height: 20,
            ..
        }
    ));
}

#[test]
fn a_crash_during_a_job_restarts_the_runtime_and_retries_once() {
    let files = file_server();
    let root = TempDir::new().unwrap();
    let service = Service::open(options(root.path(), test_manifest(&files, 1, "crash_once")));
    let id = service.run(Job {
        input: page(root.path(), "p.png", 10, 10),
        output: root.path().join("o.png"),
        work: Work::Upscale { scale: 2 },
        priority: 0,
    });
    assert!(
        matches!(finished(&service, id), JobState::Done { .. }),
        "{:?}",
        service.job(id)
    );
    let log = fs::read_to_string(set_dir(root.path(), &service).join("fake.log")).unwrap();
    assert_eq!(log.matches("crash").count(), 1);
}

#[test]
fn an_idle_runtime_releases_device_memory_and_later_stops() {
    let files = file_server();
    let root = TempDir::new().unwrap();
    let mut options = options(root.path(), test_manifest(&files, 1, ""));
    options.idle_unload = Duration::from_millis(400);
    options.idle_stop = Duration::from_secs(3);
    let service = Service::open(options);
    let id = service.run(Job {
        input: page(root.path(), "p.png", 10, 10),
        output: root.path().join("o.png"),
        work: Work::Upscale { scale: 2 },
        priority: 0,
    });
    finished(&service, id);
    let set = set_dir(root.path(), &service);
    wait("an unload", Duration::from_secs(10), || {
        fs::read_to_string(set.join("fake.log"))
            .ok()
            .filter(|l| l.contains("free"))
            .map(|_| ())
    });
    let pid: u32 = fs::read_to_string(set.join("fake.pid"))
        .unwrap()
        .parse()
        .unwrap();
    wait("the idle stop", Duration::from_secs(15), || {
        (!alive(pid)).then_some(())
    });
    wait("the stopped engine", Duration::from_secs(5), || {
        (service.status().engine == Engine::Stopped).then_some(())
    });
}

#[test]
fn cancelling_a_running_job_interrupts_the_runtime() {
    let files = file_server();
    let root = TempDir::new().unwrap();
    let service = Service::open(options(root.path(), test_manifest(&files, 1, "slow")));
    let id = service.run(Job {
        input: page(root.path(), "p.png", 10, 10),
        output: root.path().join("o.png"),
        work: Work::Upscale { scale: 2 },
        priority: 0,
    });
    wait("progress", Duration::from_secs(60), || {
        matches!(service.job(id), Some(JobState::Running { .. })).then_some(())
    });
    service.cancel(id);
    assert_eq!(finished(&service, id), JobState::Cancelled);
    assert!(!root.path().join("o.png").exists());
    let log = fs::read_to_string(set_dir(root.path(), &service).join("fake.log")).unwrap();
    assert!(log.contains("interrupt"));
}

#[test]
fn the_visible_page_runs_first_and_identical_jobs_merge() {
    let files = file_server();
    let root = TempDir::new().unwrap();
    let service = Service::open(options(root.path(), test_manifest(&files, 1, "")));
    service.provision(&[Feature::Upscale]);
    wait("setup", Duration::from_secs(60), || {
        (service.status().setup == Setup::Ready).then_some(())
    });
    let job = |name: &str, priority| Job {
        input: page(root.path(), name, 4, 4),
        output: root.path().join(format!("out-{name}")),
        work: Work::Upscale { scale: 2 },
        priority,
    };
    let first = service.run(job("a.png", 0));
    let later = service.run(job("b.png", 0));
    let visible = service.run(job("c.png", 10));
    assert_eq!(service.run(job("b.png", 0)), later);
    for id in [first, later, visible] {
        finished(&service, id);
    }
    let modified = |n: &str| {
        fs::metadata(root.path().join(format!("out-{n}")))
            .unwrap()
            .modified()
            .unwrap()
    };
    assert!(modified("c.png") <= modified("b.png"));
}

#[test]
fn decensor_jobs_carry_the_pinned_adapter_hash_to_the_runtime() {
    let files = file_server();
    let root = TempDir::new().unwrap();
    let manifest = test_manifest(&files, 1, "");
    let expected = manifest.profiles[0]
        .decensor
        .as_ref()
        .unwrap()
        .adapter_sha256
        .clone();
    let service = Service::open(options(root.path(), manifest));
    let id = service.run(Job {
        input: page(root.path(), "crop.png", 64, 48),
        output: root.path().join("o.png"),
        work: Work::Decensor { seed: 20 },
        priority: 0,
    });
    assert!(
        matches!(
            finished(&service, id),
            JobState::Done {
                width: 64,
                height: 48,
                ..
            }
        ),
        "{:?}",
        service.job(id)
    );
    let set = set_dir(root.path(), &service);
    assert!(
        set.join("models/loras/moss_i2i_decensor_v2.safetensors")
            .is_file()
    );
    assert!(
        set.join("models/koma_conditioning/decensor_positive.safetensors")
            .is_file()
    );
    let log = fs::read_to_string(set.join("fake.log")).unwrap();
    assert!(
        log.contains(&format!(
            "adapter=\"moss_i2i_decensor_v2.safetensors\" sha256=\"{expected}\""
        )),
        "{log}"
    );
}

#[test]
fn a_device_that_fails_its_test_keeps_reconstruction_off_and_skips_its_download() {
    let files = file_server();
    let root = TempDir::new().unwrap();
    let mut manifest = test_manifest(&files, 1, "");
    manifest.profiles[0].decensor.as_mut().unwrap().min_memory = 1 << 50;
    let service = Service::open(options(root.path(), manifest));
    let id = service.run(Job {
        input: page(root.path(), "crop.png", 8, 8),
        output: root.path().join("o.png"),
        work: Work::Decensor { seed: 1 },
        priority: 0,
    });
    match finished(&service, id) {
        JobState::Failed(issue) => assert!(
            matches!(issue.fault, Fault::GraphicsMemory { .. }),
            "{issue}"
        ),
        other => panic!("{other:?}"),
    }
    let set = set_dir(root.path(), &service);
    assert!(
        !set.join("models/loras/moss_i2i_decensor_v2.safetensors")
            .exists()
    );
    assert!(matches!(
        service.status().decensor_blocker,
        Some(Fault::GraphicsMemory { .. })
    ));
}

fn sign(manifest: &Manifest, key: &SigningKey) -> (Vec<u8>, String) {
    let bytes = serde_json::to_vec(manifest).unwrap();
    let signature = key.sign(&bytes).to_bytes();
    (bytes, base64(&signature))
}

fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let n = (u32::from(chunk[0]) << 16)
            | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8)
            | u32::from(*chunk.get(2).unwrap_or(&0));
        for i in 0..4 {
            out.push(if i <= chunk.len() {
                ALPHABET[((n >> (18 - 6 * i)) & 63) as usize] as char
            } else {
                '='
            });
        }
    }
    out
}

#[test]
fn a_failed_update_is_refused_and_a_good_one_is_used_between_jobs() {
    let files = file_server();
    let key = SigningKey::from_bytes(&[3; 32]);
    let root = TempDir::new().unwrap();
    let mut options = options(root.path(), test_manifest(&files, 1, ""));
    options.remote = Some(format!("http://127.0.0.1:{}/remote.json", files.port));
    options.public_key = base64(key.verifying_key().as_bytes());
    let service = Service::open(options);
    service.provision(&[Feature::Upscale]);
    wait("setup", Duration::from_secs(60), || {
        (service.status().setup == Setup::Ready).then_some(())
    });
    let first = service.status().installed.unwrap();

    // Serial 2 fails its smoke test: refused, the installed set stays active.
    let (bytes, signature) = sign(&test_manifest(&files, 2, "bad_probe"), &key);
    files
        .files
        .lock()
        .unwrap()
        .insert("remote.json".into(), bytes);
    files
        .files
        .lock()
        .unwrap()
        .insert("remote.json.sig".into(), signature.into_bytes());
    let outcome = service.check_update();
    assert!(
        outcome
            .as_ref()
            .is_err_and(|e| e.fault == Fault::SmokeFailed),
        "{outcome:?}"
    );
    assert!(
        matches!(service.status().update, Some(Update::Failed(ref issue)) if issue.fault == Fault::SmokeFailed)
    );
    assert_eq!(service.status().installed.unwrap().id, first.id);
    let id = service.run(Job {
        input: page(root.path(), "p.png", 4, 4),
        output: root.path().join("o.png"),
        work: Work::Upscale { scale: 2 },
        priority: 0,
    });
    assert!(matches!(finished(&service, id), JobState::Done { .. }));

    // A signature from another key is refused before anything downloads.
    let (bytes, signature) = sign(
        &test_manifest(&files, 3, ""),
        &SigningKey::from_bytes(&[4; 32]),
    );
    files
        .files
        .lock()
        .unwrap()
        .insert("remote.json".into(), bytes);
    files
        .files
        .lock()
        .unwrap()
        .insert("remote.json.sig".into(), signature.into_bytes());
    assert_eq!(
        service.check_update().map_err(|e| e.fault),
        Err(Fault::UpdateRefused)
    );
    assert_eq!(service.status().installed.unwrap().serial, 1);

    // Serial 3 passes: installed beside the old set and used for the next job.
    let (bytes, signature) = sign(&test_manifest(&files, 3, ""), &key);
    files
        .files
        .lock()
        .unwrap()
        .insert("remote.json".into(), bytes);
    files
        .files
        .lock()
        .unwrap()
        .insert("remote.json.sig".into(), signature.into_bytes());
    let installed = service.check_update().unwrap().unwrap();
    assert_eq!(installed.serial, 3);
    let id = service.run(Job {
        input: page(root.path(), "q.png", 4, 4),
        output: root.path().join("q-out.png"),
        work: Work::Upscale { scale: 2 },
        priority: 0,
    });
    assert!(matches!(finished(&service, id), JobState::Done { .. }));
    let state: serde_json::Value =
        serde_json::from_slice(&fs::read(root.path().join("Runtime/state.json")).unwrap()).unwrap();
    assert_eq!(state["active"]["serial"], 3);
    assert_eq!(state["previous"]["serial"], 1);
    assert!(
        fs::read_to_string(
            root.path()
                .join("Runtime/sets")
                .join(&installed.id)
                .join("fake.pid")
        )
        .is_ok()
    );

    // Going back is one call.
    service.rollback();
    wait("the rollback", Duration::from_secs(10), || {
        (service.status().installed.unwrap().serial == 1).then_some(())
    });
    assert_eq!(service.status().update, Some(Update::RolledBack));
}

#[test]
fn an_updated_set_that_will_not_start_goes_back_to_the_previous_one() {
    let files = file_server();
    let key = SigningKey::from_bytes(&[3; 32]);
    let root = TempDir::new().unwrap();
    let mut options = options(root.path(), test_manifest(&files, 1, ""));
    options.remote = Some(format!("http://127.0.0.1:{}/remote.json", files.port));
    options.public_key = base64(key.verifying_key().as_bytes());
    options.smoke = false;
    let service = Service::open(options);
    service.provision(&[Feature::Upscale]);
    wait("setup", Duration::from_secs(60), || {
        (service.status().setup == Setup::Ready).then_some(())
    });
    let (bytes, signature) = sign(&test_manifest(&files, 2, "no_start"), &key);
    files
        .files
        .lock()
        .unwrap()
        .insert("remote.json".into(), bytes);
    files
        .files
        .lock()
        .unwrap()
        .insert("remote.json.sig".into(), signature.into_bytes());
    assert_eq!(service.check_update().unwrap().unwrap().serial, 2);
    let id = service.run(Job {
        input: page(root.path(), "p.png", 4, 4),
        output: root.path().join("o.png"),
        work: Work::Upscale { scale: 2 },
        priority: 0,
    });
    let state = finished(&service, id);
    assert!(matches!(state, JobState::Done { .. }), "{state:?}");
    assert_eq!(service.status().installed.unwrap().serial, 1);
}

#[test]
fn an_interrupted_setup_resumes_after_pause_and_removal_frees_everything() {
    let files = file_server();
    let root = TempDir::new().unwrap();
    let manifest = test_manifest(&files, 1, "");
    // A large model makes the download long enough to pause.
    let big = files.add("big.bin", vec![5; 40 << 20]);
    let mut manifest = manifest;
    manifest.profiles[0].models.push(ModelFile {
        feature: Feature::Upscale,
        artifact: big,
        dest: "upscale_models/big.bin".into(),
    });
    let service = Service::open(options(root.path(), manifest));
    service.provision(&[Feature::Upscale]);
    wait("the download", Duration::from_secs(30), || {
        matches!(service.status().setup, Setup::Working(koma_desktop::restore::Phase::Downloading { done, .. }) if done > 0).then_some(())
    });
    service.pause();
    wait("the pause", Duration::from_secs(30), || {
        matches!(service.status().setup, Setup::Paused(_)).then_some(())
    });
    service.resume();
    wait("setup", Duration::from_secs(120), || {
        (service.status().setup == Setup::Ready).then_some(())
    });
    let usage = service.status().usage;
    assert!(usage > 40 << 20);
    let freed = service.remove().unwrap();
    assert!(freed >= usage - 4096, "freed {freed} of {usage}");
    assert_eq!(service.status().setup, Setup::NotInstalled);
    assert!(!root.path().join("Runtime/sets").exists());
}

#[test]
fn the_stand_in_rejects_requests_without_the_token() {
    let files = file_server();
    let root = TempDir::new().unwrap();
    let service = Service::open(options(root.path(), test_manifest(&files, 1, "")));
    let id = service.run(Job {
        input: page(root.path(), "p.png", 4, 4),
        output: root.path().join("o.png"),
        work: Work::Upscale { scale: 2 },
        priority: 0,
    });
    finished(&service, id);
    let record: Record =
        serde_json::from_slice(&fs::read(root.path().join("Runtime/runtime.json")).unwrap())
            .unwrap();
    let mut stream = TcpStream::connect(("127.0.0.1", record.port)).unwrap();
    stream
        .write_all(b"GET /system_stats HTTP/1.1\r\nHost: x\r\n\r\n")
        .unwrap();
    let mut answer = String::new();
    let _ = stream.read_to_string(&mut answer);
    assert!(answer.starts_with("HTTP/1.1 403"), "{answer}");
    let _ = fs::metadata(root.path()).map(|m| m.permissions().mode());
}

fn repaired(service: &Service) -> Repair {
    service.repair();
    wait("the repair", Duration::from_secs(120), || {
        service.status().repair.filter(|r| *r != Repair::Checking)
    })
}

fn installed_service(files: &Files, root: &Path) -> Service {
    let service = Service::open(options(root, test_manifest(files, 1, "")));
    service.provision(&[Feature::Upscale]);
    wait("setup", Duration::from_secs(60), || {
        (service.status().setup == Setup::Ready).then_some(())
    });
    service
}

#[test]
fn an_intact_install_needs_no_repair() {
    let files = file_server();
    let root = TempDir::new().unwrap();
    let service = installed_service(&files, root.path());
    let set = set_dir(root.path(), &service);
    assert!(set.join("files.json").is_file());
    assert_eq!(repaired(&service), Repair::Intact);
}

#[test]
fn a_damaged_model_is_fetched_again_and_used() {
    let files = file_server();
    let root = TempDir::new().unwrap();
    let service = installed_service(&files, root.path());
    let set = set_dir(root.path(), &service);
    // Hard links share the bytes, so this damages the blob too.
    let model = set.join("models/upscale_models/up2x.pth");
    let mut bytes = fs::read(&model).unwrap();
    bytes[0] ^= 0xff;
    fs::write(&model, &bytes).unwrap();
    assert_eq!(
        repaired(&service),
        Repair::Repaired {
            models: vec!["up2x.pth".into()],
            files: 0
        }
    );
    assert_eq!(fs::read(&model).unwrap(), vec![2; 1000]);
    assert_eq!(repaired(&service), Repair::Intact);
    let id = service.run(Job {
        input: page(root.path(), "p.png", 4, 4),
        output: root.path().join("o.png"),
        work: Work::Upscale { scale: 2 },
        priority: 0,
    });
    assert!(matches!(finished(&service, id), JobState::Done { .. }));
}

#[test]
fn a_damaged_runtime_file_reinstalls_the_set() {
    let files = file_server();
    let root = TempDir::new().unwrap();
    let service = installed_service(&files, root.path());
    let set = set_dir(root.path(), &service);
    let source = set.join("comfy/main.py");
    fs::write(&source, b"# changed\n").unwrap();
    fs::remove_file(set.join("python/lib/python3.12/site-packages/demo/__init__.py")).unwrap();
    assert_eq!(
        repaired(&service),
        Repair::Repaired {
            models: vec![],
            files: 2
        }
    );
    assert_eq!(fs::read(&source).unwrap(), b"# stand-in\n");
    assert!(
        set.join("python/lib/python3.12/site-packages/demo/__init__.py")
            .is_file()
    );
    assert_eq!(service.status().installed.unwrap().serial, 1);
    assert_eq!(repaired(&service), Repair::Intact);
}

#[test]
fn a_repair_that_cannot_download_keeps_the_installed_set() {
    let files = file_server();
    let root = TempDir::new().unwrap();
    let service = installed_service(&files, root.path());
    let set = set_dir(root.path(), &service);
    fs::write(set.join("comfy/main.py"), b"# changed\n").unwrap();
    files.files.lock().unwrap().clear();
    match repaired(&service) {
        Repair::Failed(issue) => assert_eq!(issue.fault, Fault::Offline, "{issue}"),
        other => panic!("{other:?}"),
    }
    assert!(set.join("python/bin/python3").is_file());
    assert_eq!(service.status().installed.unwrap().serial, 1);
}

#[test]
fn a_damaged_shipped_upscaler_is_rewritten_from_koma_itself() {
    let files = file_server();
    let root = TempDir::new().unwrap();
    let service = installed_service(&files, root.path());
    let set = set_dir(root.path(), &service);
    let shipped = set.join("models/upscale_models/up4x-latest-conservative.safetensors");
    fs::write(&shipped, b"damaged").unwrap();
    files.files.lock().unwrap().clear();
    assert_eq!(
        repaired(&service),
        Repair::Repaired {
            models: vec![],
            files: 1
        }
    );
    assert_eq!(
        fs::read(&shipped).unwrap(),
        koma_desktop::restore::provision::UP4X
    );
}

#[test]
fn a_detect_job_installs_its_detector_and_publishes_regions_with_masks() {
    let files = file_server();
    let root = TempDir::new().unwrap();
    let service = Service::open(options(root.path(), test_manifest(&files, 1, "")));
    let input = page(root.path(), "p01.png", 40, 30);
    let output = root.path().join("out/p01.json");
    let id = service.run(Job {
        input,
        output: output.clone(),
        work: Work::Detect {
            model: DetectModel::HentaiMrcnn268,
        },
        priority: 1,
    });
    match finished(&service, id) {
        JobState::Done { width, height, .. } => assert_eq!((width, height), (40, 30)),
        other => panic!("{other:?}"),
    }
    let detection: Detection = serde_json::from_str(&fs::read_to_string(&output).unwrap()).unwrap();
    assert_eq!(detection.model, "hentai-mrcnn-268");
    assert_eq!(detection.regions.len(), 1);
    assert_eq!(detection.regions[0].mask, "p01-0.png");
    assert_eq!(
        image::image_dimensions(root.path().join("out/p01-0.png")).unwrap(),
        (20, 15)
    );
    // The detector came with the first setup, which also tested it; reconstruction
    // models stayed away.
    let installed = service.status().installed.unwrap();
    assert_eq!(installed.features, vec![Feature::Upscale, Feature::Detect]);
    let set = set_dir(root.path(), &service);
    assert!(
        set.join("models/koma_detect/hentai-mrcnn-268.onnx")
            .is_file()
    );
    assert!(
        !set.join("models/loras/moss_i2i_decensor_v2.safetensors")
            .exists()
    );
    assert!(set.join("comfy/custom_nodes/koma_nodes/mrcnn.py").is_file());
    assert!(set.join("comfy/custom_nodes/koma_nodes/yolo.py").is_file());
    // Nothing of the job is left in the runtime's folders.
    let runtime = root.path().join("Runtime");
    assert_eq!(fs::read_dir(runtime.join("work/input")).unwrap().count(), 0);
    assert_eq!(
        fs::read_dir(runtime.join("work/output")).unwrap().count(),
        0
    );
}

#[test]
fn a_yolo_detect_job_installs_its_detector_and_publishes_regions_with_masks() {
    let files = file_server();
    let root = TempDir::new().unwrap();
    let mut manifest = test_manifest(&files, 1, "");
    let yolo = files.add("yolo11m-seg-2d.onnx", vec![8; 1600]);
    manifest.profiles[0].models.push(ModelFile {
        feature: Feature::Detect,
        artifact: yolo.clone(),
        dest: "koma_detect/yolo11m-seg-2d.onnx".into(),
    });
    manifest.profiles[0].detect.push(manifest::Detector {
        id: "yolo11m-seg-2d".into(),
        file: "yolo11m-seg-2d.onnx".into(),
        sha256: yolo.sha256.clone(),
    });
    let service = Service::open(options(root.path(), manifest));
    let input = page(root.path(), "p01.png", 40, 30);
    let output = root.path().join("out/p01.json");
    let id = service.run(Job {
        input,
        output: output.clone(),
        work: Work::Detect {
            model: DetectModel::Yolo11mSeg2d,
        },
        priority: 1,
    });
    match finished(&service, id) {
        JobState::Done { width, height, .. } => assert_eq!((width, height), (40, 30)),
        other => panic!("{other:?}"),
    }
    let detection: Detection = serde_json::from_str(&fs::read_to_string(&output).unwrap()).unwrap();
    assert_eq!(detection.model, "yolo11m-seg-2d");
    assert_eq!(detection.revision, yolo.sha256);
    assert_eq!(detection.regions.len(), 1);
    assert_eq!(detection.regions[0].mask, "p01-0.png");
    assert_eq!(
        image::image_dimensions(root.path().join("out/p01-0.png")).unwrap(),
        (20, 15)
    );
    let set = set_dir(root.path(), &service);
    assert!(set.join("models/koma_detect/yolo11m-seg-2d.onnx").is_file());
    assert!(set.join("comfy/custom_nodes/koma_nodes/yolo.py").is_file());
}

fn deblur_job(root: &Path, model: DeblurModel) -> Job {
    Job {
        input: page(root, "p02.png", 40, 30),
        output: root.join("out/p02.png"),
        work: Work::Deblur { model },
        priority: 1,
    }
}

#[test]
fn a_deblur_job_installs_its_model_and_publishes_the_page_at_its_own_size() {
    let files = file_server();
    let root = TempDir::new().unwrap();
    let manifest = test_manifest(&files, 1, "");
    let sha256 = manifest.profiles[0].deblur[0].sha256.clone();
    let service = Service::open(options(root.path(), manifest));
    let id = service.run(deblur_job(root.path(), DeblurModel::NafnetGopro));
    match finished(&service, id) {
        JobState::Done { width, height, .. } => assert_eq!((width, height), (40, 30)),
        other => panic!("{other:?}"),
    }
    assert_eq!(
        image::image_dimensions(root.path().join("out/p02.png")).unwrap(),
        (40, 30)
    );
    let installed = service.status().installed.unwrap();
    assert_eq!(installed.features, vec![Feature::Upscale, Feature::Deblur]);
    let set = set_dir(root.path(), &service);
    assert!(
        set.join("models/koma_deblur/nafnet-gopro.safetensors")
            .is_file()
    );
    assert!(
        set.join("comfy/custom_nodes/koma_nodes/deblur_arch.py")
            .is_file()
    );
    assert!(
        !set.join("models/koma_detect/hentai-mrcnn-268.onnx")
            .exists()
    );
    let log = fs::read_to_string(set.join("fake.log")).unwrap();
    assert!(
        log.contains(&format!(
            "deblur model=\"nafnet-gopro.safetensors\" model_id=\"nafnet-gopro\" arch=\"nafnet-local\" sha256=\"{sha256}\""
        )),
        "{log}"
    );
    let runtime = root.path().join("Runtime");
    assert_eq!(fs::read_dir(runtime.join("work/input")).unwrap().count(), 0);
    assert_eq!(
        fs::read_dir(runtime.join("work/output")).unwrap().count(),
        0
    );
}

#[test]
fn a_deblur_model_the_profile_does_not_ship_is_refused_without_output() {
    let files = file_server();
    let root = TempDir::new().unwrap();
    let service = Service::open(options(root.path(), test_manifest(&files, 1, "")));
    let job = deblur_job(root.path(), DeblurModel::RestormerDefocus);
    let output = job.output.clone();
    let id = service.run(job);
    match finished(&service, id) {
        JobState::Failed(issue) => assert_eq!(issue.fault, Fault::NoProfile, "{issue:?}"),
        other => panic!("{other:?}"),
    }
    assert!(!output.exists());
    // Refused before setup: nothing was downloaded or installed for it.
    assert!(service.status().installed.is_none());
}

#[test]
fn an_imported_deblur_model_runs_without_being_downloaded() {
    let files = file_server();
    let root = TempDir::new().unwrap();
    let mut manifest = test_manifest(&files, 1, "");
    // Nobody serves this model: only the local copy can supply it.
    let model = manifest.profiles[0]
        .models
        .iter_mut()
        .find(|m| m.feature == Feature::Deblur)
        .unwrap();
    model.artifact.url = "http://127.0.0.1:9/nafnet-gopro.safetensors".into();
    let copy = root.path().join("nafnet-gopro.safetensors");
    fs::write(&copy, vec![7; 1700]).unwrap();
    let service = Service::open(options(root.path(), manifest));
    assert_eq!(
        service.import(&copy).unwrap().as_deref(),
        Some("nafnet-gopro.safetensors")
    );
    let id = service.run(deblur_job(root.path(), DeblurModel::NafnetGopro));
    match finished(&service, id) {
        JobState::Done { width, height, .. } => assert_eq!((width, height), (40, 30)),
        other => panic!("{other:?}"),
    }
    // The person's copy is left as it was.
    assert_eq!(fs::read(&copy).unwrap(), vec![7; 1700]);
}
