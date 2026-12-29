use super::*;
use koma_desktop::frame::grouped;
use koma_desktop::viewport;
use koma_domain::TransferAction::{Cancel, Dismiss, Pause, Resume, Retry, TogglePriority};
use koma_domain::TransferState::{
    Active, Cancelled, Cancelling, Completed, Failed, Paused, Pausing, Queued,
};
use regex::RegexBuilder;

mod actions;
mod options;
mod pool;
mod views;
use pool::Pool;
const REVIEW_PAGE: usize = 12;
const OPTIONS: &str = "download-options";

#[derive(Clone, Copy, Debug, PartialEq)]
enum Phase {
    Running,
    Waiting,
    Paused,
    Failed,
    Cancelled,
    Finished,
}
impl Phase {
    const ALL: [(Self, &'static str); 6] = [
        (Self::Running, "Running"),
        (Self::Waiting, "Waiting"),
        (Self::Paused, "Paused"),
        (Self::Failed, "Failed"),
        (Self::Cancelled, "Cancelled"),
        (Self::Finished, "Finished"),
    ];
    fn of(state: &TransferState) -> Self {
        match state {
            Active | Pausing | Cancelling => Self::Running,
            Queued => Self::Waiting,
            Paused => Self::Paused,
            Failed(_) => Self::Failed,
            Cancelled => Self::Cancelled,
            Completed => Self::Finished,
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Operation {
    CheckFiles,
    Remove,
    Recover,
    Tags,
    Version,
}
impl Operation {
    fn label(self) -> &'static str {
        match self {
            Self::CheckFiles => "Checking selected files…",
            Self::Remove => "Removing selected downloads…",
            Self::Recover => "Checking saved files and recovery records…",
            Self::Tags => "Refreshing gallery and archive tags…",
            Self::Version => "Checking for a newer gallery…",
        }
    }
}
enum Confirmation {
    Redo(Vec<String>, Option<usize>),
    Remove(Vec<String>),
    Cancel(Vec<String>),
    Delete(net::DeletionPreview),
    Group(String),
    Upgrade(String, Gallery),
}

#[derive(Clone, Copy)]
enum Shown {
    Job(usize),
    Entry(usize),
    Archive(usize),
}
#[derive(Clone)]
enum Item {
    Heading(String, usize, bool),
    Row(Shown),
    Cards(Vec<Shown>),
}
#[derive(Default, PartialEq)]
struct ListingKey {
    tab: DownloadTab,
    group: Option<String>,
    phase: Option<Phase>,
    text: String,
    regex: bool,
    columns: usize,
}
#[derive(Default)]
struct Listing {
    key: ListingKey,
    matching: usize,
    items: Vec<Item>,
    counts: [usize; 6],
}

pub(super) struct Transfers {
    queue: TransferQueue,
    name: Entity<input::TextInput>,
    repair_page: usize,
    pool: Pool,
    background: Pool,
    listing: Listing,
    pub(super) stale: bool,
    rows: ListState,
    phase: Option<Phase>,
    reset_search: bool,
    regex: bool,
    help: bool,
    group: Option<String>,
    managing: Option<String>,
    naming: Option<Option<String>>,
    pub(super) pending: Option<Gallery>,
    pending_original: bool,
    pending_timeout: u64,
    confirm: Option<Confirmation>,
    selected: [HashSet<String>; 3],
    tab: DownloadTab,
    review_page: usize,
    long_press: Option<Task<()>>,
    held: bool,
    saved: HashMap<String, Option<(u64, i64)>>,
    operation: Option<Operation>,
    writing: bool,
    dirty: bool,
    notice: String,
}

impl Transfers {
    pub(super) fn new(cx: &mut App) -> Self {
        Self {
            queue: TransferQueue::default(),
            name: input::create(cx, "Group name"),
            repair_page: 1,
            pool: Pool::new("gallery download", 2),
            background: Pool::new("download files", 1),
            listing: Listing::default(),
            stale: true,
            rows: ListState::new(0, ListAlignment::Top, px(200.)),
            phase: None,
            reset_search: false,
            regex: false,
            help: false,
            group: None,
            managing: None,
            naming: None,
            pending: None,
            pending_original: false,
            pending_timeout: 30,
            confirm: None,
            selected: Default::default(),
            tab: Default::default(),
            review_page: 0,
            long_press: None,
            held: false,
            saved: HashMap::new(),
            operation: None,
            writing: false,
            dirty: false,
            notice: String::new(),
        }
    }
    fn selection(&self) -> &HashSet<String> {
        &self.selected[self.tab.index()]
    }
    fn selection_mut(&mut self) -> &mut HashSet<String> {
        &mut self.selected[self.tab.index()]
    }
    fn toggle_choice(&mut self, url: &str) {
        let selected = self.selection_mut();
        if !selected.remove(url) {
            selected.insert(url.to_owned());
        }
    }
    fn change_tab(&mut self, tab: DownloadTab) {
        self.tab = tab;
        self.phase = None;
        self.group = None;
        self.confirm = None;
        self.pending = None;
        self.held = false;
        self.long_press = None;
    }
    fn choose_group(&mut self, name: Option<String>) {
        self.group = name;
    }
}

pub(super) enum TransferEvent {
    Progress(String, usize),
    Finished(String, TransferState),
    Recovery(Result<Vec<DownloadMetadata>, String>),
    Refresh(Vec<Gallery>, usize),
    Version(String, Result<Option<Gallery>, String>),
    Stored(usize),
    Saved(String, Option<(u64, i64)>),
    Reviewed(Result<net::DeletionPreview, String>),
    Removed(Vec<(String, Result<(), String>)>, bool),
}

impl Desk {
    pub(super) fn restore_downloads(&mut self) {
        self.restore_archives();
        self.transfers.tab = self.lib.transfer_options.initial;
        self.lib.restore_transfers();
        let jobs = self
            .lib
            .transfers
            .iter()
            .filter(|j| j.state.pending())
            .count();
        let paused = self
            .lib
            .transfers
            .iter()
            .filter(|j| j.state == Paused)
            .count();
        if jobs > 0 {
            self.transfers.notice =
                format!("Restored {jobs} unfinished downloads · {paused} paused");
            self.pump_downloads();
        }
        if self.lib.transfer_options.refresh_tags {
            self.refresh_download_tags(None);
        }
    }
    pub(super) fn active_downloads(&self) -> usize {
        self.lib
            .transfers
            .iter()
            .filter(|j| j.state.pending())
            .count()
            + usize::from(self.transfers.operation.is_some())
            + usize::from(self.transfers.writing)
            + usize::from(matches!(
                self.transfers.confirm,
                Some(Confirmation::Delete(_))
            ))
            + self.sources.busy() as usize
    }
    pub(super) fn can_modify_downloads(&mut self) -> bool {
        if self.storage.moving() {
            self.status = "Wait for the download folder move to finish.".into();
            false
        } else if self.transfers.operation.is_some() {
            self.status = "Wait for the current download operation to finish.".into();
            false
        } else {
            true
        }
    }
    fn download_account_ready(&mut self) -> bool {
        if self.settings.changing_account() {
            self.status = "Wait for the account change to finish.".into();
            return false;
        }
        true
    }
    fn can_queue(&mut self, g: &Gallery) -> bool {
        if !self.download_account_ready() || !self.can_modify_downloads() {
            return false;
        }
        if g.site == Site::Local || g.pages == 0 {
            self.status = "Only online galleries with pages can be downloaded.".into();
            return false;
        }
        true
    }
    pub(super) fn download(&mut self, g: Gallery) {
        if !self.can_queue(&g) {
            return;
        }
        self.transfers.confirm = None;
        self.transfers.pending = None;
        if self.offline(&g) {
            self.status = "Already saved. The ZIP was not replaced.".into();
            return;
        }
        if self.lib.transfer_options.needs_picker(g.site) {
            self.transfers.pending_original =
                self.lib.transfer_options.original || g.site == Site::Nh;
            self.transfers.pending_timeout = self.lib.transfer_options.timeout;
            self.transfers.pending = Some(g);
        } else {
            self.enqueue_download(g, None, None, None);
        }
    }
    pub(in crate::ui) fn download_as(&mut self, g: Gallery, original: bool, group: String) {
        if !self.can_queue(&g) {
            return;
        }
        if self.offline(&g) {
            self.status = "Already saved. The ZIP was not replaced.".into();
            return;
        }
        self.enqueue_download(g, Some(original), Some(&group), None);
    }
    fn enqueue_download(
        &mut self,
        g: Gallery,
        original: Option<bool>,
        group: Option<&str>,
        timeout: Option<u64>,
    ) {
        if !self.download_account_ready() || !self.can_modify_downloads() {
            return;
        }
        let folder = self.downloads_dir();
        if !self.lib.queue_transfer(&g, &folder) {
            self.status = "Already in Downloads. Use its row controls.".into();
            return;
        }
        if let Some(name) = group {
            self.lib.move_transfer(&g.url, name);
        }
        if let Some(original) = original {
            self.lib.choose_quality(&g.url, original);
        }
        if let (Some(timeout), Some(job)) = (timeout, self.lib.transfers.last_mut()) {
            job.plan.timeout = timeout;
        }
        self.transfers.pending = None;
        self.invalidate();
        self.pump_downloads();
    }
    pub(super) fn pump_downloads(&mut self) {
        if self.adopting || self.storage.moving() {
            return;
        }
        if self.settings.changing_account() {
            for job in &mut self.lib.transfers {
                if job.state == Queued {
                    job.state = Paused;
                    self.transfers.notice =
                        "Queued downloads paused. Resume after the account change.".into();
                }
            }
        }
        while let Some((job, control)) = self.transfers.queue.next(&mut self.lib) {
            let tx = self.tx.clone();
            let url = job.gallery.url.clone();
            if job.folder != self.downloads_dir() {
                self.transfers.queue.finish(
                    &mut self.lib,
                    &url,
                    Failed(format!("Restore download folder: {}", job.folder.display())),
                );
                continue;
            }
            self.transfers.pool.run(move || {
                let mut told = std::time::Instant::now();
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    net::run_download(&job, &control, |done| {
                        if done < job.gallery.pages && told.elapsed() < Duration::from_millis(250) {
                            return;
                        }
                        told = std::time::Instant::now();
                        let _ = tx.send_blocking(Event::Transfer(TransferEvent::Progress(
                            job.gallery.url.clone(),
                            done,
                        )));
                    })
                }))
                .unwrap_or_else(|_| {
                    Failed("The download stopped unexpectedly. Retry this book.".into())
                });
                let _ = tx.send_blocking(Event::Transfer(TransferEvent::Finished(
                    job.gallery.url,
                    result,
                )));
            });
        }
        self.save();
    }
    pub(super) fn receive_transfer(&mut self, event: TransferEvent, cx: &mut Context<Self>) {
        match event {
            TransferEvent::Reviewed(result) => {
                self.transfers.operation = None;
                self.transfers.review_page = 0;
                match result {
                    Ok(review) => self.transfers.confirm = Some(Confirmation::Delete(review)),
                    Err(reason) => self.transfers.notice = reason,
                }
            }
            TransferEvent::Progress(url, done) => {
                self.transfers.queue.progress(&mut self.lib, &url, done);
            }
            TransferEvent::Saved(url, found) => {
                self.transfers.saved.insert(url, found);
            }
            TransferEvent::Finished(url, state) => {
                let complete = state == Completed;
                if complete
                    && let Some(old) = self
                        .lib
                        .transfers
                        .iter()
                        .find(|j| j.gallery.url == url)
                        .and_then(|j| j.plan.previous.as_ref())
                {
                    self.transfers.selected[DownloadTab::Galleries.index()].remove(&old.url);
                }
                self.transfers.saved.remove(&url);
                self.transfers.queue.finish(&mut self.lib, &url, state);
                if complete {
                    self.status = "ZIP checked and saved for offline reading.".into();
                    self.clear_images(cx);
                    self.refresh_offline();
                    self.invalidate();
                }
                self.pump_downloads();
                self.persist_downloads();
            }
            TransferEvent::Stored(failed) => {
                self.transfers.writing = false;
                if failed > 0 {
                    self.transfers.notice = format!(
                        "{failed} metadata files could not be written. Check folder access."
                    );
                }
                if std::mem::take(&mut self.transfers.dirty) {
                    self.persist_downloads();
                }
            }
            TransferEvent::Recovery(found) => {
                self.transfers.operation = None;
                self.transfers.saved.clear();
                self.transfers.notice = match found {
                    Ok(rows) => {
                        let n = self.lib.recover_downloads(rows);
                        let hidden = self.lib.transfer_options.hidden_local.len();
                        self.lib.transfer_options.hidden_local.clear();
                        self.refresh_offline();
                        self.invalidate();
                        self.save();
                        format!(
                            "Restored {n} downloads · {hidden} local books shown again. Existing tasks were left alone."
                        )
                    }
                    Err(error) => error,
                };
            }
            TransferEvent::Refresh(updates, total) => {
                self.transfers.operation = None;
                self.lib.apply_download_tags(&updates);
                self.transfers.notice = format!(
                    "Refreshed tags for {} of {total} sources. Invalid or unavailable entries were skipped.",
                    updates.len()
                );
                self.invalidate();
                self.save();
                self.persist_downloads();
            }
            TransferEvent::Version(url, result) => {
                self.transfers.operation = None;
                match result {
                    Ok(Some(g)) => self.transfers.confirm = Some(Confirmation::Upgrade(url, g)),
                    Ok(None) => self.transfers.notice = "No newer version found.".into(),
                    Err(error) => self.transfers.notice = error,
                }
            }
            TransferEvent::Removed(results, files) => {
                self.transfers.operation = None;
                let mut removed_urls = HashSet::new();
                let mut failed = None;
                for (url, result) in results {
                    if let Err(reason) = result {
                        failed = Some(reason);
                        continue;
                    }
                    removed_urls.insert(url);
                }
                let removed = removed_urls.len();
                for url in &removed_urls {
                    self.transfers.saved.remove(url);
                }
                self.forget_tasks(&removed_urls, files);
                let kept = if files {
                    "Only confirmed files removed"
                } else {
                    "Files kept"
                };
                let done = self
                    .tr("Removed {n} tasks · {kept}.")
                    .replace("{n}", &removed.to_string())
                    .replace("{kept}", self.tr(kept));
                self.transfers.notice = match failed {
                    Some(reason) => format!("{done} {}", self.translated(&reason)),
                    None => done,
                };
                if files {
                    self.clear_images(cx);
                    self.refresh_offline();
                }
                self.invalidate();
                self.save();
                if std::mem::take(&mut self.transfers.dirty) {
                    self.persist_downloads();
                }
            }
        }
        cx.notify();
    }
    pub(super) fn archive_saved(&mut self, source: &Gallery, book: &Gallery) {
        self.lib.record_archive(source, book);
        self.save();
        self.persist_downloads();
    }
    pub(super) fn persist_downloads(&mut self) {
        if self.storage.moving() || !self.lib.transfer_options.remember {
            return;
        }
        if self.transfers.writing || self.transfers.operation == Some(Operation::Remove) {
            self.transfers.dirty = true;
            return;
        }
        let folder = self.downloads_dir();
        let records = self
            .lib
            .transfers
            .iter()
            .filter(|j| j.folder == folder && matches!(j.state, Completed | Paused | Failed(_)))
            .cloned()
            .map(DownloadMetadata::Gallery)
            .chain(
                self.lib
                    .transfer_options
                    .archives
                    .iter()
                    .cloned()
                    .map(DownloadMetadata::Archive),
            )
            .collect::<Vec<_>>();
        if records.is_empty() {
            return;
        }
        self.transfers.writing = true;
        let tx = self.tx.clone();
        self.transfers.background.run(move || {
            let failed = records
                .iter()
                .filter(|r| net::save_download_metadata(r, &folder).is_err())
                .count();
            let _ = tx.send_blocking(Event::Transfer(TransferEvent::Stored(failed)));
        });
    }
    pub(super) fn request_transfer(&mut self, urls: &[String], action: TransferAction) {
        if action == Cancel {
            self.transfers.confirm = Some(Confirmation::Cancel(urls.to_vec()));
        } else {
            self.apply_transfer(urls, action);
        }
    }
    fn apply_transfer(&mut self, urls: &[String], action: TransferAction) {
        if matches!(action, Resume | Retry) && !self.download_account_ready() {
            return;
        }
        if self.storage.moving()
            || (matches!(action, Resume | Retry)
                && matches!(
                    self.transfers.operation,
                    Some(Operation::Remove | Operation::CheckFiles)
                ))
        {
            self.status = "Wait for the folder or file operation to finish.".into();
            return;
        }
        self.transfers
            .queue
            .act_many(&mut self.lib, urls.iter().map(String::as_str), action);
        self.pump_downloads();
    }
    pub(super) fn apply_to_all(&mut self, action: TransferAction) {
        let urls: Vec<String> = self
            .lib
            .transfers
            .iter()
            .filter(|j| {
                matches!(
                    (&j.state, action),
                    (Queued | Active, Pause) | (Paused, Resume) | (Failed(_) | Cancelled, Retry)
                )
            })
            .map(|j| j.gallery.url.clone())
            .collect();
        if !urls.is_empty() {
            self.apply_transfer(&urls, action);
        }
    }
    fn clear_finished(&mut self) {
        if !self.can_modify_downloads() {
            return;
        }
        let done: HashSet<String> = self
            .lib
            .transfers
            .iter()
            .filter(|j| j.state == Completed && !self.lib.version_in_use(&j.gallery.url))
            .map(|j| j.gallery.url.clone())
            .collect();
        self.forget_tasks(&done, false);
        self.save();
    }
    pub(super) fn file_size(&mut self, path: &str) -> Option<u64> {
        if let Some(found) = self.transfers.saved.get(path) {
            return found.map(|(bytes, _)| bytes);
        }
        self.transfers.saved.insert(path.to_owned(), None);
        let (tx, path) = (self.tx.clone(), path.to_owned());
        self.transfers.background.run(move || {
            if let Ok(meta) = std::fs::metadata(&path) {
                let found = Some((meta.len(), 0));
                let _ = tx.send_blocking(Event::Transfer(TransferEvent::Saved(path, found)));
            }
        });
        None
    }
    pub(super) fn show_download_tab(&mut self, tab: DownloadTab) {
        self.transfers.change_tab(tab);
    }
    pub(super) fn select_shown_downloads(&mut self) -> bool {
        if self.tab != 3 || self.transfers.tab == DownloadTab::Archives || self.layer.is_some() {
            return false;
        }
        let shown = self.shown_ids();
        self.transfers.selection_mut().extend(shown);
        true
    }
    fn shown_ids(&self) -> Vec<String> {
        let rows = &self.transfers.rows;
        let view = rows.viewport_bounds();
        let items = &self.transfers.listing.items;
        let drawn = (rows.logical_scroll_top().item_ix..items.len()).map_while(|index| {
            rows.bounds_for_item(index)
                .map(|line| (index, f32::from(line.top()), f32::from(line.bottom())))
        });
        viewport::in_view(drawn, f32::from(view.top()), f32::from(view.bottom()))
            .flat_map(|index| match &items[index] {
                Item::Row(shown) => std::slice::from_ref(shown),
                Item::Cards(line) => line.as_slice(),
                Item::Heading(..) => &[],
            })
            .filter_map(|shown| self.shown_download(*shown))
            .map(|(book, _)| book.url.clone())
            .collect()
    }
    fn select_all_matches(&mut self) {
        let matches = self.lib.matching_downloads(
            self.transfers.tab,
            self.transfers.group.as_deref(),
            self.download_matches(),
            |g| self.offline(g),
        );
        self.transfers.selection_mut().extend(matches);
    }
    pub(super) fn close_download_selection(&mut self) -> bool {
        if self.tab != 3 || self.transfers.selection().is_empty() {
            return false;
        }
        self.transfers.selection_mut().clear();
        true
    }
    fn confirm_includes(&self, url: &str) -> bool {
        match &self.transfers.confirm {
            Some(
                Confirmation::Redo(ids, _) | Confirmation::Remove(ids) | Confirmation::Cancel(ids),
            ) => ids.iter().any(|id| id == url),
            Some(Confirmation::Delete(preview)) => preview.urls().any(|id| id == url),
            Some(Confirmation::Upgrade(id, _)) => id == url,
            _ => false,
        }
    }
}
