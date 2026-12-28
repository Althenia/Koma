use super::{
    HashMap, Library, Path, PathBuf, RecordType, SNAPSHOT_LIMIT, SUFFIX, Snapshot, SnapshotFolder,
    fs, valid_code,
};
use std::io::Read;
#[cfg(windows)]
mod windows;

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum SyncHealth {
    Unknown,
    Unreported,
    Disconnected,
    Idle,
    Updating,
    Synced,
    Offline,
    Error,
}

impl SyncHealth {
    pub fn description(self) -> &'static str {
        match self {
            Self::Unknown => "Windows did not report sync status. Check the sync app.",
            Self::Unreported => "Cloud folder detected. Windows did not report provider health.",
            Self::Disconnected => "Sync app disconnected. Reconnect it and refresh.",
            Self::Idle => "Windows reports the sync app is idle.",
            Self::Updating => "Windows reports the sync app is updating files.",
            Self::Synced => "Windows reports a full sync.",
            Self::Offline => "Sync app offline. Local files remain available.",
            Self::Error => "Windows reports a sync error. Check the sync app.",
        }
    }

    pub fn can_delete(self) -> bool {
        matches!(self, Self::Unknown | Self::Idle | Self::Synced)
    }
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum SnapshotState {
    Local,
    Synced,
    Pending,
    OnlineOnly,
    Conflict,
    Unavailable,
}

impl SnapshotState {
    pub fn description(self) -> &'static str {
        match self {
            Self::Local => "On this device · delivery not confirmed",
            Self::Synced => "On this device · Windows reports in sync",
            Self::Pending => "Update pending. Wait for sync to finish and refresh.",
            Self::OnlineOnly => "Online only. Choose Download for review in the folder list.",
            Self::Conflict => "Conflicting copies. Use Import to review each file separately.",
            Self::Unavailable => "Cannot read this snapshot. Check the file and refresh.",
        }
    }
    pub fn ready(self) -> bool {
        matches!(self, Self::Local | Self::Synced)
    }
}

pub struct SnapshotFile {
    pub code: String,
    pub state: SnapshotState,
}

pub struct FolderReport {
    pub provider: SyncHealth,
    pub files: Vec<SnapshotFile>,
}

#[cfg(not(windows))]
struct Monitor;
#[cfg(not(windows))]
impl Monitor {
    fn new() -> Self {
        Self
    }
    fn provider(&self, _: &Path) -> SyncHealth {
        SyncHealth::Unknown
    }
    fn status(&self, _: &Path) -> SnapshotState {
        SnapshotState::Local
    }
}
#[cfg(windows)]
use windows::Monitor;

fn state(monitor: &Monitor, path: &Path) -> SnapshotState {
    let Ok(info) = fs::symlink_metadata(path) else {
        return SnapshotState::Unavailable;
    };
    if !info.is_file() || info.len() > SNAPSHOT_LIMIT as u64 {
        return SnapshotState::Unavailable;
    }
    let status = monitor.status(path);
    if status.ready() && info.len() == 0 {
        SnapshotState::Pending
    } else {
        status
    }
}

fn group(name: &str) -> Option<(&str, bool)> {
    let code = name.get(..33)?;
    let rest = &name[33..];
    if !valid_code(code)
        || !rest.starts_with(['.', ' ', '-', '_', '('])
        || !rest.to_ascii_lowercase().ends_with(".json")
    {
        return None;
    }
    Some((code, rest == SUFFIX))
}

impl SnapshotFolder {
    pub fn inspect(&self) -> Result<FolderReport, &'static str> {
        let monitor = Monitor::new();

        let mut groups = HashMap::new();
        for entry in
            fs::read_dir(&self.0).map_err(|_| "Folder unavailable. Reconnect and refresh.")?
        {
            let item = entry.map_err(|_| "Cannot read the folder listing.")?;
            let name = item.file_name();
            let Some((code, exact)) = name.to_str().and_then(group) else {
                continue;
            };
            let key = code.to_ascii_lowercase();
            let file = groups
                .entry(key)
                .and_modify(|f: &mut SnapshotFile| f.state = SnapshotState::Conflict)
                .or_insert_with(|| SnapshotFile {
                    code: code.to_owned(),
                    state: if exact {
                        state(&monitor, &item.path())
                    } else {
                        SnapshotState::Conflict
                    },
                });
            if exact && file.state == SnapshotState::Conflict {
                file.code = code.to_owned();
            }
        }
        let mut files = groups.into_values().collect::<Vec<_>>();
        files.sort_unstable_by(|a, b| b.code.cmp(&a.code));
        let provider = monitor.provider(&self.0);
        Ok(FolderReport { provider, files })
    }

    pub fn list(&self) -> Result<Vec<String>, &'static str> {
        Ok(self
            .inspect()?
            .files
            .into_iter()
            .filter(|f| f.state.ready())
            .map(|f| f.code)
            .collect())
    }

    fn selected(&self, code: &str) -> Result<(PathBuf, SnapshotState, SyncHealth), &'static str> {
        let path = self.path(code)?;
        let report = self.inspect()?;

        let file = report
            .files
            .iter()
            .find(|file| file.code == code)
            .ok_or("Snapshot not found. Refresh or check the share code.")?;
        Ok((path, file.state, report.provider))
    }

    pub fn download(&self, code: &str) -> Result<Snapshot, &'static str> {
        let (path, status, _) = self.selected(code)?;
        if status != SnapshotState::OnlineOnly {
            return Err("This snapshot is not online only. Refresh the folder.");
        }
        #[cfg(windows)]
        {
            Monitor::new().download(&path)?;
            self.read(code)
        }
        #[cfg(not(windows))]
        {
            let _ = path;
            Err("Windows Files On-Demand is unavailable.")
        }
    }

    pub fn publish_selected(
        &self,
        lib: &Library,
        types: &[RecordType],
        previous: Option<&str>,
    ) -> Result<String, &'static str> {
        let bytes = Snapshot::export(lib, types)?;
        if let Some(code) = previous {
            let report = self.inspect()?;
            if let Some(file) = report.files.iter().find(|f| f.code == code) {
                if !file.state.ready() {
                    return Err(file.state.description());
                }
                if let Some((_, data)) = Self::import(&self.path(code)?)?.origin
                    && data == bytes
                {
                    return Ok(code.to_owned());
                }
            }
        }
        self.write(&bytes)
    }

    pub fn read(&self, code: &str) -> Result<Snapshot, &'static str> {
        let (path, status, _) = self.selected(code)?;
        if !status.ready() {
            return Err(status.description());
        }
        let mut snapshot = Self::import(&path)?;
        snapshot.share_code = Some(code.to_owned());
        Ok(snapshot)
    }

    pub fn import(path: &Path) -> Result<Snapshot, &'static str> {
        let status = state(&Monitor::new(), path);
        if !status.ready() {
            return Err(status.description());
        }
        let msg = "Cannot read snapshot. Check access or refresh the list.";
        let mut data = Vec::new();
        #[cfg(windows)]
        let file = windows::open_local(path, false)?;
        #[cfg(not(windows))]
        let file = fs::File::open(path).map_err(|_| msg)?;
        file.take(SNAPSHOT_LIMIT as u64 + 1)
            .read_to_end(&mut data)
            .map_err(|_| msg)?;
        let mut snapshot = Snapshot::decode(&data)?;
        snapshot.origin = Some((path.to_owned(), data));
        Ok(snapshot)
    }

    pub fn delete(&self, code: &str, expected: &Snapshot) -> Result<(), &'static str> {
        let (path, status, provider) = self.selected(code)?;
        if !status.ready() || !provider.can_delete() {
            return Err("Sync is not settled. Refresh before deleting.");
        }
        let changed = "Snapshot changed. Review it again before deleting.";
        let Some((original, bytes)) = &expected.origin else {
            return Err(changed);
        };
        if expected.share_code.as_deref() != Some(code) || *original != path {
            return Err(changed);
        }
        #[cfg(windows)]
        {
            let file = windows::open_local(&path, true)?;
            let mut current = Vec::new();
            (&file)
                .take(SNAPSHOT_LIMIT as u64 + 1)
                .read_to_end(&mut current)
                .map_err(|_| changed)?;
            if current != *bytes {
                return Err(changed);
            }
            windows::remove_reviewed(&file)
        }
        #[cfg(not(windows))]
        {
            if Self::import(&path)?
                .origin
                .is_none_or(|(_, data)| data != *bytes)
            {
                return Err(changed);
            }
            fs::remove_file(path)
                .map_err(|_| "Cannot delete snapshot. Refresh and check permissions.")
        }
    }
}

impl Snapshot {
    pub fn verify_source(&self) -> Result<(), &'static str> {
        let Some((path, _)) = &self.origin else {
            return Ok(());
        };
        let current = if let Some(code) = &self.share_code {
            SnapshotFolder::open(path.parent().ok_or("Missing snapshot folder.")?)?.read(code)?
        } else {
            SnapshotFolder::import(path)?
        };
        if current.origin != self.origin {
            return Err("Snapshot changed. Refresh and review the new copy.");
        }
        Ok(())
    }
}
