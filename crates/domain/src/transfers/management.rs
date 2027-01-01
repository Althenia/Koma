use super::*;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum DownloadTab {
    #[default]
    Galleries,
    Archives,
    Local,
}

impl DownloadTab {
    pub fn label(self) -> &'static str {
        match self {
            Self::Galleries => "Galleries",
            Self::Archives => "Archives",
            Self::Local => "Local books",
        }
    }
    pub fn next(self) -> Self {
        match self {
            Self::Galleries => Self::Archives,
            Self::Archives => Self::Local,
            Self::Local => Self::Galleries,
        }
    }
    pub fn index(self) -> usize {
        self as usize
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct DownloadPlan {
    pub published_ticket: Option<u64>,
    pub original: bool,
    pub timeout: u64,
    pub redo: bool,
    pub repair: Option<usize>,
    pub previous: Option<Gallery>,
    pub supersedes: Vec<String>,
    pub lookup_hashes: bool,
    pub tags_in_zip: bool,
}
impl Default for DownloadPlan {
    fn default() -> Self {
        Self {
            published_ticket: None,
            original: false,
            timeout: 30,
            redo: false,
            repair: None,
            previous: None,
            supersedes: Vec::new(),
            lookup_hashes: false,
            tags_in_zip: false,
        }
    }
}
impl DownloadPlan {
    pub(super) fn new(options: &TransferOptions, g: &Gallery) -> Self {
        Self {
            original: options.original || g.site == Site::Nh,
            timeout: options.timeout,
            lookup_hashes: options.lookup_hashes,
            tags_in_zip: options.tags_in_zip,
            ..Default::default()
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ArchiveRecord {
    pub source: Gallery,
    pub book: Gallery,
    pub group: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum DownloadMetadata {
    Gallery(TransferRecord),
    Archive(ArchiveRecord),
}
impl DownloadMetadata {
    pub fn book(&self) -> &Gallery {
        match self {
            Self::Gallery(j) => &j.gallery,
            Self::Archive(a) => &a.book,
        }
    }
}

impl TransferOptions {
    pub fn needs_picker(&self, site: Site) -> bool {
        self.choose_group || (self.ask_quality && site == Site::Ex)
    }
    pub fn preferred_group(&self) -> &str {
        if self.prefer_recent && self.groups.contains(&self.recent_group) {
            &self.recent_group
        } else {
            &self.default_group
        }
    }
    pub fn grid_for(&self, tab: DownloadTab) -> bool {
        match tab {
            DownloadTab::Galleries => self.grid,
            DownloadTab::Archives => self.archive_grid,
            DownloadTab::Local => self.local_grid,
        }
    }
    pub fn toggle_grid(&mut self, tab: DownloadTab) {
        let mode = match tab {
            DownloadTab::Galleries => &mut self.grid,
            DownloadTab::Archives => &mut self.archive_grid,
            DownloadTab::Local => &mut self.local_grid,
        };
        *mode = !*mode;
    }
}

fn reorder<T>(
    items: &mut [T],
    url: &str,
    delta: isize,
    identity: impl Fn(&T) -> &str,
    group: impl Fn(&T) -> &str,
) -> bool {
    let Some(i) = items.iter().position(|x| identity(x) == url) else {
        return false;
    };
    let peer = |&j: &usize| group(&items[j]) == group(&items[i]);
    let Some(j) = (match delta {
        -1 => (0..i).rev().find(peer),
        1 => (i + 1..items.len()).find(peer),
        _ => None,
    }) else {
        return false;
    };
    items.swap(i, j);
    true
}

impl Library {
    pub fn choose_quality(&mut self, url: &str, original: bool) -> bool {
        let Some(job) = self.transfers.iter_mut().find(|j| j.gallery.url == url) else {
            return false;
        };
        if !job.can_choose_quality() {
            return false;
        }
        job.plan.original = original;
        true
    }
    pub fn record_archive(&mut self, source: &Gallery, book: &Gallery) {
        if source.site == Site::Local || book.site != Site::Local {
            return;
        }
        self.keep(book);
        let opts = &mut self.transfer_options;
        if let Some(existing) = opts.archives.iter_mut().find(|a| a.book.url == book.url) {
            existing.book = book.clone();
            existing.source = source.clone();
        } else {
            opts.archives.push(ArchiveRecord {
                source: source.clone(),
                book: book.clone(),
                group: opts.archive_group.clone(),
            });
        }
    }
    pub fn recover_downloads(&mut self, records: Vec<DownloadMetadata>) -> usize {
        let replaced = records
            .iter()
            .filter_map(|r| match r {
                DownloadMetadata::Gallery(job) => Some(job),
                _ => None,
            })
            .chain(self.transfers.iter())
            .filter(|j| j.state == TransferState::Completed)
            .flat_map(|j| j.plan.supersedes.iter().cloned())
            .collect::<HashSet<_>>();
        let mut count = 0;
        for record in records {
            let group = match record {
                DownloadMetadata::Gallery(mut job) => {
                    if replaced.contains(&job.gallery.url) {
                        continue;
                    }
                    if self
                        .transfers
                        .iter()
                        .any(|j| key(&j.gallery) == key(&job.gallery))
                    {
                        continue;
                    }
                    if job.state.pending() {
                        job.state = TransferState::Paused;
                        job.recovering = true;
                    }
                    let group = job.group.clone();
                    self.keep(&job.gallery);
                    self.transfers.push(job);
                    group
                }
                DownloadMetadata::Archive(a) => {
                    if self
                        .transfer_options
                        .archives
                        .iter()
                        .any(|r| r.book.url == a.book.url)
                    {
                        continue;
                    }
                    self.keep(&a.book);
                    let group = a.group.clone();
                    self.transfer_options.archives.push(a);
                    group
                }
            };
            self.add_transfer_group(&group);
            count += 1;
        }
        count
    }
    pub fn move_downloads(&mut self, urls: &[String], group: &str) -> bool {
        if urls.is_empty()
            || (!group.is_empty()
                && !self
                    .transfer_options
                    .groups
                    .iter()
                    .any(|name| name == group))
        {
            return false;
        }
        let known = self
            .transfers
            .iter()
            .map(|j| &j.gallery.url)
            .chain(self.transfer_options.archives.iter().map(|a| &a.book.url))
            .collect::<HashSet<_>>();
        if !urls.iter().all(|url| known.contains(url)) {
            return false;
        }
        let selected = urls.iter().collect::<HashSet<_>>();
        for job in &mut self.transfers {
            if selected.contains(&job.gallery.url) {
                job.group = group.into();
                self.transfer_options.recent_group = group.into();
            }
        }
        for a in &mut self.transfer_options.archives {
            if selected.contains(&a.book.url) {
                a.group = group.into();
            }
        }
        true
    }
    pub fn order_download(&mut self, url: &str, delta: isize) -> bool {
        reorder(
            &mut self.transfers,
            url,
            delta,
            |j| &j.gallery.url,
            |j| &j.group,
        ) || reorder(
            &mut self.transfer_options.archives,
            url,
            delta,
            |a| &a.book.url,
            |a| &a.group,
        ) || reorder(
            &mut self.transfer_options.local_order,
            url,
            delta,
            String::as_str,
            |_| "",
        )
    }
    pub fn version_in_use(&self, url: &str) -> bool {
        self.transfers.iter().any(|j| {
            j.plan.previous.as_ref().is_some_and(|p| p.url == url)
                && j.state != TransferState::Cancelled
        })
    }
    pub fn redownload(&mut self, url: &str, repair: Option<usize>) -> bool {
        self.redownload_many(std::iter::once(url), repair) == 1
    }
    pub(super) fn available_transfers<'a>(
        &self,
        urls: impl IntoIterator<Item = &'a str>,
    ) -> HashSet<&'a str> {
        let mut selected = urls.into_iter().collect::<HashSet<_>>();
        for job in &self.transfers {
            if job.state != TransferState::Cancelled
                && let Some(old) = &job.plan.previous
            {
                selected.remove(old.url.as_str());
            }
        }
        selected
    }
    pub fn redownload_many<'a>(
        &mut self,
        urls: impl IntoIterator<Item = &'a str>,
        repair: Option<usize>,
    ) -> usize {
        let selected = self.available_transfers(urls);
        let mut count = 0;
        for job in &mut self.transfers {
            if !selected.contains(job.gallery.url.as_str())
                || job.state.pending()
                || job.plan.published_ticket.is_none()
                || !(job.plan.redo || job.state == TransferState::Completed)
                || repair.is_some_and(|n| n == 0 || n > job.gallery.pages)
            {
                continue;
            }
            job.plan.redo = true;
            job.plan.repair = repair;
            job.ticket = job.ticket.wrapping_add(1);
            job.state = TransferState::Queued;
            job.recovering = false;
            job.done = 0;
            count += 1;
        }
        count
    }
    pub fn queue_upgrade(&mut self, url: &str, new: &Gallery) -> bool {
        let Some(old) = self
            .transfers
            .iter()
            .find(|j| j.gallery.url == url && j.state == TransferState::Completed)
            .cloned()
        else {
            return false;
        };
        if old.gallery.site != new.site || self.version_in_use(url) || key(&old.gallery) == key(new)
        {
            return false;
        }
        let known = self.entries.iter().any(|g| g.url == new.url);
        if !self.queue_transfer(new, &old.folder) {
            return false;
        }
        if !known {
            self.entries.retain(|g| g.url != new.url);
        }
        let job = self.transfers.last_mut().expect("newly queued version");
        job.plan.supersedes = old.plan.supersedes;
        job.plan.supersedes.push(old.gallery.url.clone());
        job.plan.previous = Some(old.gallery);
        job.plan.original = old.plan.original;
        job.png = old.png;
        job.group = old.group;
        job.priority = old.priority;
        true
    }
    pub(super) fn complete_version(&mut self, url: &str) {
        let Some(job) = self.transfers.iter_mut().find(|j| j.gallery.url == url) else {
            return;
        };
        job.plan.redo = false;
        job.plan.published_ticket = Some(job.ticket);
        job.plan.repair = None;
        job.recovering = false;
        let Some(old) = job.plan.previous.take() else {
            return;
        };
        let mut next = job.gallery.clone();
        for tag in self
            .entries
            .iter()
            .filter(|g| g.url == old.url || g.url == url)
            .flat_map(|g| &g.tags)
            .filter(|t| t.kind == "local")
        {
            if !next.tags.contains(tag) {
                next.tags.push(tag.clone());
            }
        }
        job.gallery = next.clone();
        self.transfers.retain(|j| j.gallery.url != old.url);
        self.entries.retain(|g| g.url != url);
        if let Some(entry) = self.entries.iter_mut().find(|g| g.url == old.url) {
            *entry = next.clone();
        } else {
            self.keep(&next);
        }
        self.move_opened(&old.url, url);
        self.move_marks(&old.url, url, next.pages);
        if let Some(page) = self.progress.remove(&old.url) {
            self.progress
                .entry(url.into())
                .or_insert(page.clamp(1, next.pages));
        }
        let folders = self.own_folders.iter_mut().map(|folder| &mut folder.books);
        for list in [&mut self.history, &mut self.favorites, &mut self.later]
            .into_iter()
            .chain(folders)
        {
            let mut seen = false;
            list.retain_mut(|id| {
                if id.as_str() == old.url {
                    *id = url.into();
                }
                if id.as_str() != url {
                    return true;
                }
                !std::mem::replace(&mut seen, true)
            });
        }
    }
    pub fn apply_download_tags(&mut self, updates: &[Gallery]) {
        let mut by_url = updates
            .iter()
            .map(|g| (g.url.clone(), g))
            .collect::<HashMap<_, _>>();
        for archive in &self.transfer_options.archives {
            if let Some(source) = by_url.get(&archive.source.url).copied() {
                by_url.insert(archive.book.url.clone(), source);
            }
        }
        for item in self
            .entries
            .iter_mut()
            .chain(self.transfers.iter_mut().map(|j| &mut j.gallery))
            .chain(
                self.transfer_options
                    .archives
                    .iter_mut()
                    .flat_map(|a| [&mut a.source, &mut a.book]),
            )
        {
            if let Some(updated) = by_url.get(&item.url) {
                item.tags.retain(|tag| tag.kind == "local");
                item.tags
                    .extend(updated.tags.iter().filter(|t| t.kind != "local").cloned());
            }
        }
    }
}
