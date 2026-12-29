use crate::{Gallery, Library, Site};
mod limits;
mod listing;
mod management;
pub use limits::*;
pub use listing::*;
pub use management::*;
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::Arc,
    time::SystemTime,
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TransferState {
    Queued,
    Active,
    Pausing,
    Paused,
    Cancelling,
    Cancelled,
    Failed(String),
    Completed,
}

impl TransferState {
    pub fn pending(&self) -> bool {
        !matches!(self, Self::Cancelled | Self::Completed | Self::Failed(_))
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TransferRecord {
    #[serde(default)]
    pub plan: DownloadPlan,
    pub gallery: Gallery,
    pub folder: PathBuf,
    pub state: TransferState,
    pub done: usize,
    pub png: bool,
    pub group: String,
    pub priority: bool,
    pub ticket: u64,
    pub recovering: bool,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct TransferOptions {
    pub groups: Vec<String>,
    pub default_group: String,
    pub recent_group: String,
    pub manual: bool,
    pub workers: usize,
    pub grid: bool,
    pub initial: DownloadTab,
    pub archive_grid: bool,
    pub local_grid: bool,
    pub group_columns: usize,
    pub book_columns: usize,
    pub original: bool,
    pub ask_quality: bool,
    pub timeout: u64,
    pub zip_workers: usize,
    pub parallel_equal: bool,
    pub images: usize,
    pub period: u64,
    pub choose_group: bool,
    pub prefer_recent: bool,
    pub archive_group: String,
    pub archives: Vec<ArchiveRecord>,
    pub refresh_tags: bool,
    pub lookup_hashes: bool,
    pub remember: bool,
    pub collapsed_groups: HashSet<String>,
    pub local_order: Vec<String>,
    pub hidden_local: HashSet<String>,
    pub archive_original: bool,
    pub newest_group_first: bool,
    pub tags_in_zip: bool,
}

impl Default for TransferOptions {
    fn default() -> Self {
        Self {
            groups: vec![],
            default_group: String::new(),
            recent_group: String::new(),
            manual: false,
            workers: 2,
            grid: false,
            initial: DownloadTab::Galleries,
            archive_grid: false,
            local_grid: false,
            group_columns: 3,
            book_columns: 3,
            original: false,
            ask_quality: false,
            timeout: 30,
            zip_workers: 2,
            parallel_equal: true,
            images: 0,
            period: 10,
            choose_group: false,
            prefer_recent: false,
            archive_group: String::new(),
            archives: vec![],
            refresh_tags: false,
            lookup_hashes: false,
            remember: true,
            collapsed_groups: HashSet::new(),
            local_order: vec![],
            hidden_local: HashSet::new(),
            archive_original: true,
            newest_group_first: true,
            tags_in_zip: true,
        }
    }
}

fn key(g: &Gallery) -> Option<(Site, u64)> {
    let id = g
        .url
        .split('/')
        .nth(4)?
        .split(['?', '#'])
        .next()?
        .parse()
        .ok()?;
    Some((g.site, id))
}

impl Library {
    pub fn queue_transfer(&mut self, gallery: &Gallery, folder: &Path) -> bool {
        let Some(id) = key(gallery) else { return false };
        if gallery.site == Site::Local
            || gallery.pages == 0
            || self
                .transfers
                .iter()
                .any(|item| key(&item.gallery) == Some(id))
        {
            return false;
        }
        self.keep(gallery);
        self.transfers.push(TransferRecord {
            plan: DownloadPlan::new(&self.transfer_options, gallery),
            gallery: gallery.clone(),
            folder: folder.to_owned(),
            state: TransferState::Queued,
            done: 0,
            png: self.png,
            group: self.transfer_options.preferred_group().to_owned(),
            priority: false,
            ticket: SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos() as u64,
            recovering: false,
        });
        true
    }

    pub fn restore_transfers(&mut self) {
        let mut seen = HashSet::new();
        self.transfers
            .retain(|job| key(&job.gallery).is_some_and(|id| seen.insert(id)));
        for job in &mut self.transfers {
            job.done = job.done.min(job.gallery.pages);
            if matches!(
                job.state,
                TransferState::Active | TransferState::Queued | TransferState::Pausing
            ) {
                job.recovering = true;
                job.state = if self.transfer_options.manual || job.state == TransferState::Pausing {
                    TransferState::Paused
                } else {
                    TransferState::Queued
                };
            }
        }
    }

    fn valid_group(&self, name: &str, except: Option<&str>) -> bool {
        !name.is_empty()
            && name.chars().count() <= 48
            && !name.chars().any(char::is_control)
            && !self
                .transfer_options
                .groups
                .iter()
                .any(|n| Some(n.as_str()) != except && n.to_lowercase() == name.to_lowercase())
    }

    pub fn add_transfer_group(&mut self, name: &str) -> bool {
        let name = name.trim();
        if !self.valid_group(name, None) {
            return false;
        }
        self.transfer_options.groups.push(name.into());
        true
    }

    pub fn move_transfer(&mut self, url: &str, group: &str) -> bool {
        if !group.is_empty()
            && !self
                .transfer_options
                .groups
                .iter()
                .any(|name| name == group)
        {
            return false;
        }
        if let Some(job) = self.transfers.iter_mut().find(|job| job.gallery.url == url) {
            job.group = group.into();
            self.transfer_options.recent_group = group.into();
        } else if let Some(job) = self
            .transfer_options
            .archives
            .iter_mut()
            .find(|job| job.book.url == url)
        {
            job.group = group.into();
        } else {
            return false;
        }
        true
    }

    pub fn rename_transfer_group(&mut self, from: &str, to: &str) -> bool {
        let to = to.trim();
        if !self.valid_group(to, Some(from)) {
            return false;
        }
        let Some(group) = self.transfer_options.groups.iter_mut().find(|n| *n == from) else {
            return false;
        };
        *group = to.into();
        self.replace_group(from, to);
        true
    }

    fn replace_group(&mut self, from: &str, to: &str) {
        let opts = &mut self.transfer_options;
        for group in self
            .transfers
            .iter_mut()
            .map(|t| &mut t.group)
            .chain(opts.archives.iter_mut().map(|a| &mut a.group))
            .chain([
                &mut opts.default_group,
                &mut opts.recent_group,
                &mut opts.archive_group,
            ])
        {
            if group == from {
                *group = to.into();
            }
        }
        if opts.collapsed_groups.remove(from) && !to.is_empty() {
            opts.collapsed_groups.insert(to.into());
        }
    }

    pub fn remove_transfer_group(&mut self, name: &str) -> bool {
        let groups = &mut self.transfer_options.groups;
        let Some(i) = groups.iter().position(|n| n == name) else {
            return false;
        };
        groups.remove(i);
        self.replace_group(name, "");
        true
    }

    pub fn reorder_transfer_group(&mut self, name: &str, delta: isize) -> bool {
        let groups = &mut self.transfer_options.groups;
        let Some(i) = groups.iter().position(|n| n == name) else {
            return false;
        };
        let Some(j) = i.checked_add_signed(delta).filter(|j| *j < groups.len()) else {
            return false;
        };
        groups.swap(i, j);
        true
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransferAction {
    Pause,
    Resume,
    Cancel,
    Retry,
    Dismiss,
    TogglePriority,
}

#[derive(Default)]
pub struct TransferQueue {
    running: HashMap<String, Arc<TransferControl>>,
    pool: Arc<limits::TransferPool>,
}

impl TransferQueue {
    pub fn next(&mut self, lib: &mut Library) -> Option<(TransferRecord, Arc<TransferControl>)> {
        use TransferState::*;
        self.pool.configure(&lib.transfer_options);
        if self.running.len() >= lib.transfer_options.workers.clamp(1, 2) {
            return None;
        }
        let serial = !lib.transfer_options.parallel_equal;
        let occupied = lib
            .transfers
            .iter()
            .filter(|j| self.running.contains_key(&j.gallery.url))
            .map(|j| (j.group.clone(), j.priority))
            .collect::<Vec<_>>();
        let job = lib
            .transfers
            .iter_mut()
            .filter(|j| {
                !self.running.contains_key(&j.gallery.url)
                    && (j.state == Cancelling
                        || (j.state == Queued
                            && (!serial
                                || !occupied
                                    .iter()
                                    .any(|(name, p)| *name == j.group && *p == j.priority))))
            })
            .min_by_key(|j| (j.state != Cancelling, !j.priority))?;
        let control = Arc::new(TransferControl::new(self.pool.clone()));
        if job.state == Cancelling {
            control.request(TransferControl::CANCEL);
        } else {
            job.state = Active;
        }
        self.running
            .insert(job.gallery.url.clone(), control.clone());
        Some((job.clone(), control))
    }

    pub fn act(&self, lib: &mut Library, url: &str, action: TransferAction) -> bool {
        self.act_many(lib, std::iter::once(url), action) == 1
    }

    pub fn act_many<'a>(
        &self,
        lib: &mut Library,
        urls: impl IntoIterator<Item = &'a str>,
        action: TransferAction,
    ) -> usize {
        let selected = lib.available_transfers(urls);
        let mut changed = 0;
        lib.transfers.retain_mut(|job| {
            if !selected.contains(job.gallery.url.as_str()) {
                return true;
            }
            if action == TransferAction::Dismiss {
                if !job.state.pending() {
                    changed += 1;
                    return false;
                }
            } else if self.signal(job, action) {
                changed += 1;
            }
            true
        });
        changed
    }

    fn signal(&self, job: &mut TransferRecord, action: TransferAction) -> bool {
        use TransferAction::*;
        use TransferState::*;
        let signal = |value| {
            self.running
                .get(&job.gallery.url)
                .is_some_and(|control| control.request(value))
        };
        match (&job.state, action) {
            (Active, Pause) if signal(TransferControl::PAUSE) => job.state = Pausing,
            (Active, Cancel) if signal(TransferControl::CANCEL) => job.state = Cancelling,
            (Queued, Pause) => job.state = Paused,
            (Paused, Resume) => job.state = Queued,
            (Queued, Cancel) if job.done == 0 && !job.recovering => job.state = Cancelled,
            (Paused | Queued, Cancel) => job.state = Cancelling,
            (Failed(_) | Cancelled, Retry) => {
                if job.state == Cancelled {
                    job.done = 0;
                }
                job.state = Queued;
                job.recovering = false;
            }
            (Queued | Paused, TogglePriority) => job.priority = !job.priority,
            _ => return false,
        }
        true
    }

    pub fn progress(&self, lib: &mut Library, url: &str, done: usize) {
        if self.running.contains_key(url)
            && let Some(job) = lib.transfers.iter_mut().find(|j| j.gallery.url == url)
        {
            job.done = done.min(job.gallery.pages);
        }
    }

    pub fn finish(&mut self, lib: &mut Library, url: &str, result: TransferState) {
        if self.running.remove(url).is_some()
            && let Some(job) = lib.transfers.iter_mut().find(|j| j.gallery.url == url)
        {
            if result == TransferState::Completed {
                job.done = job.gallery.pages;
            }
            if result == TransferState::Cancelled {
                job.done = 0;
            }
            let completed = result == TransferState::Completed;
            job.state = result;
            if completed {
                lib.complete_version(url);
            }
        }
    }
}
