#![cfg(any(windows, target_os = "macos"))]
//! Offline behaviour of the restoration runtime's building blocks: signed manifests,
//! resumable verified downloads, unpacking, staged sets with rollback and the graphs.

use ed25519_dalek::{Signer, SigningKey};
use koma_desktop::restore::{
    fetch::{self, Control, Halt},
    graph, install,
    manifest::{self, Artifact, Feature, Manifest, Refusal},
    store::{Installed, Store},
};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
    time::Duration,
};
use tempfile::TempDir;

fn b64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let n = (u32::from(chunk[0]) << 16)
            | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8)
            | u32::from(*chunk.get(2).unwrap_or(&0));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(ALPHABET[((n >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

fn sha(bytes: &[u8]) -> String {
    fetch::hex(&Sha256::digest(bytes))
}

fn artifact(name: &str, bytes: &[u8]) -> Artifact {
    Artifact {
        name: name.into(),
        url: format!("https://example.invalid/{name}"),
        sha256: sha(bytes),
        size: bytes.len() as u64,
    }
}

fn key() -> SigningKey {
    SigningKey::from_bytes(&[7; 32])
}

fn public(key: &SigningKey) -> String {
    b64(key.verifying_key().as_bytes())
}

fn signed(manifest: &Manifest, key: &SigningKey) -> (Vec<u8>, String) {
    let bytes = serde_json::to_vec(manifest).unwrap();
    let signature = b64(&key.sign(&bytes).to_bytes());
    (bytes, signature)
}

fn sample(serial: u64) -> Manifest {
    let mut manifest = manifest::embedded();
    manifest.serial = serial;
    manifest
}

// ---------------------------------------------------------------- manifests

#[test]
fn embedded_manifest_is_signed_by_the_release_key_and_pins_the_v2_adapter() {
    let manifest = manifest::embedded();
    manifest::verify(
        manifest::EMBEDDED.as_bytes(),
        manifest::EMBEDDED_SIGNATURE,
        manifest::PUBLIC_KEY,
    )
    .unwrap();
    for profile in &manifest.profiles {
        if let Some(decensor) = &profile.decensor {
            assert_eq!(decensor.adapter, "moss_i2i_decensor_v2.safetensors");
            assert_eq!(
                decensor.adapter_sha256,
                "03079f964e75377a32e4b1f796cbec54c40fbf005b34ed2fde0fcd64d87c20f9"
            );
            assert_eq!(
                (decensor.steps, decensor.cfg, decensor.sampler.as_str()),
                (50, 3.0, "er_sde")
            );
            assert_eq!(
                (decensor.uncond_skip.as_str(), decensor.resolution),
                ("22", 1024)
            );
            let adapter = profile
                .models
                .iter()
                .find(|m| m.dest == "loras/moss_i2i_decensor_v2.safetensors")
                .expect("the adapter is a model file");
            assert_eq!(adapter.artifact.sha256, decensor.adapter_sha256);
            assert_eq!(adapter.artifact.size, 148_721_896);
        }
        // Upscaling downloads nothing: its weights ship inside Koma.
        assert!(profile.models_for(&[Feature::Upscale]).next().is_none());
        assert_eq!(profile.upscale.x2, "up2x-latest-conservative.safetensors");
        assert_eq!(profile.upscale.x4, "up4x-latest-conservative.safetensors");
    }
    let ids: Vec<_> = manifest.profiles.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(
        ids,
        ["macos-arm64-mps", "windows-x64-cuda", "windows-x64-cpu"]
    );
}

#[test]
fn a_manifest_with_one_changed_byte_is_refused() {
    let key = key();
    let (mut bytes, signature) = signed(&sample(5), &key);
    let at = bytes.len() / 2;
    bytes[at] ^= 1;
    assert_eq!(
        manifest::accept(&bytes, &signature, &public(&key), None, "0.4.0-alpha.5"),
        Err(Refusal::Signature)
    );
}

#[test]
fn a_manifest_signed_by_another_key_is_refused() {
    let (bytes, signature) = signed(&sample(5), &SigningKey::from_bytes(&[9; 32]));
    assert_eq!(
        manifest::accept(&bytes, &signature, &public(&key()), None, "0.4.0-alpha.5"),
        Err(Refusal::Signature)
    );
}

#[test]
fn only_a_newer_serial_replaces_the_installed_set() {
    let key = key();
    let (bytes, signature) = signed(&sample(5), &key);
    for installed in [5, 6] {
        assert!(matches!(
            manifest::accept(
                &bytes,
                &signature,
                &public(&key),
                Some(installed),
                "0.4.0-alpha.5"
            ),
            Err(Refusal::NotNewer { .. })
        ));
    }
    let accepted =
        manifest::accept(&bytes, &signature, &public(&key), Some(4), "0.4.0-alpha.5").unwrap();
    assert_eq!(accepted.serial, 5);
}

#[test]
fn a_manifest_for_a_newer_koma_is_refused() {
    let key = key();
    let mut manifest = sample(5);
    manifest.min_app = "0.5.0".into();
    let (bytes, signature) = signed(&manifest, &key);
    assert_eq!(
        manifest::accept(&bytes, &signature, &public(&key), None, "0.4.0-alpha.5"),
        Err(Refusal::NeedsApp("0.5.0".into()))
    );
    assert!(manifest::version_key("0.4.0") > manifest::version_key("0.4.0-alpha.5"));
    assert!(manifest::version_key("0.4.0-alpha.10") > manifest::version_key("0.4.0-alpha.5"));
}

#[test]
fn a_signed_manifest_whose_files_leave_the_runtime_folder_is_refused() {
    let key = key();
    for dest in ["../outside.bin", "/etc/x", "models/../../x", "C:\\x"] {
        let mut manifest = sample(5);
        manifest.profiles[0].models[0].dest = dest.into();
        let (bytes, signature) = signed(&manifest, &key);
        assert!(
            matches!(
                manifest::accept(&bytes, &signature, &public(&key), None, "0.4.0-alpha.5"),
                Err(Refusal::Malformed(_))
            ),
            "{dest}"
        );
    }
}

// ---------------------------------------------------------------- downloads

#[derive(Clone, Copy)]
enum Serve {
    /// Answers ranges correctly.
    Good,
    /// Breaks the connection after this many bytes of the first response.
    BreakAfter(usize),
    /// Serves different bytes this many times, then the right ones.
    WrongTimes(usize),
    /// Sends slowly in small pieces.
    Slow,
}

struct Server {
    port: u16,
    requests: Arc<AtomicUsize>,
    ranges: Arc<Mutex<Vec<String>>>,
}

fn serve(body: Vec<u8>, mode: Serve) -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let requests = Arc::new(AtomicUsize::new(0));
    let ranges = Arc::new(Mutex::new(Vec::new()));
    let (count, seen) = (requests.clone(), ranges.clone());
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let index = count.fetch_add(1, Ordering::SeqCst);
            let body = body.clone();
            let seen = seen.clone();
            thread::spawn(move || answer(stream, &body, mode, index, &seen));
        }
    });
    Server {
        port,
        requests,
        ranges,
    }
}

fn answer(
    mut stream: TcpStream,
    body: &[u8],
    mode: Serve,
    index: usize,
    seen: &Mutex<Vec<String>>,
) {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut start = 0usize;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
            break;
        }
        if let Some(range) = line.to_ascii_lowercase().strip_prefix("range: bytes=") {
            seen.lock().unwrap().push(range.trim().to_owned());
            start = range.trim().trim_end_matches('-').parse().unwrap();
        }
    }
    let mut payload = body.to_vec();
    if let Serve::WrongTimes(times) = mode
        && index < times
    {
        payload.iter_mut().for_each(|b| *b = b.wrapping_add(1));
    }
    let part = &payload[start..];
    let head = if start > 0 {
        format!(
            "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: bytes {start}-{}/{}\r\nConnection: close\r\n\r\n",
            part.len(),
            body.len() - 1,
            body.len()
        )
    } else {
        format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            part.len()
        )
    };
    let _ = stream.write_all(head.as_bytes());
    match mode {
        Serve::BreakAfter(bytes) if index == 0 => {
            let _ = stream.write_all(&part[..bytes]);
            let _ = stream.shutdown(std::net::Shutdown::Both);
        }
        Serve::Slow => {
            for piece in part.chunks(4096) {
                if stream.write_all(piece).is_err() {
                    return;
                }
                thread::sleep(Duration::from_millis(5));
            }
        }
        _ => {
            let _ = stream.write_all(part);
        }
    }
}

fn payload(size: usize) -> Vec<u8> {
    (0..size).map(|i| (i * 31 % 251) as u8).collect()
}

fn get(server: &Server, item: &Artifact, folder: &Path, control: &Control) -> Result<(), Halt> {
    fetch::fetch(
        &fetch::agent(false),
        item,
        &format!("http://127.0.0.1:{}/{}", server.port, item.name),
        &folder.join(format!("{}.part", item.sha256)),
        &folder.join(&item.sha256),
        control,
    )
}

#[test]
fn a_download_lands_verified_and_reports_its_bytes() {
    let body = payload(300_000);
    let item = artifact("weights.bin", &body);
    let server = serve(body.clone(), Serve::Good);
    let folder = TempDir::new().unwrap();
    let control = Control::new();
    get(&server, &item, folder.path(), &control).unwrap();
    assert_eq!(fs::read(folder.path().join(&item.sha256)).unwrap(), body);
    assert!(!folder.path().join(format!("{}.part", item.sha256)).exists());
    assert_eq!(control.done.load(Ordering::SeqCst), body.len() as u64);
}

#[test]
fn a_broken_connection_resumes_from_where_it_stopped() {
    let body = payload(500_000);
    let item = artifact("weights.bin", &body);
    let server = serve(body.clone(), Serve::BreakAfter(123_456));
    let folder = TempDir::new().unwrap();
    get(&server, &item, folder.path(), &Control::new()).unwrap();
    assert_eq!(fs::read(folder.path().join(&item.sha256)).unwrap(), body);
    assert_eq!(*server.ranges.lock().unwrap(), vec!["123456-".to_owned()]);
}

#[test]
fn a_paused_download_keeps_its_part_and_resumes_with_a_range() {
    let body = payload(2_000_000);
    let item = artifact("weights.bin", &body);
    let server = serve(body.clone(), Serve::Slow);
    let folder = TempDir::new().unwrap();
    let control = Control::new();
    let pauser = {
        let control = control.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(300));
            control.pause();
        })
    };
    assert_eq!(
        get(&server, &item, folder.path(), &control),
        Err(Halt::Paused)
    );
    pauser.join().unwrap();
    let part = folder.path().join(format!("{}.part", item.sha256));
    let kept = fs::metadata(&part).unwrap().len();
    assert!(kept > 0 && kept < body.len() as u64, "kept {kept}");
    control.resume();
    get(&server, &item, folder.path(), &control).unwrap();
    assert_eq!(fs::read(folder.path().join(&item.sha256)).unwrap(), body);
    assert_eq!(
        server.ranges.lock().unwrap().first(),
        Some(&format!("{kept}-"))
    );
}

#[test]
fn a_corrupt_download_is_deleted_and_fetched_once_more() {
    let body = payload(100_000);
    let item = artifact("weights.bin", &body);
    let server = serve(body.clone(), Serve::WrongTimes(1));
    let folder = TempDir::new().unwrap();
    get(&server, &item, folder.path(), &Control::new()).unwrap();
    assert_eq!(fs::read(folder.path().join(&item.sha256)).unwrap(), body);
    assert_eq!(server.requests.load(Ordering::SeqCst), 2);
}

#[test]
fn a_server_that_keeps_sending_other_bytes_fails_without_leaving_files() {
    let body = payload(100_000);
    let item = artifact("weights.bin", &body);
    let server = serve(body, Serve::WrongTimes(99));
    let folder = TempDir::new().unwrap();
    assert_eq!(
        get(&server, &item, folder.path(), &Control::new()),
        Err(Halt::Mismatch)
    );
    assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 0);
}

#[test]
fn an_intact_file_is_not_downloaded_again_and_a_damaged_one_is_repaired() {
    let body = payload(50_000);
    let item = artifact("weights.bin", &body);
    let server = serve(body.clone(), Serve::Good);
    let folder = TempDir::new().unwrap();
    fs::write(folder.path().join(&item.sha256), &body).unwrap();
    get(&server, &item, folder.path(), &Control::new()).unwrap();
    assert_eq!(server.requests.load(Ordering::SeqCst), 0);
    let mut damaged = body.clone();
    damaged[10] ^= 0xff;
    fs::write(folder.path().join(&item.sha256), &damaged).unwrap();
    get(&server, &item, folder.path(), &Control::new()).unwrap();
    assert_eq!(server.requests.load(Ordering::SeqCst), 1);
    assert_eq!(fs::read(folder.path().join(&item.sha256)).unwrap(), body);
}

#[test]
fn a_stopped_download_reports_stopped() {
    let body = payload(10_000);
    let item = artifact("weights.bin", &body);
    let server = serve(body, Serve::Good);
    let folder = TempDir::new().unwrap();
    let control = Control::new();
    control.cancel();
    assert_eq!(
        get(&server, &item, folder.path(), &control),
        Err(Halt::Cancelled)
    );
    assert_eq!(server.requests.load(Ordering::SeqCst), 0);
}

// ---------------------------------------------------------------- unpacking

fn zip_file(path: &Path, entries: &[(&str, &[u8])]) {
    let mut writer = zip::ZipWriter::new(fs::File::create(path).unwrap());
    for (name, data) in entries {
        writer
            .start_file(*name, zip::write::SimpleFileOptions::default())
            .unwrap();
        writer.write_all(data).unwrap();
    }
    writer.finish().unwrap();
}

#[test]
fn a_wheel_installs_into_site_packages_without_pip() {
    let folder = TempDir::new().unwrap();
    let wheel = folder.path().join("demo-1.0-py3-none-any.whl");
    zip_file(
        &wheel,
        &[
            ("demo/__init__.py", b"VALUE = 1\n"),
            ("demo-1.0.dist-info/METADATA", b"Name: demo\n"),
            ("demo-1.0.dist-info/RECORD", b""),
            ("demo-1.0.data/purelib/demo_extra.py", b"X = 2\n"),
            ("demo-1.0.data/data/share/demo.txt", b"data\n"),
            ("demo-1.0.data/scripts/demo", b"#!python\n"),
        ],
    );
    let site = folder.path().join("python/lib/site-packages");
    let prefix = folder.path().join("python");
    fs::create_dir_all(&site).unwrap();
    install::wheel(&wheel, &site, &prefix).unwrap();
    assert_eq!(
        fs::read(site.join("demo/__init__.py")).unwrap(),
        b"VALUE = 1\n"
    );
    assert_eq!(fs::read(site.join("demo_extra.py")).unwrap(), b"X = 2\n");
    assert_eq!(fs::read(prefix.join("share/demo.txt")).unwrap(), b"data\n");
    assert_eq!(
        fs::read_to_string(site.join("demo-1.0.dist-info/INSTALLER")).unwrap(),
        "koma\n"
    );
    assert!(!prefix.join("scripts").exists() && !prefix.join("bin/demo").exists());
}

#[test]
fn archive_entries_that_escape_the_folder_are_refused() {
    let folder = TempDir::new().unwrap();
    for name in ["../escape.txt", "/abs.txt", "a/../../escape.txt"] {
        let archive = folder.path().join("bad.zip");
        zip_file(&archive, &[(name, b"x")]);
        let dest = folder.path().join("out");
        assert!(install::unzip(&archive, &dest, "").is_err(), "{name}");
        assert!(!folder.path().join("escape.txt").exists());
    }
    assert!(install::below(folder.path(), "..").is_err());
    assert!(install::below(folder.path(), "C:\\Windows").is_err() || cfg!(not(windows)));
}

#[test]
fn a_source_archive_unpacks_without_its_top_folder() {
    let folder = TempDir::new().unwrap();
    let archive = folder.path().join("src.zip");
    zip_file(
        &archive,
        &[
            ("ComfyUI-abc/main.py", b"print()\n"),
            ("ComfyUI-abc/comfy/x.py", b""),
        ],
    );
    install::unzip(&archive, &folder.path().join("set/ComfyUI"), "ComfyUI-abc").unwrap();
    assert!(folder.path().join("set/ComfyUI/main.py").is_file());
    assert!(folder.path().join("set/ComfyUI/comfy/x.py").is_file());
}

#[test]
fn a_python_archive_unpacks_with_its_executable_bit() {
    let folder = TempDir::new().unwrap();
    let archive = folder.path().join("python.tar.gz");
    {
        let gz = flate2::write::GzEncoder::new(
            fs::File::create(&archive).unwrap(),
            flate2::Compression::fast(),
        );
        let mut tar = tar::Builder::new(gz);
        let mut header = tar::Header::new_gnu();
        header.set_size(3);
        header.set_mode(0o755);
        header.set_cksum();
        tar.append_data(&mut header, "python/bin/python3", &b"bin"[..])
            .unwrap();
        tar.into_inner().unwrap().finish().unwrap();
    }
    install::untar_gz(&archive, &folder.path().join("set"), "").unwrap();
    let program = folder.path().join("set/python/bin/python3");
    assert_eq!(fs::read(&program).unwrap(), b"bin");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&program).unwrap().permissions().mode() & 0o111,
            0o111
        );
    }
}

// ---------------------------------------------------------------- staged sets

fn installed(id: &str, serial: u64) -> Installed {
    Installed {
        id: id.into(),
        set: id.into(),
        profile: "macos-arm64-mps".into(),
        serial,
        features: vec![Feature::Upscale],
    }
}

fn stage(store: &Store, id: &str, bytes: usize) {
    let staged = store.staging().join(id);
    fs::create_dir_all(staged.join("python")).unwrap();
    fs::write(staged.join("python/lib.bin"), vec![1u8; bytes]).unwrap();
    store.commit_staged(id, &sample(1)).unwrap();
}

#[test]
fn activation_keeps_the_previous_set_and_rollback_returns_to_it() {
    let root = TempDir::new().unwrap();
    let store = Store::new(root.path());
    stage(&store, "a", 1000);
    store.activate(installed("a", 1)).unwrap();
    stage(&store, "b", 2000);
    store.activate(installed("b", 2)).unwrap();
    let state = store.state();
    assert_eq!(state.active.as_ref().unwrap().id, "b");
    assert_eq!(state.previous.as_ref().unwrap().id, "a");
    assert_eq!(store.rollback().unwrap().unwrap().id, "a");
    let state = store.state();
    assert_eq!(state.active.unwrap().id, "a");
    assert!(state.previous.is_none());
    assert_eq!(state.refused, vec!["b".to_owned()]);
    assert!(store.active().is_some());
}

#[test]
fn a_third_set_removes_the_oldest_and_reports_the_freed_bytes() {
    let root = TempDir::new().unwrap();
    let store = Store::new(root.path());
    stage(&store, "a", 10_000);
    store.activate(installed("a", 1)).unwrap();
    stage(&store, "b", 20_000);
    store.activate(installed("b", 2)).unwrap();
    stage(&store, "c", 30_000);
    let oldest = install::size(&store.set_dir("a"));
    assert!(oldest > 10_000, "the set's records count too");
    let freed = store.activate(installed("c", 3)).unwrap();
    assert!(!store.set_dir("a").exists());
    assert!(store.set_dir("b").exists() && store.set_dir("c").exists());
    assert_eq!(freed, oldest);
}

#[test]
fn a_set_that_failed_its_test_leaves_the_active_set_alone() {
    let root = TempDir::new().unwrap();
    let store = Store::new(root.path());
    stage(&store, "a", 100);
    store.activate(installed("a", 1)).unwrap();
    fs::create_dir_all(store.staging().join("b/python")).unwrap();
    store.refuse("b").unwrap();
    assert_eq!(store.state().active.unwrap().id, "a");
    assert!(!store.staging().join("b").exists());
    assert_eq!(store.state().refused, vec!["b".to_owned()]);
}

#[test]
fn removal_deletes_every_runtime_file_and_counts_them() {
    let root = TempDir::new().unwrap();
    let store = Store::new(root.path().join("Runtime"));
    stage(&store, "a", 4096);
    store.activate(installed("a", 1)).unwrap();
    fs::create_dir_all(store.blobs()).unwrap();
    fs::write(store.blobs().join("abc"), vec![0u8; 8192]).unwrap();
    let before = store.usage();
    assert!(before >= 4096 + 8192);
    assert_eq!(store.remove_all().unwrap(), before);
    assert_eq!(store.usage(), 0);
    assert!(store.state().active.is_none());
}

#[test]
fn a_hard_linked_model_counts_once() {
    let root = TempDir::new().unwrap();
    let store = Store::new(root.path());
    fs::create_dir_all(store.blobs()).unwrap();
    fs::write(store.blobs().join("m"), vec![0u8; 100_000]).unwrap();
    install::place(&store.blobs().join("m"), &store.sets().join("a/models/m")).unwrap();
    install::place(&store.blobs().join("m"), &store.sets().join("b/models/m")).unwrap();
    let usage = store.usage();
    if cfg!(unix) {
        assert_eq!(usage, 100_000);
    } else {
        assert!(usage >= 100_000);
    }
}

#[test]
fn a_local_file_is_imported_only_if_it_matches_the_manifest() {
    let root = TempDir::new().unwrap();
    let store = Store::new(root.path().join("Runtime"));
    let mut profile = sample(1).profiles[0].clone();
    let right = b"model bytes".to_vec();
    profile.models[0].artifact = artifact("up2x.pth", &right);
    let file = root.path().join("download.pth");
    fs::write(&file, &right).unwrap();
    assert_eq!(
        store.import(&file, &profile).unwrap(),
        Some("up2x.pth".into())
    );
    assert_eq!(
        fs::read(store.blob(&profile.models[0].artifact)).unwrap(),
        right
    );
    fs::write(&file, b"other bytes").unwrap();
    assert_eq!(store.import(&file, &profile).unwrap(), None);
}

#[test]
fn unused_blobs_and_stale_sets_are_collected() {
    let root = TempDir::new().unwrap();
    let store = Store::new(root.path());
    stage(&store, "a", 10);
    store.activate(installed("a", 1)).unwrap();
    fs::create_dir_all(store.sets().join("orphan")).unwrap();
    fs::write(store.sets().join("orphan/x"), vec![0u8; 500]).unwrap();
    fs::create_dir_all(store.blobs()).unwrap();
    fs::write(store.blobs().join("unused"), vec![0u8; 700]).unwrap();
    let kept = sample(1).profiles[0].models[0].artifact.sha256.clone();
    fs::write(store.blobs().join(&kept), vec![0u8; 300]).unwrap();
    assert_eq!(store.collect().unwrap(), 1200);
    assert!(store.blobs().join(kept).exists());
}

// ---------------------------------------------------------------- graphs

#[test]
fn the_decensor_graph_binds_the_pinned_adapter_and_settings() {
    let manifest = manifest::embedded();
    let settings = manifest.profiles[0].decensor.clone().unwrap();
    let graph = graph::decensor(&settings, "in.png", "out.png", 20).unwrap();
    let text = graph.to_string();
    assert!(!text.contains("\"$"), "{text}");
    assert_eq!(graph["3"]["class_type"], "KomaDecensorReference");
    assert_eq!(
        graph["3"]["inputs"]["lora_name"],
        "moss_i2i_decensor_v2.safetensors"
    );
    assert_eq!(
        graph["3"]["inputs"]["sha256"],
        settings.adapter_sha256.as_str()
    );
    assert_eq!(graph["6"]["inputs"]["steps"], 50);
    assert_eq!(graph["6"]["inputs"]["cfg"], 3.0);
    assert_eq!(graph["6"]["inputs"]["sampler_name"], "er_sde");
    assert_eq!(graph["6"]["inputs"]["uncond_skip_layers"], "22");
    assert_eq!(graph["6"]["inputs"]["seed"], 20);
    assert_eq!(graph["8"]["inputs"]["name"], "out.png");
}

#[test]
fn the_upscale_graph_picks_the_model_for_each_scale() {
    let manifest = manifest::embedded();
    let upscale = &manifest.profiles[0].upscale;
    for (scale, model) in [
        (2, "up2x-latest-conservative.safetensors"),
        (4, "up4x-latest-conservative.safetensors"),
    ] {
        let graph = graph::upscale(upscale, scale, "in.png", "out.png", 256).unwrap();
        assert_eq!(graph["2"]["inputs"]["model_name"], model);
        assert_eq!(graph["3"]["inputs"]["tile"], 256);
    }
}

#[test]
fn filling_a_graph_refuses_missing_and_unknown_values() {
    let template = r#"{"1": {"inputs": {"a": "$a", "b": "$b"}}}"#;
    let mut values = serde_json::Map::new();
    values.insert("a".into(), 1.into());
    assert_eq!(
        graph::fill(template, &values),
        Err(graph::Unfilled::Missing("b".into()))
    );
    values.insert("b".into(), 2.into());
    values.insert("c".into(), 3.into());
    assert_eq!(
        graph::fill(template, &values),
        Err(graph::Unfilled::Unused("c".into()))
    );
}

#[test]
fn the_smoke_test_requires_every_node_the_graphs_use() {
    let nodes = graph::required_nodes();
    for node in [
        "KomaMossLoader",
        "KomaConditioning",
        "KomaDecensorReference",
        "MossSpectrumKSampler",
        "VAEDecode",
        "KomaLoadImage",
        "KomaSaveImage",
        "UpscaleModelLoader",
        "KomaUpscale",
    ] {
        assert!(
            nodes.iter().any(|n| n == node),
            "{node} missing from {nodes:?}"
        );
    }
}

#[test]
fn out_of_memory_is_recognised_in_each_backend_s_wording() {
    use koma_desktop::restore::runtime::out_of_memory;
    assert!(out_of_memory(
        "CUDA out of memory. Tried to allocate 2.00 GiB"
    ));
    assert!(out_of_memory(
        "MPS backend out of memory (MPS allocated: 18.1 GB)"
    ));
    assert!(out_of_memory("OutOfMemoryError: allocation failed"));
    assert!(!out_of_memory("RuntimeError: shape mismatch"));
}

#[test]
fn shipped_upscalers_match_the_manifest_and_are_safetensors() {
    use koma_desktop::restore::provision::{UP2X, UP4X};
    for profile in &manifest::embedded().profiles {
        assert_eq!(sha(UP2X), profile.upscale.x2_sha256);
        assert_eq!(sha(UP4X), profile.upscale.x4_sha256);
    }
    for bytes in [UP2X, UP4X] {
        // An 8-byte little-endian header length, then a JSON header: no pickle.
        let length = u64::from_le_bytes(bytes[..8].try_into().unwrap()) as usize;
        let header: serde_json::Value = serde_json::from_slice(&bytes[8..8 + length]).unwrap();
        assert!(header["__metadata__"]["source_sha256"].is_string());
        assert!(header.as_object().unwrap().len() > 10);
    }
}

#[test]
fn shipped_conditioning_matches_its_pinned_checksums() {
    let manifest = manifest::embedded();
    for profile in manifest.profiles.iter().filter_map(|p| p.decensor.as_ref()) {
        assert_eq!(
            sha(koma_desktop::restore::provision::POSITIVE),
            profile.positive_sha256
        );
        assert_eq!(
            sha(koma_desktop::restore::provision::NEGATIVE),
            profile.negative_sha256
        );
    }
}

#[test]
fn smoke_test_page_is_a_valid_png_of_the_asked_size() {
    let folder = TempDir::new().unwrap();
    let path = folder.path().join("p.png");
    fs::write(&path, koma_desktop::restore::provision::image_bytes(32, 20)).unwrap();
    assert_eq!(
        koma_desktop::restore::provision::png_size(&path),
        Some((32, 20))
    );
    let mut bytes = Vec::new();
    fs::File::open(&path)
        .unwrap()
        .read_to_end(&mut bytes)
        .unwrap();
    let decoded = image::load_from_memory(&bytes).unwrap();
    assert_eq!((decoded.width(), decoded.height()), (32, 20));
}

#[test]
fn a_finished_image_is_published_whole_and_replaces_an_older_one() {
    let folder = TempDir::new().unwrap();
    let produced = folder.path().join("produced.png");
    let output = folder.path().join("pages").join("p.png");
    fs::create_dir_all(output.parent().unwrap()).unwrap();
    fs::write(&output, b"older").unwrap();
    fs::write(&produced, b"\x89PNG new page").unwrap();
    koma_desktop::restore::store::publish(&produced, &output).unwrap();
    assert_eq!(fs::read(&output).unwrap(), b"\x89PNG new page");
    assert!(!output.with_extension("png.part").exists());
    let names: Vec<_> = fs::read_dir(output.parent().unwrap())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(names, vec![std::ffi::OsString::from("p.png")]);
}
