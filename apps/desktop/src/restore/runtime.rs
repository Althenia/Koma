//! One private, headless ComfyUI process on the loopback interface.

use super::{
    process::{Owned, Record},
    store::write_atomic,
};
use serde_json::{Value, json};
use std::{
    ffi::OsString,
    fs::{self, OpenOptions},
    io::{self, Read},
    net::TcpListener,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};
use ureq::Agent;

/// How to start the runtime: program, arguments, a complete environment and folders.
#[derive(Clone, Debug)]
pub struct Launch {
    pub program: PathBuf,
    /// Arguments before the port and token-specific ones.
    pub args: Vec<OsString>,
    pub env: Vec<(OsString, OsString)>,
    pub cwd: PathBuf,
    pub log: PathBuf,
    /// Where the running process is recorded for cleanup after a crash.
    pub record: PathBuf,
    /// The longest wait for the first healthy answer.
    pub ready_within: Duration,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    /// The process could not be started at all.
    Spawn(String),
    /// It exited before answering; the text is the end of its log.
    Exited(String),
    /// It ran but never answered within the wait.
    Unresponsive,
    /// The runtime answered and refused the request.
    Request(String),
    /// No answer arrived: the connection broke or was refused.
    Transport(String),
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Spawn(why) => write!(f, "spawn: {why}"),
            Self::Exited(tail) => write!(f, "exited while starting: {tail}"),
            Self::Unresponsive => f.write_str("unresponsive: no answer within the wait"),
            Self::Request(why) => write!(f, "request: {why}"),
            Self::Transport(why) => write!(f, "transport: {why}"),
        }
    }
}

pub struct Runtime {
    owned: Owned,
    port: u16,
    token: String,
    agent: Agent,
    record: PathBuf,
    log: PathBuf,
}

fn free_port() -> io::Result<u16> {
    Ok(TcpListener::bind(("127.0.0.1", 0))?.local_addr()?.port())
}

pub fn token() -> String {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).expect("the OS random source works");
    super::fetch::hex(&bytes)
}

fn local_agent() -> Agent {
    Agent::config_builder()
        .http_status_as_error(false)
        .proxy(None)
        .timeout_connect(Some(Duration::from_secs(2)))
        .timeout_global(Some(Duration::from_secs(60)))
        .build()
        .into()
}

/// The last `limit` bytes of a log, without the folder paths of this machine.
pub fn log_tail(path: &Path, limit: u64) -> String {
    let Ok(mut file) = fs::File::open(path) else {
        return String::new();
    };
    let length = file.metadata().map(|m| m.len()).unwrap_or(0);
    let mut text = String::new();
    use std::io::Seek;
    let _ = file.seek(io::SeekFrom::Start(length.saturating_sub(limit)));
    let _ = file.read_to_string(&mut text);
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .rev()
        .take(6)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect::<Vec<_>>()
        .join(" | ")
}

impl Runtime {
    pub fn start(launch: &Launch) -> Result<Self, Failure> {
        let token = token();
        let port = free_port().map_err(|e| Failure::Spawn(e.to_string()))?;
        if let Some(folder) = launch.log.parent() {
            fs::create_dir_all(folder).map_err(|e| Failure::Spawn(e.to_string()))?;
        }
        // Keep one earlier log for diagnosis; never grow without bound.
        if fs::metadata(&launch.log).is_ok_and(|m| m.len() > 0) {
            let _ = fs::rename(&launch.log, launch.log.with_extension("previous.log"));
        }
        let log = OpenOptions::new()
            .create(true)
            .truncate(true)
            .write(true)
            .open(&launch.log)
            .map_err(|e| Failure::Spawn(e.to_string()))?;
        let mut command = Command::new(&launch.program);
        command
            .args(&launch.args)
            .arg("--port")
            .arg(port.to_string())
            .current_dir(&launch.cwd)
            .env_clear()
            .envs(launch.env.iter().map(|(k, v)| (k, v)))
            .env("KOMA_RUNTIME_TOKEN", &token)
            .env("KOMA_PARENT_PID", std::process::id().to_string())
            .stdin(Stdio::null())
            .stdout(log.try_clone().map_err(|e| Failure::Spawn(e.to_string()))?)
            .stderr(log);
        let owned = Owned::spawn(command).map_err(|e| Failure::Spawn(e.to_string()))?;
        let record = Record {
            pid: owned.id(),
            program: launch.program.clone(),
            port,
        };
        let _ = write_atomic(
            &launch.record,
            serde_json::to_vec(&record).unwrap_or_default().as_slice(),
        );
        let mut runtime = Self {
            owned,
            port,
            token,
            agent: local_agent(),
            record: launch.record.clone(),
            log: launch.log.clone(),
        };
        let deadline = Instant::now() + launch.ready_within;
        loop {
            if !runtime.owned.running() {
                let tail = log_tail(&runtime.log, 4096);
                runtime.stop();
                return Err(Failure::Exited(tail));
            }
            if runtime.healthy() {
                return Ok(runtime);
            }
            if Instant::now() > deadline {
                runtime.stop();
                return Err(Failure::Unresponsive);
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn pid(&self) -> u32 {
        self.owned.id()
    }

    pub fn running(&mut self) -> bool {
        self.owned.running()
    }

    fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.port)
    }

    pub fn get(&self, path: &str) -> Result<Value, Failure> {
        let response = self
            .agent
            .get(&self.url(path))
            .header(
                ureq::http::header::AUTHORIZATION,
                &format!("Bearer {}", self.token),
            )
            .call()
            .map_err(|e| Failure::Transport(e.to_string()))?;
        let status = response.status().as_u16();
        let body = response
            .into_body()
            .read_to_string()
            .map_err(|e| Failure::Transport(e.to_string()))?;
        if status != 200 {
            return Err(Failure::Request(format!("HTTP {status}")));
        }
        serde_json::from_str(&body).map_err(|e| Failure::Request(e.to_string()))
    }

    pub fn post(&self, path: &str, body: &Value) -> Result<Value, Failure> {
        let response = self
            .agent
            .post(&self.url(path))
            .header(
                ureq::http::header::AUTHORIZATION,
                &format!("Bearer {}", self.token),
            )
            .header(ureq::http::header::CONTENT_TYPE, "application/json")
            .send(body.to_string())
            .map_err(|e| Failure::Transport(e.to_string()))?;
        let status = response.status().as_u16();
        let text = response
            .into_body()
            .read_to_string()
            .map_err(|e| Failure::Transport(e.to_string()))?;
        if status != 200 {
            let detail = serde_json::from_str::<Value>(&text)
                .ok()
                .map(|v| describe_error(&v))
                .unwrap_or_else(|| format!("HTTP {status}"));
            return Err(Failure::Request(detail));
        }
        Ok(serde_json::from_str(&text).unwrap_or(Value::Null))
    }

    /// Answers with the token and reports the expected device.
    pub fn healthy(&self) -> bool {
        self.get("/system_stats")
            .is_ok_and(|v| v.get("system").is_some())
    }

    /// The device memory ComfyUI reports: (total, free) bytes of its first device.
    pub fn memory(&self) -> Option<(u64, u64)> {
        let stats = self.get("/system_stats").ok()?;
        let device = stats.get("devices")?.get(0)?;
        Some((
            device.get("vram_total")?.as_u64()?,
            device.get("vram_free")?.as_u64()?,
        ))
    }

    pub fn queue(&self, prompt: &Value) -> Result<String, Failure> {
        let answer = self.post("/prompt", &json!({ "prompt": prompt, "client_id": "koma" }))?;
        answer
            .get("prompt_id")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| Failure::Request(describe_error(&answer)))
    }

    pub fn history(&self, prompt_id: &str) -> Result<Option<Value>, Failure> {
        let history = self.get(&format!("/history/{prompt_id}"))?;
        Ok(history.get(prompt_id).cloned())
    }

    /// Sampler or tile progress of the running prompt: (value, max).
    pub fn progress(&self, prompt_id: &str) -> Option<(u64, u64)> {
        let progress = self.get("/koma/progress").ok()?;
        if progress.get("prompt_id")?.as_str()? != prompt_id {
            return None;
        }
        Some((
            progress.get("value")?.as_u64()?,
            progress.get("max")?.as_u64()?,
        ))
    }

    /// Stops the running prompt and drops `prompt_id` from the queue.
    pub fn cancel(&self, prompt_id: &str) {
        let _ = self.post("/queue", &json!({ "delete": [prompt_id] }));
        let _ = self.post("/interrupt", &json!({}));
    }

    /// Unloads models and returns cached device memory to the system.
    pub fn free(&self) -> Result<(), Failure> {
        self.post(
            "/free",
            &json!({ "unload_models": true, "free_memory": true }),
        )
        .map(|_| ())
    }

    pub fn stop(&mut self) {
        self.owned.stop(Duration::from_secs(5));
        let _ = fs::remove_file(&self.record);
    }
}

impl Drop for Runtime {
    fn drop(&mut self) {
        if self.owned.running() {
            self.stop();
        } else {
            let _ = fs::remove_file(&self.record);
        }
    }
}

/// ComfyUI's error body as one sentence without file paths.
pub fn describe_error(value: &Value) -> String {
    if let Some(error) = value.get("error") {
        let message = error
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("error");
        let details = error.get("details").and_then(Value::as_str).unwrap_or("");
        let mut text = format!("{message} {details}").trim().to_owned();
        if let Some(nodes) = value.get("node_errors").and_then(Value::as_object) {
            for (node, entry) in nodes {
                for error in entry
                    .get("errors")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                {
                    let detail = error.get("details").and_then(Value::as_str).unwrap_or("");
                    text.push_str(&format!("; node {node}: {detail}"));
                }
            }
        }
        return text;
    }
    value.to_string().chars().take(300).collect()
}

/// The exception message of a failed prompt from its history entry.
pub fn execution_error(entry: &Value) -> Option<String> {
    let status = entry.get("status")?;
    if status.get("status_str")?.as_str()? != "error" {
        return None;
    }
    let messages = status.get("messages")?.as_array()?;
    messages
        .iter()
        .rev()
        .find(|m| m.get(0).and_then(Value::as_str) == Some("execution_error"))
        .and_then(|m| m.get(1))
        .map(|detail| {
            let kind = detail
                .get("exception_type")
                .and_then(Value::as_str)
                .unwrap_or("error");
            let message = detail
                .get("exception_message")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            format!("{kind}: {message}")
        })
        .or_else(|| Some("execution_error without details".to_owned()))
}

/// Whether an execution error means the device ran out of memory.
pub fn out_of_memory(message: &str) -> bool {
    // "CUDA out of memory", "MPS backend out of memory", "OutOfMemoryError".
    let letters: String = message.chars().filter(char::is_ascii_alphabetic).collect();
    letters.to_ascii_lowercase().contains("outofmemory")
}
