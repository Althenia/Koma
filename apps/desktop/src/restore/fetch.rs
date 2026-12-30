//! Resumable, verified downloads.
//!
//! A download writes `<sha256>.part` and continues it with an HTTP range request after a
//! pause, a lost connection or a restart of Koma. The finished file must have the listed
//! size and SHA-256; anything else is deleted and fetched once more before the download
//! fails.

use super::manifest::Artifact;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Duration,
};
use ureq::Agent;

const PIECE: usize = 256 * 1024;
const ATTEMPTS: u32 = 4;

/// Shared switches and counters for one provisioning run.
#[derive(Default, Debug)]
pub struct Control {
    paused: AtomicBool,
    cancelled: AtomicBool,
    /// Bytes on disk across the run's downloads, including resumed parts.
    pub done: AtomicU64,
}

impl Control {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }
    pub fn pause(&self) {
        self.paused.store(true, Ordering::SeqCst);
    }
    pub fn resume(&self) {
        self.paused.store(false, Ordering::SeqCst);
    }
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
    }
    pub fn is_paused(&self) -> bool {
        self.paused.load(Ordering::SeqCst)
    }
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }
    fn halted(&self) -> Option<Halt> {
        if self.is_cancelled() {
            Some(Halt::Cancelled)
        } else if self.is_paused() {
            Some(Halt::Paused)
        } else {
            None
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Halt {
    Paused,
    Cancelled,
    /// Connection problems that outlasted the retries; the part file is kept.
    Network(String),
    /// The server's file doesn't match the manifest twice in a row.
    Mismatch,
    /// The download folder can't be written.
    Disk(String),
}

impl std::fmt::Display for Halt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Paused => f.write_str("paused"),
            Self::Cancelled => f.write_str("stopped"),
            Self::Network(why) => write!(f, "network: {why}"),
            Self::Mismatch => f.write_str("sha256 mismatch"),
            Self::Disk(why) => write!(f, "disk: {why}"),
        }
    }
}

pub fn agent(https_only: bool) -> Agent {
    let config = Agent::config_builder()
        .max_redirects(10)
        .https_only(https_only)
        .http_status_as_error(false)
        .user_agent(format!("Koma/{} runtime", env!("CARGO_PKG_VERSION")))
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_recv_response(Some(Duration::from_secs(60)))
        .timeout_recv_body(None)
        .timeout_per_call(None)
        .tls_config(koma_provider::connection::tls())
        .build();
    Agent::new_with_config(config)
}

/// SHA-256 of a file as lowercase hex.
pub fn sha256_file(path: &Path) -> io::Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0; 1 << 20];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hex(&hasher.finalize()))
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Whether `path` holds exactly `artifact`.
pub fn intact(path: &Path, artifact: &Artifact) -> bool {
    fs::metadata(path).is_ok_and(|m| m.len() == artifact.size)
        && sha256_file(path).is_ok_and(|sum| sum == artifact.sha256)
}

/// Downloads `artifact` to `target` through `part`, resuming what `part` already holds.
/// `url` overrides the artifact's address (tests and mirrors).
pub fn fetch(
    agent: &Agent,
    artifact: &Artifact,
    url: &str,
    part: &Path,
    target: &Path,
    control: &Control,
) -> Result<(), Halt> {
    if intact(target, artifact) {
        control.done.fetch_add(artifact.size, Ordering::SeqCst);
        return Ok(());
    }
    let _ = fs::remove_file(target);
    for folder in [part.parent(), target.parent()].into_iter().flatten() {
        fs::create_dir_all(folder).map_err(|e| Halt::Disk(e.to_string()))?;
    }
    let mut mismatches = 0;
    let mut failures = 0;
    loop {
        if let Some(halt) = control.halted() {
            return Err(halt);
        }
        match attempt(agent, artifact, url, part, control) {
            Ok(()) => {
                fs::rename(part, target).map_err(|e| Halt::Disk(e.to_string()))?;
                return Ok(());
            }
            Err(Attempt::Halted(halt)) => return Err(halt),
            Err(Attempt::Mismatch) => {
                let _ = fs::remove_file(part);
                mismatches += 1;
                if mismatches >= 2 {
                    return Err(Halt::Mismatch);
                }
            }
            Err(Attempt::Disk(why)) => return Err(Halt::Disk(why)),
            Err(Attempt::Network(why)) => {
                failures += 1;
                if failures >= ATTEMPTS {
                    return Err(Halt::Network(why));
                }
                std::thread::sleep(Duration::from_millis(250 * (1 << failures)));
            }
        }
    }
}

enum Attempt {
    Halted(Halt),
    Mismatch,
    Network(String),
    Disk(String),
}

fn attempt(
    agent: &Agent,
    artifact: &Artifact,
    url: &str,
    part: &Path,
    control: &Control,
) -> Result<(), Attempt> {
    let disk = |e: io::Error| Attempt::Disk(e.to_string());
    let mut file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(part)
        .map_err(disk)?;
    let mut have = file.metadata().map_err(disk)?.len();
    if have > artifact.size {
        file.set_len(0).map_err(disk)?;
        have = 0;
    }
    // Rehash what an earlier attempt left so the final digest covers the whole file.
    let mut hasher = Sha256::new();
    if have > 0 {
        file.seek(SeekFrom::Start(0)).map_err(disk)?;
        let mut taken = (&mut file).take(have);
        io::copy(&mut taken, &mut HashWriter(&mut hasher)).map_err(disk)?;
    }
    control.done.fetch_add(have, Ordering::SeqCst);
    let reset = |control: &Control, have: u64| {
        control.done.fetch_sub(have, Ordering::SeqCst);
    };
    if have < artifact.size {
        let mut request = agent.get(url);
        if have > 0 {
            request = request.header(ureq::http::header::RANGE, format!("bytes={have}-"));
        }
        let response = match request.call() {
            Ok(response) => response,
            Err(e) => {
                reset(control, have);
                return Err(Attempt::Network(e.to_string()));
            }
        };
        match response.status().as_u16() {
            206 if have > 0 => {}
            200 => {
                if have > 0 {
                    // The server ignored the range: start over.
                    control.done.fetch_sub(have, Ordering::SeqCst);
                    have = 0;
                    hasher = Sha256::new();
                    file.set_len(0).map_err(disk)?;
                }
            }
            416 => {}
            status => {
                reset(control, have);
                return Err(Attempt::Network(format!("HTTP {status}")));
            }
        }
        file.seek(SeekFrom::Start(have)).map_err(disk)?;
        let mut body = response.into_body().into_reader();
        let mut piece = vec![0; PIECE];
        while have < artifact.size {
            if let Some(halt) = control.halted() {
                file.flush().map_err(disk)?;
                reset(control, have);
                return Err(Attempt::Halted(halt));
            }
            let read = match body.read(&mut piece) {
                Ok(0) => break,
                Ok(read) => read,
                Err(e) => {
                    file.flush().map_err(disk)?;
                    reset(control, have);
                    return Err(Attempt::Network(e.to_string()));
                }
            };
            let read = read.min((artifact.size - have) as usize);
            file.write_all(&piece[..read]).map_err(disk)?;
            hasher.update(&piece[..read]);
            have += read as u64;
            control.done.fetch_add(read as u64, Ordering::SeqCst);
        }
        file.flush().map_err(disk)?;
    }
    file.sync_all().map_err(disk)?;
    if have != artifact.size {
        reset(control, have);
        return Err(Attempt::Network(format!(
            "the server sent {have} of {} bytes",
            artifact.size
        )));
    }
    if hex(&hasher.finalize()) != artifact.sha256 {
        reset(control, have);
        return Err(Attempt::Mismatch);
    }
    Ok(())
}

struct HashWriter<'a>(&'a mut Sha256);

impl Write for HashWriter<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.update(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
