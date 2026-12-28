use super::*;
use koma_domain::TransferAction::{Cancel, Dismiss, Pause, Resume, Retry, TogglePriority};
use koma_domain::TransferState::{
    Active, Cancelled, Cancelling, Completed, Failed, Paused, Pausing, Queued,
};
use regex::RegexBuilder;

mod actions;
mod options;
mod views;
const GROUP_PAGE: usize = 12;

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

pub(super) struct Transfers {
    queue: TransferQueue,
    search: Entity<input::TextInput>,
    name: Entity<input::TextInput>,
    repair_page: usize,
    filter: Option<(String, Option<regex::Regex>)>,
    observed: bool,
    reset_search: bool,
    regex: bool,
    options: bool,
    help: bool,
    group: Option<String>,
    menu: Option<String>,
    pending: Option<Gallery>,
    pending_original: bool,
    pending_timeout: u64,
    scroll: ScrollHandle,
    confirming: bool,
    confirm: Option<Confirmation>,
    selected: [HashSet<String>; 3],
    tab: DownloadTab,
    offsets: [usize; 3],
    group_page: usize,
    review_page: usize,
    long_press: Option<Task<()>>,
    held: bool,
    operation: Option<Operation>,
    writing: bool,
    dirty: bool,
    notice: String,
}

impl Transfers {
    pub(super) fn new(cx: &mut App) -> Self {
        Self {
            queue: TransferQueue::default(),
            search: input::create(cx, "Search downloads"),
            name: input::create(cx, "Group name"),
            repair_page: 1,
            filter: None,
            observed: false,
            reset_search: false,
            regex: false,
            options: false,
            help: false,
            group: None,
            menu: None,
            pending: None,
            pending_original: false,
            pending_timeout: 30,
            scroll: ScrollHandle::new(),
            confirming: false,
            confirm: None,
            selected: Default::default(),
            tab: Default::default(),
            offsets: [0; 3],
            group_page: 0,
            review_page: 0,
            long_press: None,
            held: false,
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
    fn change_tab(&mut self, tab: DownloadTab) {
        self.tab = tab;
        self.group = None;
        self.menu = None;
        self.repair_page = 1;
        self.confirm = None;
        self.pending = None;
        self.scroll.scroll_to_item(0);
        self.held = false;
        self.long_press = None;
    }
    fn choose_group(&mut self, name: Option<String>) {
        self.group = name;
        self.offsets[self.tab.index()] = 0;
        self.menu = None;
    }
    fn groups<'a>(&self, options: &'a TransferOptions) -> &'a [String] {
        let pages = options.groups.len().div_ceil(GROUP_PAGE);
        let start = self.group_page.min(pages.saturating_sub(1)) * GROUP_PAGE;
        &options.groups[start..(start + GROUP_PAGE).min(options.groups.len())]
    }
}

pub(super) enum TransferEvent {
    Progress(String, usize),
    Finished(String, TransferState),
    Recovery(Result<Vec<DownloadMetadata>, String>),
    Refresh(Vec<Gallery>, usize),
    Version(String, Result<Option<Gallery>, String>),
    Stored(usize),
    Reviewed(Result<net::DeletionPreview, String>),
    Removed(Vec<(String, Result<(), String>)>, bool),
}

impl Desk {
    pub(super) fn restore_downloads(&mut self) {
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
    fn can_modify_downloads(&mut self) -> bool {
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
    pub(super) fn download(&mut self, g: Gallery) {
        if !self.download_account_ready() || !self.can_modify_downloads() {
            return;
        }
        if g.site == Site::Local || g.pages == 0 {
            self.status = "Only online galleries with pages can be downloaded.".into();
            return;
        }
        self.navigate(3);
        self.transfers.change_tab(DownloadTab::Galleries);
        self.transfers.reset_search = true;
        self.transfers.selection_mut().clear();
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
            self.enqueue_download(g, None);
        }
    }
    fn enqueue_download(&mut self, g: Gallery, group: Option<&str>) {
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
        if self.transfers.pending.is_some() {
            self.lib
                .choose_quality(&g.url, self.transfers.pending_original);
            if let Some(job) = self.lib.transfers.last_mut() {
                job.plan.timeout = self.transfers.pending_timeout;
            }
        }
        self.transfers.pending = None;
        self.invalidate();
        self.pump_downloads();
    }
    fn pump_downloads(&mut self) {
        if self.storage.moving() {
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
            let worker = thread::Builder::new()
                .name("gallery download".into())
                .spawn(move || {
                    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        net::run_download(&job, &control, |done| {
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
            if let Err(error) = worker {
                self.transfers
                    .queue
                    .finish(&mut self.lib, &url, Failed(error.to_string()));
            }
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
                self.save();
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
                self.forget_tasks(&removed_urls, files);
                let kept = if files {
                    "Only confirmed files removed"
                } else {
                    "Files kept"
                };
                self.transfers.notice = format!(
                    "Removed {removed} tasks · {kept}. {}",
                    failed.unwrap_or_default()
                );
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
    fn persist_downloads(&mut self) {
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
        thread::spawn(move || {
            let failed = records
                .iter()
                .filter(|r| net::save_download_metadata(r, &folder).is_err())
                .count();
            let _ = tx.send_blocking(Event::Transfer(TransferEvent::Stored(failed)));
        });
    }
    fn request_transfer(&mut self, urls: &[String], action: TransferAction) {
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
    pub(super) fn render_downloads(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if std::mem::take(&mut self.transfers.reset_search)
            && !self.transfers.search.read(cx).content.is_empty()
        {
            self.transfers
                .search
                .update(cx, |input, cx| input.set("", w, cx));
        }
        if !self.transfers.observed {
            cx.observe(&self.transfers.search, |_, _, cx| cx.notify())
                .detach();
            self.transfers.observed = true;
        }
        let query = self.transfers.search.read(cx).content.trim();
        let pattern = if self.transfers.regex {
            query.to_owned()
        } else {
            regex::escape(query)
        };
        if self
            .transfers
            .filter
            .as_ref()
            .is_none_or(|(old, _)| *old != pattern)
        {
            self.transfers.offsets = [0; 3];
            let re = RegexBuilder::new(&pattern)
                .case_insensitive(true)
                .size_limit(1_000_000)
                .build()
                .ok();
            self.transfers.filter = Some((pattern, re));
        }
        if self.transfers.confirm.is_some() && !self.transfers.confirming {
            self.transfers.review_page = 0;
            self.transfers.scroll.scroll_to_top_of_item(0);
        }
        self.transfers.confirming = self.transfers.confirm.is_some();
        let state = &self.transfers;
        let mut body = div()
            .id("downloads")
            .track_scroll(&state.scroll)
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .gap_3();
        if let Some(confirm) = &state.confirm {
            return body
                .child(self.confirm_download(confirm, cx).flex_none())
                .into_any_element();
        }
        if let Some(op @ (Operation::CheckFiles | Operation::Remove)) = state.operation {
            return body
                .child(meta(op.label(), self.theme()))
                .into_any_element();
        }
        if let Some(pending) = &state.pending {
            body = body.child(self.download_picker(pending, cx).flex_none());
        }
        let t = self.theme();
        let active_count = self.active_downloads();
        let queued_count = self
            .lib
            .transfers
            .iter()
            .filter(|j| j.state == Queued)
            .count();
        let completed_count = self
            .lib
            .transfers
            .iter()
            .filter(|j| j.state == Completed)
            .count();
        let failed_count = self
            .lib
            .transfers
            .iter()
            .filter(|j| matches!(j.state, Failed(_)))
            .count();
        let summary_strip = row()
            .flex_wrap()
            .flex_none()
            .justify_between()
            .px(px(14.))
            .py(px(10.))
            .rounded(px(8.))
            .bg(rgb(t.surface_1))
            .border_1()
            .border_color(rgb(t.rule))
            .child(
                row()
                    .gap(px(12.))
                    .child(
                        div()
                            .text_size(px(11.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(t.muted))
                            .child("TRANSFERS"),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(if active_count > 0 { t.primary } else { t.muted }))
                            .child(format!("{active_count} active")),
                    )
                    .child(meta(format!("{queued_count} queued"), t))
                    .child(meta(format!("{completed_count} completed"), t))
                    .when(failed_count > 0, |el| {
                        el.child(
                            div()
                                .text_size(px(12.))
                                .text_color(rgb(t.danger))
                                .child(format!("{failed_count} failed")),
                        )
                    }),
            )
            .child(meta(format!("{} total", self.lib.transfers.len()), t));
        body = body
            .child(summary_strip)
            .child(self.download_header(cx).flex_none());
        if let Some(op) = state.operation {
            body = body.child(meta(op.label(), self.theme()));
        }
        if !state.notice.is_empty() {
            body = body.child(meta(state.notice.clone(), self.theme()));
        }
        if state.tab == DownloadTab::Archives {
            body = body.child(self.archive_queue(cx));
        }
        let Some((_, Some(filter))) = &state.filter else {
            return body
                .child(
                    div()
                        .text_color(rgb(self.theme().danger))
                        .child("Invalid or overly complex expression. Edit it or turn off Regex."),
                )
                .into_any_element();
        };
        body.child(self.download_rows(filter, cx).flex_none())
            .into_any_element()
    }
}
