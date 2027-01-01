#![cfg(any(windows, target_os = "macos"))]
//! Offline behaviour of the restoration runtime's building blocks: signed manifests,
//! resumable verified downloads, unpacking, staged sets with rollback and the graphs.

use ed25519_dalek::{Signer, SigningKey};
use koma_desktop::restore::{
    Blur, DeblurModel,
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
fn beta_can_use_an_alpha_runtime_but_not_a_newer_beta() {
    let key = key();
    let mut m: Manifest = serde_json::from_str(manifest::EMBEDDED).unwrap();
    for (minimum, allowed) in [
        ("0.4.0-alpha.10", true),
        ("0.4.0-beta.1", true),
        ("0.4.0-beta.2", false),
        ("0.4.0", false),
    ] {
        m.min_app = minimum.into();
        let (bytes, signature) = signed(&m, &key);
        let result = manifest::accept(&bytes, &signature, &public(&key), None, "0.4.0-beta.1");
        if allowed {
            assert_eq!(result.unwrap().min_app, minimum);
        } else {
            assert_eq!(result, Err(Refusal::NeedsApp(minimum.into())));
        }
    }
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
fn diffusion_cream_graphs_use_the_pinned_xl_pair_and_the_submitted_mask() {
    use koma_restore::Censor;
    let manifest = manifest::embedded();
    for profile in &manifest.profiles {
        let files: Vec<_> = profile.models_for(&[Feature::DiffusionCream]).collect();
        if profile.decensor.is_none() {
            assert!(files.is_empty());
            continue;
        }
        assert_eq!(files.len(), 2);
        assert_eq!(
            files.iter().map(|m| m.artifact.size).sum::<u64>(),
            9_451_692_448
        );
        for model in files {
            assert!(model.dest.ends_with(&model.artifact.name));
            assert!(model.artifact.url.starts_with("https://huggingface.co/"));
            assert_eq!(model.artifact.sha256.len(), 64);
        }
    }
    for (kind, control, cfg, denoise) in [
        (Censor::Bar, "repaint", 5, 1.0),
        (Censor::Mosaic, "tile", 7, 0.5),
    ] {
        let g = graph::diffusion_cream(kind, "crop.png", "out.png", 321).unwrap();
        assert_eq!(g["68"]["inputs"]["image"], "crop.png");
        assert_eq!(
            g["12"]["inputs"]["ckpt_name"],
            "animagine-xl-4.0-opt.safetensors"
        );
        assert_eq!(
            g["45"]["inputs"]["control_net_name"],
            "controlnet-union-sdxl-1.0.safetensors"
        );
        assert_eq!(g["46"]["inputs"]["type"], control);
        assert_eq!(g["55"]["inputs"]["image"], serde_json::json!(["hint", 0]));
        let sample = &g["3"]["inputs"];
        assert_eq!(sample["seed"], 321);
        assert_eq!(sample["steps"], 10);
        assert_eq!(sample["sampler_name"], "euler");
        assert_eq!(sample["scheduler"], "beta");
        assert_eq!(sample["cfg"], cfg);
        assert_eq!(sample["denoise"].as_f64(), Some(denoise));
        let mask_node = if kind == Censor::Bar { "hint" } else { "102" };
        assert_eq!(g[mask_node]["inputs"]["mask"], serde_json::json!(["68", 1]));
        assert_eq!(g["out"]["inputs"]["name"], "out.png");
        for node in g.as_object().unwrap().values() {
            for input in node["inputs"]
                .as_object()
                .unwrap()
                .values()
                .filter(|v| v.is_array())
            {
                assert!(
                    g.get(input[0].as_str().unwrap()).is_some(),
                    "broken link: {input}"
                );
            }
        }
    }
}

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

// ---------------------------------------------------------------- detection

const HENTAI_SHA256: &str = "78760b67b3ed4c19ba6608d8c08b5f091630b89b1d08f91a56ee839e2a6d4345";

#[test]
fn every_profile_installs_the_pinned_hent_ai_detector_with_detection() {
    for profile in &manifest::embedded().profiles {
        assert!(
            profile.features().contains(&Feature::Detect),
            "{}",
            profile.id
        );
        let detector = &profile.detect[0];
        assert_eq!(
            (detector.id.as_str(), detector.sha256.as_str()),
            ("hentai-mrcnn-268", HENTAI_SHA256)
        );
        let files: Vec<_> = profile.models_for(&[Feature::Detect]).collect();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].dest, "koma_detect/hentai-mrcnn-268.onnx");
        assert_eq!(files[0].artifact.sha256, HENTAI_SHA256);
        assert_eq!(files[0].artifact.size, 254_262_335);
        assert!(files[0].artifact.url.starts_with(
            "https://huggingface.co/vadik82/censor-mrcnn-onnx/resolve/30b3c4f08810e2c4b3b0fc39fc6d522d930b64fa/"
        ));
        // ONNX Runtime comes with the base runtime: the CUDA 13 build next to the cu132
        // torch, the plain build elsewhere.
        let runtime: Vec<_> = profile
            .wheels
            .iter()
            .filter(|w| w.name.starts_with("onnxruntime"))
            .map(|w| w.name.as_str())
            .collect();
        let gpu = profile.id == "windows-x64-cuda";
        assert_eq!(runtime.len(), 1, "{}", profile.id);
        assert_eq!(
            runtime[0].starts_with("onnxruntime_gpu-1.32.0"),
            gpu,
            "{}",
            profile.id
        );
        assert!(runtime[0].contains("1.32.0"));
    }
    assert!(
        manifest::embedded()
            .notices
            .iter()
            .any(|n| n.license == "MIT" && n.component.contains("hent-AI"))
    );
}

#[test]
fn a_detector_without_its_model_file_is_refused() {
    let key = key();
    let mut manifest = sample(5);
    manifest.profiles[0].detect[0].sha256 = "0".repeat(64);
    let (bytes, signature) = signed(&manifest, &key);
    assert!(matches!(
        manifest::accept(&bytes, &signature, &public(&key), None, "0.4.0-alpha.5"),
        Err(Refusal::Malformed(_))
    ));
}

#[test]
fn yolo11m_seg_2d_is_a_known_detector_accepted_by_the_manifest_and_graph() {
    use koma_desktop::restore::DetectModel;
    assert_eq!(DetectModel::Yolo11mSeg2d.id(), "yolo11m-seg-2d");
    assert_eq!(
        DetectModel::from_id("yolo11m-seg-2d"),
        Some(DetectModel::Yolo11mSeg2d)
    );
    assert!(DetectModel::ALL.contains(&DetectModel::Yolo11mSeg2d));
    let key = key();
    let mut manifest = sample(5);
    let sha = "c58d61183be02522a10ef915c554f85de75f3064017e4904bf3c501809f309b9";
    manifest.profiles[0].models.push(manifest::ModelFile {
        feature: Feature::Detect,
        artifact: manifest::Artifact {
            name: "yolo11m-seg-2d.onnx".into(),
            url: "https://example.invalid/yolo11m-seg-2d.onnx".into(),
            sha256: sha.into(),
            size: 45_170_538,
        },
        dest: "koma_detect/yolo11m-seg-2d.onnx".into(),
    });
    manifest.profiles[0].detect.push(manifest::Detector {
        id: "yolo11m-seg-2d".into(),
        file: "yolo11m-seg-2d.onnx".into(),
        sha256: sha.into(),
    });
    let (bytes, signature) = signed(&manifest, &key);
    let accepted =
        manifest::accept(&bytes, &signature, &public(&key), None, "0.4.0-alpha.5").unwrap();
    let detector = accepted.profiles[0]
        .detect
        .iter()
        .find(|d| d.id == "yolo11m-seg-2d")
        .unwrap();
    let graph = graph::detect(detector, "in.png", "out.json", 0.05).unwrap();
    let node = &graph["1"];
    assert_eq!(node["class_type"], "KomaDetect");
    assert_eq!(node["inputs"]["model"], "yolo11m-seg-2d.onnx");
    assert_eq!(node["inputs"]["model_id"], "yolo11m-seg-2d");
    assert_eq!(node["inputs"]["sha256"], sha);
    assert_eq!(node["inputs"]["floor"], 0.05);

    let mut bad = manifest.clone();
    bad.profiles[0].detect[1].id = "unknown-detector".into();
    let (bytes, signature) = signed(&bad, &key);
    assert!(matches!(
        manifest::accept(&bytes, &signature, &public(&key), None, "0.4.0-alpha.5"),
        Err(Refusal::Malformed(_))
    ));
}

#[test]
fn the_detect_graph_names_the_pinned_file_its_hash_and_the_floor() {
    let profile = &manifest::embedded().profiles[1];
    let graph = graph::detect(&profile.detect[0], "in.png", "out.json", 0.05).unwrap();
    let node = &graph["1"];
    assert_eq!(node["class_type"], "KomaDetect");
    let inputs = &node["inputs"];
    assert_eq!(inputs["model"], "hentai-mrcnn-268.onnx");
    assert_eq!(inputs["model_id"], "hentai-mrcnn-268");
    assert_eq!(inputs["sha256"], HENTAI_SHA256);
    assert_eq!(inputs["floor"], 0.05);
    assert_eq!(
        (inputs["name"].as_str(), inputs["output"].as_str()),
        (Some("in.png"), Some("out.json"))
    );
    assert!(graph::required_nodes().contains(&"KomaDetect".to_owned()));
}

fn mask(path: &Path, width: u32, height: u32) {
    image::GrayImage::from_pixel(width, height, image::Luma([255]))
        .save(path)
        .unwrap();
}

fn produced_detection(folder: &Path, regions: &[(&str, f64, [u32; 4])]) -> std::path::PathBuf {
    let regions: Vec<serde_json::Value> = regions
        .iter()
        .enumerate()
        .map(|(k, (class, score, [x, y, w, h]))| {
            let name = format!("koma-1-7-{k}.png");
            mask(&folder.join(&name), *w, *h);
            serde_json::json!({"class": class, "score": score,
                "bounds": {"x": x, "y": y, "width": w, "height": h}, "mask": name})
        })
        .collect();
    let path = folder.join("koma-1-7.json");
    fs::write(
        &path,
        serde_json::json!({"model": "hentai-mrcnn-268", "revision": HENTAI_SHA256,
            "width": 100, "height": 80, "regions": regions})
        .to_string(),
    )
    .unwrap();
    path
}

#[test]
fn a_detection_is_published_with_its_masks_renamed_beside_it() {
    use koma_desktop::restore::detect::publish_detection;
    let work = TempDir::new().unwrap();
    let pages = TempDir::new().unwrap();
    let output = pages.path().join("out").join("p01.json");
    // An earlier result of the same page had three masks.
    fs::create_dir_all(output.parent().unwrap()).unwrap();
    for k in 0..3 {
        fs::write(output.with_file_name(format!("p01-{k}.png")), b"old").unwrap();
    }
    let produced = produced_detection(
        work.path(),
        &[
            ("mosaic", 0.97, [10, 20, 30, 40]),
            ("bar", 0.06, [0, 0, 100, 80]),
        ],
    );
    let detection = publish_detection(
        &produced,
        &output,
        (100, 80),
        "hentai-mrcnn-268",
        HENTAI_SHA256,
    )
    .unwrap();
    assert_eq!(detection.regions.len(), 2);
    assert_eq!(detection.regions[0].mask, "p01-0.png");
    assert_eq!(detection.regions[1].mask, "p01-1.png");
    let written: koma_desktop::restore::Detection =
        serde_json::from_str(&fs::read_to_string(&output).unwrap()).unwrap();
    assert_eq!(written, detection);
    assert_eq!(written.regions[0].class, "mosaic");
    assert_eq!(written.regions[0].bounds.width, 30);
    assert_eq!(
        image::image_dimensions(output.with_file_name("p01-0.png")).unwrap(),
        (30, 40)
    );
    assert_eq!(
        image::image_dimensions(output.with_file_name("p01-1.png")).unwrap(),
        (100, 80)
    );
    assert!(
        !output.with_file_name("p01-2.png").exists(),
        "a stale mask stayed"
    );
    let mut names: Vec<_> = fs::read_dir(output.parent().unwrap())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert_eq!(names, ["p01-0.png", "p01-1.png", "p01.json"]);
}

#[test]
fn a_page_with_nothing_found_publishes_an_empty_list() {
    use koma_desktop::restore::detect::publish_detection;
    let work = TempDir::new().unwrap();
    let output = work.path().join("p.json");
    let produced = produced_detection(work.path(), &[]);
    let detection = publish_detection(
        &produced,
        &output,
        (100, 80),
        "hentai-mrcnn-268",
        HENTAI_SHA256,
    )
    .unwrap();
    assert!(detection.regions.is_empty());
    assert!(
        fs::read_to_string(&output)
            .unwrap()
            .contains("\"regions\":[]")
    );
}

#[test]
fn a_malformed_detection_is_refused_and_nothing_is_published() {
    use koma_desktop::restore::detect::publish_detection;
    // A mask that leaves the page, a wrong page size and the wrong revision.
    for (regions, page, revision) in [
        (
            vec![("mosaic", 0.9, [90, 0, 20, 10])],
            (100, 80),
            HENTAI_SHA256,
        ),
        (
            vec![("mosaic", 0.9, [0, 0, 20, 10])],
            (101, 80),
            HENTAI_SHA256,
        ),
        (vec![("mosaic", 0.9, [0, 0, 20, 10])], (100, 80), "ab"),
    ] {
        let work = TempDir::new().unwrap();
        let output = work.path().join("out").join("p.json");
        let produced = produced_detection(work.path(), &regions);
        let error =
            publish_detection(&produced, &output, page, "hentai-mrcnn-268", revision).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
        assert!(!output.exists());
        assert!(!output.with_file_name("p-0.png").exists());
    }
    // A mask whose size differs from its bounds.
    let work = TempDir::new().unwrap();
    let produced = produced_detection(work.path(), &[("mosaic", 0.9, [0, 0, 20, 10])]);
    mask(&work.path().join("koma-1-7-0.png"), 21, 10);
    let output = work.path().join("p.json");
    assert!(
        publish_detection(
            &produced,
            &output,
            (100, 80),
            "hentai-mrcnn-268",
            HENTAI_SHA256
        )
        .is_err()
    );
    assert!(!output.exists());
}

// ---------------------------------------------------------------- deblur

/// A profile with one deblur model listed as `id`, its file and hash.
fn with_deblurrer(manifest: &mut Manifest, id: &str, sha256: &str) {
    let file = format!("{id}.safetensors");
    let profile = &mut manifest.profiles[0];
    profile.models.push(manifest::ModelFile {
        feature: Feature::Deblur,
        artifact: Artifact {
            name: file.clone(),
            url: format!("https://example.invalid/{file}"),
            sha256: sha256.into(),
            size: 100,
        },
        dest: format!("koma_deblur/{file}"),
    });
    profile.deblur.push(manifest::Deblurrer {
        id: id.into(),
        file,
        sha256: sha256.into(),
    });
}

#[test]
fn every_deblur_model_has_a_stable_id_its_official_architecture_and_kind() {
    let found: Vec<_> = DeblurModel::ALL
        .iter()
        .map(|m| (m.id(), m.arch(), m.blur()))
        .collect();
    assert_eq!(
        found,
        vec![
            ("restormer-motion", "restormer", Blur::Motion),
            ("restormer-defocus", "restormer", Blur::Defocus),
            ("nafnet-gopro", "nafnet-local", Blur::Motion),
            ("nafnet-reds", "nafnet-local", Blur::Motion),
        ]
    );
    for model in DeblurModel::ALL {
        assert_eq!(DeblurModel::from_id(model.id()), Some(model));
    }
    assert_eq!(DeblurModel::from_id("nafnet-sidd"), None);
    assert_eq!(DeblurModel::from_id(""), None);
}

#[test]
fn a_shipped_profile_has_at_most_one_motion_and_one_defocus_model_from_koma_s_host() {
    for profile in &manifest::embedded().profiles {
        let mut kinds = Vec::new();
        for deblurrer in &profile.deblur {
            let model = DeblurModel::from_id(&deblurrer.id).expect("a model Koma knows");
            assert!(
                !kinds.contains(&model.blur()),
                "{}: two {:?} models",
                profile.id,
                model.blur()
            );
            kinds.push(model.blur());
            assert_eq!(deblurrer.file, format!("{}.safetensors", deblurrer.id));
            let files: Vec<_> = profile
                .models_for(&[Feature::Deblur])
                .filter(|m| m.dest == format!("koma_deblur/{}", deblurrer.file))
                .collect();
            assert_eq!(files.len(), 1, "{}", deblurrer.id);
            assert_eq!(files[0].artifact.sha256, deblurrer.sha256);
            // Setup fetches only from hosts that resume verified downloads.
            assert!(
                !files[0].artifact.url.contains("drive.google"),
                "{}",
                files[0].artifact.url
            );
            assert!(
                !files[0].artifact.url.contains("drive.usercontent"),
                "{}",
                files[0].artifact.url
            );
        }
        assert_eq!(
            profile.features().contains(&Feature::Deblur),
            !profile.deblur.is_empty(),
            "{}",
            profile.id
        );
    }
}

#[test]
fn a_deblurrer_is_accepted_only_with_its_model_file_and_a_known_id() {
    let key = key();
    let sum = "ab".repeat(32);
    let mut listed = sample(5);
    with_deblurrer(&mut listed, "nafnet-gopro", &sum);
    let (bytes, signature) = signed(&listed, &key);
    let accepted =
        manifest::accept(&bytes, &signature, &public(&key), None, "0.4.0-alpha.5").unwrap();
    assert!(accepted.profiles[0].features().contains(&Feature::Deblur));

    let mut unlisted = sample(5);
    with_deblurrer(&mut unlisted, "nafnet-gopro", &sum);
    unlisted.profiles[0].deblur[0].sha256 = "0".repeat(64);
    let (bytes, signature) = signed(&unlisted, &key);
    assert!(matches!(
        manifest::accept(&bytes, &signature, &public(&key), None, "0.4.0-alpha.5"),
        Err(Refusal::Malformed(_))
    ));

    let mut unknown = sample(5);
    with_deblurrer(&mut unknown, "nafnet-sidd", &sum);
    let (bytes, signature) = signed(&unknown, &key);
    assert!(matches!(
        manifest::accept(&bytes, &signature, &public(&key), None, "0.4.0-alpha.5"),
        Err(Refusal::Malformed(_))
    ));
}

#[test]
fn the_deblur_graph_runs_the_pinned_file_and_saves_in_the_page_s_own_mode() {
    let deblurrer = manifest::Deblurrer {
        id: "restormer-defocus".into(),
        file: "restormer-defocus.safetensors".into(),
        sha256: "cd".repeat(32),
    };
    let graph = graph::deblur(
        &deblurrer,
        DeblurModel::RestormerDefocus,
        "in.png",
        "out.png",
    )
    .unwrap();
    let nodes = graph.as_object().unwrap();
    let find = |class: &str| {
        nodes
            .iter()
            .find(|(_, n)| n["class_type"] == class)
            .map(|(id, n)| (id.clone(), n["inputs"].clone()))
            .unwrap()
    };
    let (load, load_inputs) = find("KomaLoadImage");
    let (deblur, inputs) = find("KomaDeblur");
    let (_, save) = find("KomaSaveImage");
    assert_eq!(nodes.len(), 3);
    assert_eq!(load_inputs["name"], "in.png");
    assert_eq!(inputs["model"], "restormer-defocus.safetensors");
    assert_eq!(inputs["model_id"], "restormer-defocus");
    assert_eq!(inputs["arch"], "restormer");
    assert_eq!(inputs["sha256"], "cd".repeat(32));
    assert_eq!(inputs["image"], serde_json::json!([load.clone(), 0]));
    assert_eq!(save["images"], serde_json::json!([deblur, 0]));
    assert_eq!(save["mode"], serde_json::json!([load, 1]));
    assert_eq!(save["name"], "out.png");
    assert!(graph::required_nodes().contains(&"KomaDeblur".to_owned()));
}
