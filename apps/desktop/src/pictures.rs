use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::PathBuf,
    sync::{Mutex, MutexGuard},
    time::SystemTime,
};

const KIND: &str = "picture";

#[derive(Default)]
struct State {
    limit: u64,
    size: Option<u64>,
    uses: u64,
    recent: HashMap<PathBuf, u64>,
}

impl State {
    fn touch(&mut self, path: PathBuf) {
        self.uses += 1;
        self.recent.insert(path, self.uses);
    }
}

pub struct Pictures {
    folder: PathBuf,
    state: Mutex<State>,
}

struct Saved {
    path: PathBuf,
    size: u64,
    used: SystemTime,
}

impl Pictures {
    pub fn new(folder: PathBuf) -> Self {
        Self {
            folder,
            state: Mutex::new(State::default()),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn path(&self, address: &str) -> PathBuf {
        let name: String = Sha256::digest(address.as_bytes())
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        self.folder.join(name).with_extension(KIND)
    }

    fn saved(&self) -> Vec<Saved> {
        let Ok(entries) = fs::read_dir(&self.folder) else {
            return Vec::new();
        };
        entries
            .flatten()
            .filter_map(|entry| {
                let path = entry.path();
                let meta = entry.metadata().ok()?;
                (meta.is_file() && path.extension().is_some_and(|ext| ext == KIND)).then(|| Saved {
                    path,
                    size: meta.len(),
                    used: meta.modified().unwrap_or(SystemTime::UNIX_EPOCH),
                })
            })
            .collect()
    }

    fn measured(&self, state: &mut State) -> u64 {
        *state
            .size
            .get_or_insert_with(|| self.saved().iter().map(|picture| picture.size).sum())
    }

    fn trim(&self, state: &mut State, most: u64) {
        let mut saved = self.saved();
        // Directory order is not recency: several files can share a timestamp.
        // Untouched files from earlier sessions sort first, by their disk time.
        saved
            .sort_by_cached_key(|picture| (state.recent.get(&picture.path).copied(), picture.used));
        let mut size: u64 = saved.iter().map(|picture| picture.size).sum();
        for picture in saved {
            if size <= most {
                break;
            }
            if fs::remove_file(&picture.path).is_ok() {
                state.recent.remove(&picture.path);
                size -= picture.size;
            }
        }
        state.size = Some(size);
    }

    pub fn size(&self) -> u64 {
        self.measured(&mut self.state())
    }

    pub fn set_limit(&self, limit: u64) {
        let mut state = self.state();
        state.limit = limit;
        if self.measured(&mut state) > limit {
            self.trim(&mut state, limit);
        }
    }

    pub fn load(&self, address: &str) -> Option<Vec<u8>> {
        let path = self.path(address);
        let bytes = fs::read(&path).ok()?;
        if let Ok(file) = OpenOptions::new().write(true).open(&path) {
            let _ = file.set_modified(SystemTime::now());
        }
        self.state().touch(path);
        Some(bytes)
    }

    pub fn store(&self, address: &str, bytes: &[u8]) -> io::Result<()> {
        let mut state = self.state();
        let length = bytes.len() as u64;
        if length > state.limit {
            return Ok(());
        }
        fs::create_dir_all(&self.folder)?;
        let size = self.measured(&mut state);
        let path = self.path(address);
        let replaced = File::open(&path)
            .and_then(|file| file.metadata())
            .map_or(0, |meta| meta.len());
        let mut file = tempfile::NamedTempFile::new_in(&self.folder)?;
        file.write_all(bytes)?;
        let saved = file.persist(&path).map_err(|e| e.error)?;
        let _ = saved.set_modified(SystemTime::now());
        state.touch(path);
        state.size = Some(size - replaced.min(size) + length);
        if state.size > Some(state.limit) {
            let most = state.limit / 10 * 9;
            self.trim(&mut state, most.max(length));
        }
        Ok(())
    }

    pub fn forget(&self, address: &str) {
        let mut state = self.state();
        let path = self.path(address);
        if fs::remove_file(&path).is_ok() {
            state.recent.remove(&path);
            state.size = None;
        }
    }

    pub fn empty(&self) {
        self.trim(&mut self.state(), 0);
    }
}

pub fn size_text(bytes: u64) -> String {
    let (unit, name) = match bytes {
        0..1_000_000 => (1_000, "KB"),
        1_000_000..1_000_000_000 => (1_000_000, "MB"),
        1_000_000_000..1_000_000_000_000 => (1_000_000_000, "GB"),
        _ => (1_000_000_000_000, "TB"),
    };
    let tenths = bytes / (unit / 10);
    if unit < 1_000_000_000 || tenths >= 100 || tenths.is_multiple_of(10) {
        format!("{} {name}", tenths / 10)
    } else {
        format!("{}.{} {name}", tenths / 10, tenths % 10)
    }
}
