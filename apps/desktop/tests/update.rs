#![cfg(target_os = "macos")]

use koma_desktop::update::{self, Arrival, GitHub, Installed, STOPPED, check_place, prepare};
use koma_domain::maintenance::Release;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    ffi::OsString,
    fs,
    io::{self, BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use tempfile::TempDir;

const OLD: &str = "0.4.0-alpha.1";
const NEW: &str = "0.4.0-alpha.2";
const STARTS: &str = "[ \"$1\" = --updated ] && : > \"$2\"\nexit 0";
const CRASHES: &str = "exit 1";

#[derive(Clone)]
enum Reply {
    Whole(u16, Vec<u8>),
    Moved(String),
    LimitUsed,
    Stalls(Vec<u8>),
}

type Replies = Arc<Mutex<HashMap<String, Reply>>>;

struct Server {
    address: String,
    replies: Replies,
    asked: Arc<Mutex<Vec<String>>>,
}

fn answer(mut stream: TcpStream, replies: &Replies, asked: &Mutex<Vec<String>>) -> io::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut first = String::new();
    reader.read_line(&mut first)?;
    let path = first.split(' ').nth(1).unwrap_or_default().to_owned();
    let mut line = String::new();
    while reader.read_line(&mut line)? > 2 {
        assert!(!line.to_lowercase().starts_with("authorization"));
        line.clear();
    }
    asked.lock().unwrap().push(path.clone());
    let reply = replies.lock().unwrap().get(&path).cloned();
    let mut send = |status: u16, more: &str, length: usize, body: &[u8]| {
        write!(
            stream,
            "HTTP/1.1 {status} Status\r\nContent-Length: {length}\r\nConnection: close\r\n{more}\r\n"
        )?;
        stream.write_all(body)
    };
    match reply.unwrap_or(Reply::Whole(404, vec![])) {
        Reply::Whole(status, body) => send(status, "", body.len(), &body),
        Reply::Moved(to) => send(302, &format!("Location: {to}\r\n"), 0, &[]),
        Reply::LimitUsed => send(403, "x-ratelimit-remaining: 0\r\n", 0, &[]),
        Reply::Stalls(body) => {
            send(200, "", body.len(), &body[..body.len() / 2])?;
            reader.read(&mut [0; 1]).map(drop)
        }
    }
}

impl Server {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let server = Self {
            address: format!("http://{}", listener.local_addr().unwrap()),
            replies: Arc::default(),
            asked: Arc::default(),
        };
        let (replies, asked) = (server.replies.clone(), server.asked.clone());
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (replies, asked) = (replies.clone(), asked.clone());
                thread::spawn(move || answer(stream, &replies, &asked));
            }
        });
        server
    }

    fn reply(&self, path: &str, reply: Reply) {
        self.replies.lock().unwrap().insert(path.into(), reply);
    }

    fn github(&self) -> GitHub {
        GitHub::at(&self.address)
    }

    fn list(&self, version: &str, file: &[u8]) {
        let digest: String = Sha256::digest(file)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        let list: Value = json!([{
            "tag_name": format!("v{version}"), "draft": false, "prerelease": true,
            "body": "- Faster", "assets": [{
                "id": 5, "name": "Koma-macos-arm64.zip",
                "size": file.len(), "digest": format!("sha256:{digest}")
            }]
        }]);
        self.reply(
            "/releases?per_page=30",
            Reply::Whole(200, list.to_string().into_bytes()),
        );
        self.reply(
            "/releases/assets/5",
            Reply::Moved(format!("{}/stored", self.address)),
        );
        self.reply("/stored", Reply::Whole(200, file.to_vec()));
    }

    fn downloads(&self) -> usize {
        let asked = self.asked.lock().unwrap();
        asked.iter().filter(|path| *path == "/stored").count()
    }
}

fn run(program: &str, arguments: &[&str], paths: &[&Path]) {
    let output = Command::new(program)
        .args(arguments)
        .args(paths)
        .output()
        .unwrap();
    assert!(output.status.success(), "{program}: {output:?}");
}

fn bundle(folder: &Path, identifier: &str, version: &str, ending: &str) -> PathBuf {
    let app = folder.join("Koma.app");
    let programs = app.join("Contents/MacOS");
    fs::create_dir_all(&programs).unwrap();
    let program = programs.join("Koma");
    let script =
        format!("#!/bin/sh\necho \"{version} $1\" >> \"${{0%/*}}/../../../ran.txt\"\n{ending}\n");
    fs::write(&program, script).unwrap();
    fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
    let property = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><plist version=\"1.0\"><dict>\
         <key>CFBundleIdentifier</key><string>{identifier}</string>\
         <key>CFBundleExecutable</key><string>Koma</string>\
         <key>CFBundlePackageType</key><string>APPL</string>\
         <key>CFBundleShortVersionString</key><string>0.4.0</string>\
         <key>KomaVersion</key><string>{version}</string></dict></plist>"
    );
    fs::write(app.join("Contents/Info.plist"), property).unwrap();
    run("/usr/bin/codesign", &["--force", "--sign", "-"], &[&app]);
    app
}

fn packed(app: &Path) -> Vec<u8> {
    let zip = app.with_file_name("packed.zip");
    let options = ["-c", "-k", "--sequesterRsrc", "--keepParent"];
    run("/usr/bin/ditto", &options, &[app, &zip]);
    fs::read(zip).unwrap()
}

fn new_version(identifier: &str, version: &str, ending: &str) -> Vec<u8> {
    let folder = tempfile::tempdir().unwrap();
    packed(&bundle(folder.path(), identifier, version, ending))
}

struct Mac {
    _folder: TempDir,
    applications: PathBuf,
    downloads: PathBuf,
    program: PathBuf,
}

impl Mac {
    fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(folder.path()).unwrap();
        let applications = root.join("Applications");
        let app = bundle(&applications, "com.althenia.koma", OLD, "exit 0");
        Self {
            _folder: folder,
            applications,
            downloads: root.join("updates"),
            program: app.join("Contents/MacOS/Koma"),
        }
    }

    fn offer(&self, server: &Server) -> Release {
        server
            .github()
            .newest(OLD, &self.program)
            .unwrap()
            .expect("a newer version")
    }

    fn prepare(&self, server: &Server, release: &Release) -> Result<(), &'static str> {
        let stop = AtomicBool::new(false);
        prepare(
            &server.github(),
            &self.program,
            OLD,
            release,
            &self.downloads,
            &stop,
            |_| (),
        )
    }

    fn holds(&self, version: &str) -> bool {
        let info = self.applications.join("Koma.app/Contents/Info.plist");
        fs::read_to_string(info).unwrap().contains(version)
    }

    fn left(&self) -> Vec<OsString> {
        let mut names: Vec<_> = fs::read_dir(&self.applications)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        names.sort();
        names
    }

    fn finish(&self) -> bool {
        let installed = Installed::at(&self.program).unwrap();
        update::finish(&installed, start).is_some()
    }

    fn ran(&self) -> String {
        fs::read_to_string(self.applications.join("ran.txt")).unwrap()
    }
}

fn start(installed: &Installed, arguments: &[OsString]) -> io::Result<Child> {
    let mut child = Command::new(installed.program())
        .args(arguments)
        .stdin(Stdio::null())
        .spawn()?;
    child.wait()?;
    Ok(child)
}

#[test]
fn a_newer_version_is_installed_and_the_old_one_goes_after_the_start() {
    let (server, mac) = (Server::start(), Mac::new());
    let file = new_version("com.althenia.koma", NEW, STARTS);
    server.list(NEW, &file);
    let release = mac.offer(&server);
    assert_eq!(release.version, NEW);
    assert_eq!(server.downloads(), 0);

    let done = AtomicU64::new(0);
    let stop = AtomicBool::new(false);
    let program = &mac.program;
    prepare(
        &server.github(),
        program,
        OLD,
        &release,
        &mac.downloads,
        &stop,
        |now| {
            assert!(done.swap(now, Ordering::Relaxed) <= now);
        },
    )
    .unwrap();
    assert_eq!(done.load(Ordering::Relaxed), file.len() as u64);
    assert!(mac.holds(OLD));
    assert!(!mac.applications.join("ran.txt").exists());

    assert!(mac.finish());
    assert!(mac.holds(NEW));
    assert_eq!(mac.ran(), format!("{NEW} --updated\n"));
    assert_eq!(mac.left(), ["Koma.app", "ran.txt"]);
}

#[test]
fn a_version_that_does_not_start_gives_the_old_one_back() {
    let (server, mac) = (Server::start(), Mac::new());
    server.list(NEW, &new_version("com.althenia.koma", NEW, CRASHES));
    let release = mac.offer(&server);
    mac.prepare(&server, &release).unwrap();
    assert!(!mac.finish());
    assert!(mac.holds(OLD));
    assert_eq!(
        mac.ran(),
        format!("{NEW} --updated\n{OLD} --update-failed\n")
    );
    assert_eq!(mac.left(), ["Koma.app", "ran.txt"]);
}

#[test]
fn without_a_prepared_version_the_old_one_opens_again() {
    let mac = Mac::new();
    assert!(!mac.finish());
    assert!(mac.holds(OLD));
    assert_eq!(mac.ran(), format!("{OLD} --update-failed\n"));
}

#[test]
fn a_file_that_is_not_the_released_koma_is_refused() {
    let tampered = {
        let folder = tempfile::tempdir().unwrap();
        let app = bundle(folder.path(), "com.althenia.koma", NEW, STARTS);
        let program = app.join("Contents/MacOS/Koma");
        let mut script = fs::read(&program).unwrap();
        script.extend(b"# more\n");
        fs::write(program, script).unwrap();
        packed(&app)
    };
    for (file, reason) in [
        (new_version("com.example.other", NEW, STARTS), "intact"),
        (
            new_version("com.althenia.koma", "0.4.0-alpha.3", STARTS),
            "version",
        ),
        (tampered, "intact"),
    ] {
        let (server, mac) = (Server::start(), Mac::new());
        server.list(NEW, &file);
        let release = mac.offer(&server);
        let error = mac.prepare(&server, &release).unwrap_err();
        assert!(error.contains(reason), "{error}");
        assert!(mac.holds(OLD));
        assert_eq!(mac.left(), ["Koma.app"]);
        assert!(!mac.downloads.exists());
    }
}

#[test]
fn a_changed_or_cut_download_is_refused() {
    let file = new_version("com.althenia.koma", NEW, STARTS);
    let mut changed = file.clone();
    changed[100] ^= 1;
    let mut longer = file.clone();
    longer.push(0);
    for body in [changed, longer, file[..file.len() - 1].to_vec()] {
        let (server, mac) = (Server::start(), Mac::new());
        server.list(NEW, &file);
        server.reply("/stored", Reply::Whole(200, body));
        let release = mac.offer(&server);
        let error = mac.prepare(&server, &release).unwrap_err();
        assert!(error.contains("doesn't match"), "{error}");
        assert_eq!(mac.left(), ["Koma.app"]);
    }
}

#[test]
fn an_older_or_equal_version_is_never_downloaded() {
    let (server, mac) = (Server::start(), Mac::new());
    server.list(NEW, b"file");
    let mut release = mac.offer(&server);
    for version in [OLD, "0.3.0"] {
        release.version = version.into();
        assert!(mac.prepare(&server, &release).is_err());
    }
    assert_eq!(server.downloads(), 0);
    let newest = server.github().newest(NEW, &mac.program).unwrap();
    assert_eq!(newest, None);
}

#[test]
fn stop_ends_a_stalled_download_and_leaves_nothing() {
    let (server, mac) = (Server::start(), Mac::new());
    let file = new_version("com.althenia.koma", NEW, STARTS);
    server.list(NEW, &file);
    server.reply("/stored", Reply::Stalls(file));
    let release = mac.offer(&server);
    let stop = AtomicBool::new(false);
    let (error, waited) = thread::scope(|scope| {
        let work = scope.spawn(|| {
            prepare(
                &server.github(),
                &mac.program,
                OLD,
                &release,
                &mac.downloads,
                &stop,
                |_| (),
            )
        });
        while server.downloads() == 0 {
            thread::sleep(Duration::from_millis(5));
        }
        let pressed = Instant::now();
        stop.store(true, Ordering::Relaxed);
        (work.join().unwrap().unwrap_err(), pressed.elapsed())
    });
    assert_eq!(error, STOPPED);
    assert!(waited < Duration::from_secs(2), "{waited:?}");
    assert_eq!(mac.left(), ["Koma.app"]);
    assert_eq!(fs::read_dir(&mac.downloads).unwrap().count(), 0);
}

#[test]
fn a_checked_download_is_used_again() {
    let (server, mac) = (Server::start(), Mac::new());
    server.list(NEW, &new_version("com.althenia.koma", NEW, STARTS));
    let release = mac.offer(&server);
    mac.prepare(&server, &release).unwrap();
    update::discard(&mac.program);
    assert_eq!(mac.left(), ["Koma.app"]);
    mac.prepare(&server, &release).unwrap();
    assert_eq!(server.downloads(), 1);
}

#[test]
fn a_place_koma_cannot_change_is_named_before_any_download() {
    let (server, mac) = (Server::start(), Mac::new());
    server.list(NEW, b"file");
    let release = mac.offer(&server);
    fs::set_permissions(&mac.applications, fs::Permissions::from_mode(0o555)).unwrap();
    let error = check_place(&mac.program).unwrap_err();
    let refused = mac.prepare(&server, &release).unwrap_err();
    fs::set_permissions(&mac.applications, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(error.contains("may not change"), "{error}");
    assert_eq!(refused, error);
    assert_eq!(server.downloads(), 0);
    assert_eq!(check_place(&mac.program), Ok(()));
    assert!(check_place(&std::env::current_exe().unwrap()).is_err());
}

#[test]
fn koma_on_its_disk_image_says_to_copy_it_first() {
    let mac = Mac::new();
    let root = mac.applications.parent().unwrap();
    let (image, mount) = (root.join("Koma.dmg"), root.join("mount"));
    fs::create_dir(&mount).unwrap();
    let create = ["create", "-quiet", "-format", "UDZO", "-srcfolder"];
    run("/usr/bin/hdiutil", &create, &[&mac.applications, &image]);
    let attach = ["attach", "-quiet", "-nobrowse", "-readonly", "-mountpoint"];
    run("/usr/bin/hdiutil", &attach, &[&mount, &image]);
    let result = check_place(&mount.join("Koma.app/Contents/MacOS/Koma"));
    run("/usr/bin/hdiutil", &["detach", "-quiet"], &[&mount]);
    let error = result.unwrap_err();
    assert!(error.contains("disk image"), "{error}");
}

#[test]
fn each_failed_check_says_what_happened() {
    let (server, mac) = (Server::start(), Mac::new());
    let path = "/releases?per_page=30";
    for (reply, words) in [
        (Reply::Whole(404, vec![]), "doesn't show"),
        (Reply::Whole(403, vec![]), "declined"),
        (Reply::LimitUsed, "an hour"),
        (Reply::Whole(429, vec![]), "an hour"),
        (Reply::Whole(500, vec![]), "a problem"),
        (Reply::Whole(200, b"<html>".to_vec()), "unrecognized"),
    ] {
        server.reply(path, reply);
        let error = server.github().newest(OLD, &mac.program).unwrap_err();
        assert!(error.contains(words), "{error}");
    }
    let closed = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", closed.local_addr().unwrap());
    drop(closed);
    let error = GitHub::at(address).newest(OLD, &mac.program).unwrap_err();
    assert!(error.contains("couldn't reach"), "{error}");
}

#[test]
fn the_new_version_reports_its_start_only_to_the_update_folder() {
    let mac = Mac::new();
    let stage = mac.applications.join(".Koma-update");
    fs::create_dir(&stage).unwrap();
    fs::create_dir(&mac.downloads).unwrap();
    let mark = stage.join("started");
    let arguments = |mark: &Path| [OsString::from("--updated"), mark.into()];

    let (arrival, rest) = Arrival::read(arguments(&mark));
    assert!(rest.is_empty());
    assert_eq!(arrival.message(NEW), format!("Koma {NEW} is installed."));
    arrival.settle(&mac.program, &mac.downloads);
    assert!(mark.exists() && !mac.downloads.exists());

    let elsewhere = mac.applications.join("notes.txt");
    let (arrival, rest) = Arrival::read(arguments(&elsewhere));
    assert_eq!(arrival, Arrival::Ordinary);
    assert_eq!(rest, arguments(&elsewhere));
    arrival.settle(&mac.program, &mac.downloads);
    assert_eq!(mac.left(), ["Koma.app"]);

    let (arrival, rest) = Arrival::read([OsString::from("--update-failed")]);
    assert_eq!(arrival, Arrival::Failed);
    assert!(rest.is_empty() && arrival.message(OLD).contains("is back"));
}

#[test]
fn looking_at_start_asks_only_when_it_is_turned_on() {
    let (server, mac) = (Server::start(), Mac::new());
    server.list(NEW, b"file");
    let mut preferences = koma_domain::maintenance::Preferences::default();
    assert!(server.github().on_start(&preferences).is_none());
    assert!(server.asked.lock().unwrap().is_empty());
    preferences.automatic = true;
    let github = server.github().on_start(&preferences).unwrap();
    let release = github.newest(OLD, &mac.program).unwrap().unwrap();
    assert_eq!(release.version, NEW);
    assert_eq!(*server.asked.lock().unwrap(), ["/releases?per_page=30"]);
    preferences.automatic = false;
    assert!(server.github().on_start(&preferences).is_none());
    assert_eq!(server.asked.lock().unwrap().len(), 1);
}

fn given(arguments: &[&str]) -> Vec<OsString> {
    arguments.iter().map(OsString::from).collect()
}

#[test]
fn without_a_chosen_list_koma_asks_github() {
    for arguments in [vec![], given(&["-g", "https://nhentai.net/g/1/"])] {
        assert_eq!(
            GitHub::chosen(arguments.clone()),
            Ok((GitHub::default(), arguments))
        );
    }
}

#[cfg(debug_assertions)]
#[test]
fn a_debug_build_reads_a_release_list_on_this_computer() {
    let (server, mac) = (Server::start(), Mac::new());
    server.list(NEW, b"file");
    let port = server.address.rsplit(':').next().unwrap();
    for host in ["127.0.0.1", "localhost"] {
        let url = format!("http://{host}:{port}/");
        let (github, rest) =
            GitHub::chosen(given(&["--releases", &url, "--update-failed"])).unwrap();
        assert_eq!(rest, given(&["--update-failed"]));
        assert_eq!(github, GitHub::at(format!("http://{host}:{port}")));
    }
    let (github, _) = GitHub::chosen(given(&["--releases", &server.address])).unwrap();
    let release = github.newest(OLD, &mac.program).unwrap().unwrap();
    assert_eq!(release.version, NEW);
}

#[cfg(debug_assertions)]
#[test]
fn a_debug_build_refuses_a_foreign_release_list() {
    for url in [
        "https://example.com/releases",
        "http://example.com:8080",
        "http://127.0.0.1.example.com",
        "http://localhost.example.com:80",
        "http://127.0.0.1@example.com",
        "http://localhost:80@example.com/",
        "http://example.com/127.0.0.1",
        "http://192.168.1.2:8080",
        "http://localhost:",
        "file:///tmp/list",
        "",
    ] {
        let error = GitHub::chosen(given(&["--releases", url])).unwrap_err();
        assert!(error.contains("127.0.0.1 or localhost"), "{url}: {error}");
    }
    assert!(GitHub::chosen(given(&["--releases"])).is_err());
}

#[cfg(not(debug_assertions))]
#[test]
fn a_release_build_does_not_know_the_releases_flag() {
    let arguments = given(&["--releases", "http://127.0.0.1:8080"]);
    let (github, rest) = GitHub::chosen(arguments.clone()).unwrap();
    assert_eq!(github, GitHub::default());
    assert_eq!(rest, arguments);
    let folder = tempfile::tempdir().unwrap();
    let error = koma_desktop::instance::launch(folder.path(), rest)
        .err()
        .expect("an unknown flag");
    assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
    assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 0);
}
