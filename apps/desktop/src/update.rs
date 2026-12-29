use koma_domain::maintenance::{self, Release, ReleaseFile};
use sha2::{Digest, Sha256};
use std::{
    ffi::OsString,
    fs::{self, File},
    io::{self, ErrorKind, Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, RecvTimeoutError},
    },
    thread,
    time::{Duration, Instant},
};
use tempfile::NamedTempFile;
use ureq::Agent;

#[cfg(target_os = "macos")]
#[path = "update/macos.rs"]
mod system;
#[cfg(windows)]
#[path = "update/windows.rs"]
mod system;

pub use system::Installed;

pub const RELEASES: &str = "https://github.com/Althenia/Koma/releases";
pub const STOPPED: &str = "Stopped.";
pub const FINISH: &str = "--finish-update";
const UPDATED: &str = "--updated";
const FAILED: &str = "--update-failed";
const STAGE: &str = ".Koma-update";
const MARK: &str = "started";

const LIST_LIMIT: usize = 8 * 1024 * 1024;
const PIECE: usize = 64 * 1024;
const SILENCE: Duration = Duration::from_secs(30);
const TICK: Duration = Duration::from_millis(100);

const UNREACHED: &str = "Koma couldn't reach GitHub. Check your connection and try again.";
const BROKEN: &str = "The connection to GitHub broke off. Try again.";
const NO_ACCESS: &str = "Koma may not change the folder it's in. Install the new version by hand.";
const DIFFERENT: &str = "The download doesn't match the release on GitHub, so Koma didn't use it.";
const DAMAGED: &str = "The downloaded app isn't an intact copy of Koma, so it wasn't used.";
const WRONG_VERSION: &str =
    "The downloaded app has another version than the release, so it wasn't used.";
const NOT_NEWER: &str = "This release isn't newer than your Koma, so it wasn't used.";
const NO_ROOM: &str = "There isn't enough free space for the update.";
const NOT_SAVED: &str = "Koma couldn't save the update. Check free space and folder access.";

pub type Outcome<T> = Result<T, &'static str>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitHub {
    api: String,
}

impl Default for GitHub {
    fn default() -> Self {
        Self::at("https://api.github.com/repos/Althenia/Koma")
    }
}

fn agent(https: bool) -> Agent {
    let config = Agent::config_builder()
        .max_redirects(5)
        .https_only(https)
        .http_status_as_error(false)
        .proxy(None)
        .user_agent(if cfg!(target_os = "macos") {
            "Koma-macOS"
        } else {
            "Koma-Windows"
        })
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_recv_response(Some(Duration::from_secs(20)))
        .timeout_recv_body(Some(Duration::from_secs(30 * 60)))
        .tls_config(koma_provider::connection::tls())
        .build();
    Agent::new_with_config(config)
}

fn receive(
    agent: &Agent,
    url: &str,
    accept: &str,
    mut give: impl FnMut(Vec<u8>) -> bool,
) -> Outcome<()> {
    let response = agent
        .get(url)
        .header("Accept", accept)
        .call()
        .map_err(|_| UNREACHED)?;
    let used_up = response
        .headers()
        .get("x-ratelimit-remaining")
        .is_some_and(|left| left.as_bytes() == b"0");
    match response.status().as_u16() {
        200 => {}
        404 => return Err("GitHub doesn't show Koma's releases right now."),
        403 if !used_up => return Err("GitHub declined the request. Try again later."),
        403 | 429 => {
            return Err(
                "GitHub allows only so many requests an hour from one connection. Try again in an hour.",
            );
        }
        _ => return Err("GitHub has a problem right now. Try again later."),
    }
    let mut body = response.into_body().into_reader();
    loop {
        let mut piece = vec![0; PIECE];
        let read = body.read(&mut piece).map_err(|_| BROKEN)?;
        piece.truncate(read);
        if read == 0 || !give(piece) {
            return Ok(());
        }
    }
}

impl GitHub {
    pub fn at(api: impl Into<String>) -> Self {
        Self { api: api.into() }
    }

    #[cfg(debug_assertions)]
    pub fn chosen(mut arguments: Vec<OsString>) -> Outcome<(Self, Vec<OsString>)> {
        let address = crate::stand_in::take(
            &mut arguments,
            "--releases",
            "--releases takes only an http address on 127.0.0.1 or localhost.",
        )?;
        Ok((address.map(Self::at).unwrap_or_default(), arguments))
    }

    #[cfg(not(debug_assertions))]
    pub fn chosen(arguments: Vec<OsString>) -> Outcome<(Self, Vec<OsString>)> {
        Ok((Self::default(), arguments))
    }

    fn fetch(
        &self,
        path: &str,
        accept: &'static str,
        stop: &AtomicBool,
        mut take: impl FnMut(&[u8]) -> Outcome<()>,
    ) -> Outcome<()> {
        let agent = agent(self.api.starts_with("https://"));
        let url = format!("{}/{path}", self.api);
        let (send, pieces) = mpsc::sync_channel::<Outcome<Vec<u8>>>(4);
        thread::spawn(move || {
            let result = receive(&agent, &url, accept, |piece| send.send(Ok(piece)).is_ok());
            if let Err(reason) = result {
                let _ = send.send(Err(reason));
            }
        });
        let mut heard = Instant::now();
        loop {
            if stop.load(Ordering::Relaxed) {
                return Err(STOPPED);
            }
            match pieces.recv_timeout(TICK) {
                Ok(piece) => {
                    heard = Instant::now();
                    take(&piece?)?;
                }
                Err(RecvTimeoutError::Disconnected) => return Ok(()),
                Err(RecvTimeoutError::Timeout) if heard.elapsed() < SILENCE => {}
                Err(RecvTimeoutError::Timeout) => return Err(BROKEN),
            }
        }
    }

    pub fn on_start(self, preferences: &maintenance::Preferences) -> Option<Self> {
        preferences.automatic.then_some(self)
    }

    pub fn newest(&self, installed: &str, program: &Path) -> Outcome<Option<Release>> {
        let mut list = Vec::new();
        self.fetch(
            "releases?per_page=30",
            "application/vnd.github+json",
            &AtomicBool::new(false),
            |piece| {
                list.extend_from_slice(piece);
                if list.len() > LIST_LIMIT {
                    return Err("GitHub returned an unrecognized release list.");
                }
                Ok(())
            },
        )?;
        Release::newest(installed, &list, |version| {
            system::file_name(program, version)
        })
    }

    fn download(
        &self,
        file: &ReleaseFile,
        folder: &Path,
        stop: &AtomicBool,
        progress: impl Fn(u64),
    ) -> Outcome<PathBuf> {
        let path = folder.join(&file.name);
        if fs::metadata(&path).is_ok_and(|found| found.len() == file.size)
            && File::open(&path)
                .and_then(digest)
                .is_ok_and(|found| found == file.sha256)
        {
            progress(file.size);
            return Ok(path);
        }
        empty(folder);
        fs::create_dir_all(folder).map_err(unsaved)?;
        let mut part = NamedTempFile::new_in(folder).map_err(unsaved)?;
        let mut hash = Sha256::new();
        let mut done = 0;
        self.fetch(
            &format!("releases/assets/{}", file.id),
            "application/octet-stream",
            stop,
            |piece| {
                done += piece.len() as u64;
                if done > file.size {
                    return Err(DIFFERENT);
                }
                hash.update(piece);
                part.write_all(piece).map_err(unsaved)?;
                progress(done);
                Ok(())
            },
        )?;
        if done != file.size || hex(&hash.finalize()[..]) != file.sha256 {
            return Err(DIFFERENT);
        }
        part.persist(&path)
            .map_err(|failure| unsaved(failure.error))?;
        Ok(path)
    }
}

fn unsaved(error: io::Error) -> &'static str {
    match error.kind() {
        ErrorKind::StorageFull | ErrorKind::QuotaExceeded => NO_ROOM,
        _ => NOT_SAVED,
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn digest(mut file: File) -> io::Result<String> {
    let mut hash = Sha256::new();
    let mut piece = vec![0; PIECE];
    loop {
        let read = file.read(&mut piece)?;
        if read == 0 {
            return Ok(hex(&hash.finalize()[..]));
        }
        hash.update(&piece[..read]);
    }
}

fn empty(folder: &Path) {
    if !fs::symlink_metadata(folder).is_ok_and(|found| found.is_dir()) {
        return;
    }
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let _ = if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            fs::remove_dir_all(entry.path())
        } else {
            fs::remove_file(entry.path())
        };
    }
    let _ = fs::remove_dir(folder);
}

pub fn check_place(program: &Path) -> Outcome<()> {
    Installed::at(program)?.check_access()
}

pub fn prepare(
    github: &GitHub,
    program: &Path,
    version: &str,
    release: &Release,
    downloads: &Path,
    stop: &AtomicBool,
    progress: impl Fn(u64),
) -> Outcome<()> {
    if !release.newer_than(version) {
        return Err(NOT_NEWER);
    }
    let installed = Installed::at(program)?;
    installed.check_access()?;
    let file = github.download(&release.file, downloads, stop, progress)?;
    let stage = installed.stage();
    empty(&stage);
    fs::create_dir(&stage).map_err(unsaved)?;
    let result = installed.unpack(&file, &release.version);
    if result.is_err() {
        empty(downloads);
    }
    let result = result.and_then(|()| {
        if stop.load(Ordering::Relaxed) {
            Err(STOPPED)
        } else {
            Ok(())
        }
    });
    if result.is_err() {
        empty(&stage);
    }
    result
}

pub fn discard(program: &Path) {
    if let Ok(installed) = Installed::at(program) {
        empty(&installed.stage());
    }
}

pub fn hand_over(program: &Path) -> Outcome<()> {
    let start = || -> io::Result<()> {
        let installed = Installed::at(program).map_err(io::Error::other)?;
        let mut command = Command::new(installed.helper(program)?);
        command
            .arg(FINISH)
            .arg(program)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        system::detach(&mut command);
        let mut helper = command.spawn()?;
        std::mem::forget(helper.stdin.take());
        Ok(())
    };
    start().map_err(|_| "Koma couldn't start the update. This version keeps working.")
}

pub fn take_over(program: &Path) {
    let _ = io::copy(&mut io::stdin(), &mut io::sink());
    let Ok(installed) = Installed::at(program) else {
        return;
    };
    if let Some(running) = finish(&installed, system::start) {
        system::leave(running);
    }
}

pub fn finish(
    installed: &Installed,
    start: impl Fn(&Installed, &[OsString]) -> io::Result<Child>,
) -> Option<Child> {
    let stage = installed.stage();
    let mark = stage.join(MARK);
    let _ = fs::remove_file(&mark);
    if installed.replace().is_ok() {
        let arguments = [UPDATED.into(), mark.clone().into_os_string()];
        if let Ok(mut running) = start(installed, &arguments)
            && has_started(&mut running, &mark)
        {
            empty(&stage);
            return Some(running);
        }
        if installed.restore().is_err() {
            return None;
        }
    }
    empty(&stage);
    let _ = start(installed, &[FAILED.into()]);
    None
}

fn has_started(running: &mut Child, mark: &Path) -> bool {
    loop {
        let ended = !matches!(running.try_wait(), Ok(None));
        if mark.exists() {
            return true;
        }
        if ended {
            return false;
        }
        thread::sleep(TICK);
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Arrival {
    Ordinary,
    Updated(PathBuf),
    Failed,
}

impl Arrival {
    pub fn read(arguments: impl IntoIterator<Item = OsString>) -> (Self, Vec<OsString>) {
        let arguments: Vec<_> = arguments.into_iter().collect();
        match arguments.as_slice() {
            [flag] if flag == FAILED => (Self::Failed, vec![]),
            [flag, mark] if flag == UPDATED => {
                let mark = PathBuf::from(mark);
                if mark.ends_with(Path::new(STAGE).join(MARK)) {
                    (Self::Updated(mark), vec![])
                } else {
                    (Self::Ordinary, arguments)
                }
            }
            _ => (Self::Ordinary, arguments),
        }
    }

    pub fn message(&self, version: &str) -> String {
        match self {
            Self::Ordinary => String::new(),
            Self::Updated(_) => format!("Koma {version} is installed."),
            Self::Failed => {
                format!("The new version didn't start, so Koma {version} is back.")
            }
        }
    }

    pub fn settle(&self, program: &Path, downloads: &Path) {
        match self {
            Self::Ordinary => discard(program),
            Self::Updated(mark) => {
                let _ = File::create_new(mark);
                empty(downloads);
            }
            Self::Failed => empty(downloads),
        }
    }
}
