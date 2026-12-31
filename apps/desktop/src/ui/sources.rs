use super::*;
use koma_desktop::magnet::copy_magnet;
use net::sources::{
    self as provider, ArchiveQueue, Ask, Bot, CheckIn, JobState, KeptArchive, Listing, Protocol,
    Source,
};
use std::sync::atomic::{AtomicBool, Ordering};
mod panel;
mod queue;
use panel::{BotAction, Preferences};

pub(super) struct Sources {
    pub(super) account: u64,
    preview: Preview,
    prefs: Preferences,
    endpoint: Option<Entity<input::TextInput>>,
    forget: Option<(bool, String)>,
    balance: Option<(std::time::Instant, Option<String>)>,
    balance_loading: bool,
    quoting: bool,
    queue: ArchiveQueue,
    epoch: Arc<()>,
    storage_error: Option<String>,
    unreadable: bool,
}
impl Default for Sources {
    fn default() -> Self {
        let loaded = Preferences::load();
        let unreadable = loaded.is_err();
        let mut prefs = loaded.unwrap_or_default();
        let mut queue = ArchiveQueue::default();
        for kept in prefs.pending.drain(..) {
            queue.restore(kept);
        }
        Self {
            account: 0,
            preview: Preview::default(),
            prefs,
            endpoint: None,
            forget: None,
            balance: None,
            balance_loading: false,
            quoting: false,
            queue,
            epoch: Arc::new(()),
            storage_error: unreadable.then(|| {
                "Cannot read the site archive queue. The original file is unchanged.".into()
            }),
            unreadable,
        }
    }
}
impl Drop for Sources {
    fn drop(&mut self) {
        if let Some(stop) = &self.preview.stop {
            stop.store(true, Ordering::Release);
        }
    }
}
impl Sources {
    pub(super) fn leave_review(&mut self) -> bool {
        self.preview.remove = false;
        self.preview.choice.take().is_some()
    }

    pub(super) fn account_changed(&mut self) {
        self.account = self.account.wrapping_add(1);
        if let Some(stop) = &self.preview.stop {
            stop.store(true, Ordering::Release);
        }
        self.preview.clear_choice();
        self.balance = None;
        self.preview.notice = "Account changed. Refresh the choices before authorizing.".into();
        self.queue.account_changed();
        self.persist();
    }
    pub(super) fn unfinished(&self) -> usize {
        self.queue
            .entries()
            .iter()
            .filter(|entry| {
                !matches!(
                    entry.state,
                    JobState::Failed | JobState::Complete | JobState::Review
                )
            })
            .count()
    }
    pub(super) fn limits(&self) -> [usize; 2] {
        [self.prefs.jobs, self.prefs.workers]
    }
    pub(super) fn stop_reading(&mut self) {
        if self.preview.reading
            && let Some(stop) = &self.preview.stop
        {
            stop.store(true, Ordering::Release);
            self.preview = Preview::default();
        }
    }
    pub(super) fn busy(&self) -> bool {
        self.queue.busy() || self.preview.stop.is_some()
    }
    fn persist(&mut self) -> bool {
        if self.unreadable {
            return false;
        }
        self.prefs.pending = self.queue.kept();
        self.storage_error = self.prefs.save().err().map(|_| {
            "Could not save the archive queue. Check profile permissions and disk space.".into()
        });
        self.storage_error.is_none()
    }
}
#[derive(Default)]
struct Preview {
    gallery: String,
    lists: [Option<Listing>; 2],
    asked: [bool; 2],
    choice: Option<(usize, usize)>,
    reading: bool,
    remove: bool,
    stop: Option<Arc<AtomicBool>>,
    notice: String,
    saved: Option<Gallery>,
    failed: bool,
}
impl Preview {
    fn clear_choice(&mut self) {
        self.lists = [None, None];
        self.asked = [false; 2];
        self.choice = None;
        self.remove = false;
    }
    fn error(&mut self, message: String) {
        self.choice = None;
        self.remove = false;
        self.failed = true;
        self.notice = message;
    }
}
enum Work {
    Preview(Source),
    Extract(Gallery),
    Bot(Bot, BotAction),
}
enum Answer {
    Preview(usize, Box<Listing>),
    Pages(Gallery),
    Message(String),
}
impl Work {
    fn run(self, book: &Gallery, stop: &Arc<AtomicBool>) -> anyhow::Result<Answer> {
        anyhow::ensure!(!stop.load(Ordering::Acquire), "Stopped locally.");
        match self {
            Self::Preview(source) => {
                let slot = usize::from(matches!(source, Source::Torrents));
                let flag = stop.clone();
                net::connection::until(
                    move || flag.load(Ordering::Acquire),
                    || provider::preview(book, source),
                )
                .map(|list| Answer::Preview(slot, Box::new(list)))
            }
            Self::Extract(saved) => provider::extract(&saved, stop).map(Answer::Pages),
            Self::Bot(bot, action) => Ok(Answer::Message(match action {
                BotAction::Key => {
                    bot.prompt()?;
                    if cfg!(target_os = "macos") {
                        format!("Key saved for {} on this Mac.", bot.label())
                    } else {
                        format!(
                            "Key saved for {} in Windows Credential Manager.",
                            bot.label()
                        )
                    }
                }
                BotAction::Forget => {
                    bot.forget()?;
                    format!("Key removed for {}.", bot.label())
                }
                BotAction::Balance => format!("{} · Balance: {} GP", bot.label(), bot.balance()?),
                BotAction::CheckIn => match bot.check_in()? {
                    CheckIn::Already => "Already checked in today.".into(),
                    CheckIn::Received { reward, balance } => {
                        format!("Checked in · +{reward} GP · Balance: {balance} GP")
                    }
                },
                BotAction::Quote => {
                    return bot
                        .preview(book)
                        .map(|list| Answer::Preview(0, Box::new(list)));
                }
            })),
        }
    }
}

#[cfg(target_os = "macos")]
fn system_open(link: &str) -> bool {
    std::process::Command::new("/usr/bin/open")
        .arg(link)
        .status()
        .is_ok_and(|status| status.success())
}

#[cfg(windows)]
fn system_open(link: &str) -> bool {
    use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};
    let wide = |text: &str| text.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (verb, file) = (wide("open"), wide(link));
    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            file.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    result as usize > 32
}

impl Desk {
    fn open_magnet(&mut self, link: String, cx: &mut Context<Self>) {
        let Some(book) = self.active.clone() else {
            return;
        };
        if !copy_text(&link, cx) {
            self.sources.preview.notice = CLIPBOARD_BUSY.into();
            return;
        }
        let shown = book.url.clone();
        self.sources.queue.keep_torrent(book, link.clone());
        self.sources.persist();
        let opening = link.clone();
        let job = cx.background_spawn(async move { provider::open_torrent(&opening, system_open) });
        cx.spawn(async move |view, cx| {
            let accepted = job.await;
            let _ = view.update(cx, |s, cx| {
                s.sources.queue.torrent_opened(&link, accepted);
                s.sources.persist();
                if s.sources.preview.gallery == shown {
                    s.sources.preview.notice = s.translated(if accepted {
                        "Opened in your torrent app"
                    } else {
                        "No torrent app found. The link is copied."
                    });
                }
                cx.notify();
            });
        })
        .detach();
    }
    pub(super) fn restore_archives(&mut self) {
        let finished: Vec<_> = self
            .sources
            .queue
            .entries()
            .iter()
            .filter(|e| e.state == JobState::Complete)
            .map(|e| (e.book.clone(), e.saved.clone(), e.pages.clone()))
            .collect();
        for (book, saved, pages) in finished {
            let known = |g: &Gallery| self.lib.entries.iter().any(|e| e.url == g.url);
            let missing_pages = pages.as_ref().is_some_and(|g| !known(g));
            let missing_saved = saved.as_ref().is_some_and(|g| !known(g));
            if let Some(pages) = pages.filter(|_| missing_pages) {
                self.lib.keep(&pages);
                self.save();
            }
            if let Some(saved) = saved.filter(|_| missing_saved) {
                self.archive_saved(&book, &saved);
            }
        }
    }
    fn archives_writable(&mut self) -> bool {
        if self.settings.changing_account() {
            self.status = "Wait for the account change to finish.".into();
            false
        } else if self.storage.moving() {
            self.status = "Wait for storage migration before changing archive files.".into();
            false
        } else {
            true
        }
    }
    pub(super) fn step_archive_limit(&mut self, jobs: bool, delta: i32, cx: &mut Context<Self>) {
        let prefs = &mut self.sources.prefs;
        let field = if jobs {
            &mut prefs.jobs
        } else {
            &mut prefs.workers
        };
        *field = field.saturating_add_signed(delta as isize).clamp(1, 4);
        if self.sources.persist() {
            self.pump_archives(cx);
        }
    }
    fn resume_archives(&mut self, id: Option<u64>, cx: &mut Context<Self>) {
        if self.archives_writable() && self.sources.persist() {
            self.sources.queue.resume(id);
            self.pump_archives(cx);
        }
    }
    fn pump_archives(&mut self, cx: &mut Context<Self>) {
        if self.storage.moving() || self.sources.storage_error.is_some() {
            return;
        }
        while let Some(mut task) = self.sources.queue.next_job(self.sources.prefs.jobs) {
            let epoch = self.sources.epoch.clone();
            let id = task.id;
            let workers = self.sources.prefs.workers;
            let (tx, rx) = async_channel::bounded(8);
            let job = cx.background_spawn(async move {
                let result = task.run(workers, |progress| {
                    let _ = tx.try_send(progress);
                });
                drop(tx);
                (task, result)
            });
            cx.spawn(async move |view, cx| {
                let mut shown: Option<std::time::Instant> = None;
                while let Ok(progress) = rx.recv().await {
                    let due = shown.is_none_or(|at| at.elapsed().as_millis() >= 250);
                    if due {
                        shown = Some(std::time::Instant::now());
                    }
                    let _ = view.update(cx, |s, cx| {
                        if Arc::ptr_eq(&epoch, &s.sources.epoch) {
                            s.sources.queue.progress(id, progress);
                            if matches!(progress, provider::Progress::Paid) {
                                s.sources.persist();
                            }
                            if due {
                                cx.notify();
                            }
                        }
                    });
                }
                let (task, result) = job.await;
                let _ = view.update(cx, |s, cx| {
                    if !Arc::ptr_eq(&epoch, &s.sources.epoch) {
                        return;
                    }
                    s.sources.queue.finish(task, result);
                    s.apply_archive_result(id);
                    s.sources.persist();
                    s.pump_archives(cx);
                    cx.notify();
                });
            })
            .detach();
        }
    }
    fn apply_archive_result(&mut self, id: u64) {
        let Some(entry) = self.sources.queue.entries().iter().find(|e| e.id == id) else {
            self.status =
                "Site task canceled locally. Check provider status before submitting again.".into();
            return;
        };
        self.status = "Site archive of “{title}”. {message}"
            .replace("{message}", &entry.message)
            .replace("{title}", &entry.book.title);
        if entry.saved.is_none() && entry.pages.is_none() {
            return;
        }
        let original = entry.book.clone();
        let archive = entry.saved.clone();
        if let Some(pages) = &entry.pages {
            self.lib.keep(pages);
        }
        if let Some(saved) = archive {
            self.archive_saved(&original, &saved);
        } else {
            self.save();
        }
        self.refresh_offline();
        self.invalidate();
    }
    fn start_source(&mut self, work: Work, cx: &mut Context<Self>) {
        let Some(book) = self.active.clone() else {
            return;
        };
        if self.sources.preview.stop.is_some() || !self.archives_writable() {
            return;
        }
        if !matches!(work, Work::Bot(..)) {
            self.sources.endpoint = None;
        }
        self.sources.forget = None;
        let stop = Arc::new(AtomicBool::new(false));
        let notice = match work {
            Work::Preview(_) => "Loading provider choices…",
            Work::Extract(_) => "Extracting verified pages…",
            Work::Bot(_, BotAction::Key | BotAction::Forget) => {
                "Waiting for Windows Credential Manager…"
            }
            Work::Bot(..) => "Waiting for the selected bot…",
        };
        if self.sources.preview.gallery != book.url {
            self.sources.preview = Preview {
                gallery: book.url.clone(),
                ..Default::default()
            };
        }
        let state = &mut self.sources.preview;
        state.stop = Some(stop.clone());
        state.notice = notice.into();
        state.failed = false;
        state.reading = matches!(work, Work::Preview(_));
        if !state.reading {
            state.choice = None;
            state.remove = false;
        }
        let flag = stop.clone();
        let job = cx.background_spawn(async move { work.run(&book, &flag) });
        cx.spawn(async move |view, cx| {
            let answer = job.await;
            let _ = view.update(cx, |s, cx| {
                let state = &mut s.sources.preview;
                if !state.stop.as_ref().is_some_and(|f| Arc::ptr_eq(&stop, f)) {
                    return;
                }
                state.stop = None;
                let mut listed = false;
                match answer {
                    Ok(Answer::Preview(..)) if stop.load(Ordering::Acquire) => {
                        state.notice = "Stopped. No download or charge requested.".into()
                    }
                    Ok(Answer::Preview(slot, list)) => {
                        listed = true;
                        // A torrent lookup must not change a choice or announce that
                        // the whole book is unavailable when only torrents are absent.
                        state.notice.clear();
                        state.lists[slot] = Some(*list);
                    }
                    Ok(Answer::Message(message)) => state.notice = message,
                    Ok(Answer::Pages(book)) => {
                        state.saved = Some(book.clone());
                        state.notice = "Pages added to Library. Original archive retained.".into();
                        s.lib.keep(&book);
                        s.refresh_offline();
                        s.invalidate();
                        s.save();
                    }
                    Err(e) if state.reading => {
                        // A failed lookup for another source cannot dismiss an open price review.
                        state.failed = true;
                        state.notice = e.to_string();
                    }
                    Err(e) => state.error(e.to_string()),
                }
                if s.active
                    .as_ref()
                    .is_none_or(|g| g.url != s.sources.preview.gallery)
                {
                    s.status.clone_from(&s.sources.preview.notice);
                } else if listed && s.community.pane.tab == koma_desktop::book::BookTab::Download {
                    s.load_offers(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }
    pub(super) fn load_offers(&mut self, cx: &mut Context<Self>) {
        let Some(g) = self.active.clone().filter(|g| g.site != Site::Local) else {
            return;
        };
        if g.site == Site::Nh && self.settings.signed_out(Site::Nh) {
            return;
        }
        if self.sources.preview.stop.is_some() {
            return;
        }
        if self.sources.preview.gallery != g.url {
            self.sources.preview = Preview {
                gallery: g.url,
                ..Default::default()
            };
        }
        let Some(slot) = self.sources.preview.asked.iter().position(|asked| !asked) else {
            return;
        };
        self.sources.preview.asked[slot] = true;
        let source = if slot == 0 {
            Source::Archives
        } else {
            Source::Torrents
        };
        self.start_source(Work::Preview(source), cx);
    }
    fn begin_source_save(&mut self, slot: usize, index: usize, cx: &mut Context<Self>) {
        if !self.archives_writable() {
            return;
        }
        let folder = self.downloads_dir();
        let tags = self.lib.transfer_options.tags_in_zip;
        let state = &mut self.sources.preview;
        if state.choice != Some((slot, index))
            || self.active.as_ref().is_none_or(|g| g.url != state.gallery)
        {
            return;
        }
        let Some(list) = state.lists[slot].take() else {
            return;
        };
        let result = list
            .job(index, &folder, tags)
            .and_then(|job| self.sources.queue.add(job, state.remove));
        if let Err(e) = result {
            state.error(e.to_string());
            return;
        }
        state.clear_choice();
        state.notice = "Site task added.".into();
        if self.sources.persist() {
            self.pump_archives(cx);
        } else {
            self.sources.queue.pause(None);
        }
    }
    pub(super) fn archive_balance(&self, url: &str) -> Option<Div> {
        let state = &self.sources.preview;
        let balance = state.lists[0]
            .as_ref()
            .filter(|_| state.gallery == url)?
            .balance();
        (!balance.is_empty()).then(|| {
            meta(balance.to_owned(), self.theme())
                .max_w(relative(0.45))
                .truncate()
        })
    }
    fn offer_row(
        &self,
        slot: usize,
        index: usize,
        offer: &provider::Offer,
        cx: &Context<Self>,
    ) -> Div {
        let outdated = "Outdated torrent · May not match this gallery version";
        let mut actions = row().min_w_0().gap(px(14.));
        if let Some(link) = offer.magnet() {
            let copied = link.clone();
            actions = actions.child(self.button(
                cx,
                format!("source-copy-{slot}-{index}"),
                ButtonKind::Quiet,
                "Copy link",
                move |s, _, cx| {
                    s.sources.preview.notice =
                        copy_magnet(&copied, |text| copy_text(text, cx), CLIPBOARD_BUSY).into();
                },
            ));
            actions = actions.child(self.button(
                cx,
                format!("source-magnet-{slot}-{index}"),
                ButtonKind::Quiet,
                "Open in torrent app",
                move |s, _, cx| s.open_magnet(link.clone(), cx),
            ));
        }
        actions = actions.child(self.button(
            cx,
            format!("source-review-{slot}-{index}"),
            ButtonKind::Quiet,
            "Choose",
            move |s, _, _| {
                s.sources.preview.choice = Some((slot, index));
                s.sources.preview.remove = false;
            },
        ));
        let detail = if offer.outdated {
            format!("{} · {}", offer.detail, self.tr(outdated))
        } else {
            offer.detail.clone()
        };
        self.way(offer.title.clone(), detail, actions.into_any_element())
    }

    pub(super) fn source_review(&self, g: &Gallery, cx: &Context<Self>) -> Option<Div> {
        let state = &self.sources.preview;
        if state.gallery != g.url {
            return None;
        }
        let (slot, index) = state.choice?;
        let offer = state.lists[slot].as_ref()?.offers().get(index)?;
        let t = self.theme();
        let mut item = column().gap(px(8.));
        if offer.outdated {
            item = item.child(
                meta("Outdated torrent · May not match this gallery version", t)
                    .text_color(rgb(t.amber)),
            );
        }
        item = item.child(
            meta(
                format!(
                    "{} · {}. {}",
                    g.site.host(),
                    g.title,
                    self.tr(
                        "The selected provider may charge your account. Existing ZIPs stay unchanged."
                    )
                ),
                t,
            )
            .text_color(rgb(t.amber)),
        );
        if offer.archive() {
            for (remove, id, label) in [
                (false, "source-retain", "Extract and keep new archive"),
                (true, "source-remove", "Extract and remove new archive"),
            ] {
                item = item.child(self.check(
                    cx,
                    id,
                    label,
                    state.remove == remove,
                    move |s, _, _| s.sources.preview.remove = remove,
                ));
            }
            if state.remove {
                item = item.child(
                    meta(
                        "The new archive will be discarded only after every extracted page passes verification.",
                        t,
                    )
                    .text_color(rgb(t.coral)),
                );
            }
        }
        let authorize = self
            .tr(offer.authorization())
            .replace("{price}", offer.archive_price().unwrap_or_default());
        Some(
            column()
                .h_full()
                .min_h_0()
                .gap(px(8.))
                .child(
                    row()
                        .flex_shrink_0()
                        .flex_wrap()
                        .child(title(self.translated(&offer.title)))
                        .child(meta(self.translated(&offer.detail), t)),
                )
                .child(
                    div()
                        .id("source-terms")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .child(item),
                )
                .child(
                    row()
                        .flex_shrink_0()
                        .gap(px(16.))
                        .pt(px(8.))
                        .border_t_1()
                        .border_color(rgb(t.rule))
                        .child(self.button(
                            cx,
                            "source-authorize",
                            ButtonKind::Primary,
                            authorize,
                            move |s, _, cx| s.begin_source_save(slot, index, cx),
                        ))
                        .child(self.button(
                            cx,
                            "source-decline",
                            ButtonKind::Quiet,
                            "Decline",
                            |s, _, _| {
                                s.sources.leave_review();
                            },
                        )),
                ),
        )
    }
    pub(super) fn source_actions(&self, g: &Gallery, cx: &Context<Self>) -> AnyElement {
        let local = g.site == Site::Local;
        if local
            && !(g.url.contains("-site.") && (g.url.ends_with(".zip") || g.url.ends_with(".cbz")))
        {
            return div().into_any_element();
        }
        let t = self.theme();
        let state = &self.sources.preview;
        let current = state.gallery == g.url;
        let loading = current && state.stop.is_some();
        let mut panel = column()
            .gap(px(4.))
            .child(self.archive_rows(Some(&g.url), cx));
        if g.site == Site::Nh && self.settings.signed_out(Site::Nh) {
            // Public pages are downloadable without a site archive session.
            return panel
                .child(
                    row()
                        .gap(px(16.))
                        .child(
                            meta("Site archives and torrents require an account.", t)
                                .flex_1()
                                .min_w_0(),
                        )
                        .child(self.button(
                            cx,
                            "source-sign-in",
                            ButtonKind::Quiet,
                            "Sign in to nhentai",
                            |s, _, _| s.sign_in(Site::Nh),
                        )),
                )
                .into_any_element();
        }
        if local {
            let saved = g.clone();
            panel = panel.child(self.button(
                cx,
                "source-extract-local",
                ButtonKind::Secondary,
                "Extract pages and keep archive",
                move |s, _, cx| s.start_source(Work::Extract(saved.clone()), cx),
            ));
        } else {
            for (slot, label, detail) in [
                (
                    0,
                    "Archive from the site",
                    "One ZIP, paid with your account",
                ),
                (1, "Torrent", "Saved for your torrent app"),
            ] {
                let list = state.lists[slot].as_ref().filter(|_| current);
                if let Some(list) = list
                    && !list.offers().is_empty()
                {
                    let preferred = list.preferred(self.lib.transfer_options.archive_original);
                    for index in preferred
                        .into_iter()
                        .chain((0..list.offers().len()).filter(|i| Some(*i) != preferred))
                    {
                        panel = panel.child(self.offer_row(slot, index, &list.offers()[index], cx));
                    }
                    continue;
                }
                let end = if list.is_some() {
                    meta("None available", t).into_any_element()
                } else if loading {
                    meta("Loading…", t).into_any_element()
                } else {
                    self.button(
                        cx,
                        format!("source-offers-{slot}"),
                        ButtonKind::Quiet,
                        "Try again",
                        move |s, _, cx| {
                            s.sources.preview.asked[slot] = false;
                            s.load_offers(cx);
                        },
                    )
                };
                panel = panel.child(self.way(label, detail, end));
            }
            if g.site == Site::Ex {
                let set_up =
                    self.button(cx, "source-bot", ButtonKind::Quiet, "Set up", |s, w, cx| {
                        s.bot_settings(w, cx)
                    });
                panel = panel.child(self.way(
                    "Archive bot",
                    "A service you authorize fetches the archive",
                    set_up,
                ));
            }
        }
        if !current {
            return panel.into_any_element();
        }
        if self.sources.endpoint.is_some() {
            panel = panel.child(self.bot_controls(cx));
        }
        let mut status = row().w_full().min_h(px(40.)).child(
            told(state.notice.clone(), t)
                .flex_1()
                .min_w_0()
                .text_color(rgb(if state.failed { t.coral } else { t.second })),
        );
        if let Some(stop) = &state.stop
            && !stop.load(Ordering::Acquire)
        {
            status = status.child(self.button(
                cx,
                "source-stop",
                ButtonKind::Quiet,
                "Stop locally",
                |s, _, _| {
                    if let Some(stop) = &s.sources.preview.stop {
                        stop.store(true, Ordering::Release);
                        s.sources.preview.notice =
                            "Stopping locally. A submitted request cannot be undone.".into();
                    }
                },
            ));
        }
        panel = panel.child(status);
        if let Some(error) = &self.sources.storage_error {
            panel = panel.child(told(error.clone(), t).text_color(rgb(t.coral)));
        }
        if let Some(book) = &state.saved {
            let saved = book.clone();
            panel = panel.child(self.button(
                cx,
                "source-read",
                ButtonKind::Quiet,
                "Read saved book",
                move |s, w, cx| s.open_reader(saved.clone(), 1, w, cx),
            ));
        }
        panel.into_any_element()
    }
}
