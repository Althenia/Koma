use super::*;
use net::sources::{
    self as provider, ArchiveQueue, Bot, CheckIn, JobState, Listing, Protocol, Source,
};
use std::sync::atomic::{AtomicBool, Ordering};
mod panel;
use panel::{BotAction, Preferences};

pub(super) struct Sources {
    preview: Preview,
    prefs: Preferences,
    endpoint: Option<Entity<input::TextInput>>,
    forget: Option<(bool, String)>,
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
        for (book, name) in prefs.pending.drain(..) {
            queue.restore(book, name);
        }
        Self {
            preview: Preview::default(),
            prefs,
            endpoint: None,
            forget: None,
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
    pub(super) fn account_changed(&mut self) {
        if let Some(stop) = &self.preview.stop {
            stop.store(true, Ordering::Release);
        }
        self.preview.clear_choice();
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
    pub(super) fn busy(&self) -> bool {
        self.queue.busy() || self.preview.stop.is_some()
    }
    fn persist(&mut self) -> bool {
        if self.unreadable {
            return false;
        }
        self.prefs.pending = self
            .queue
            .entries()
            .iter()
            .filter(|e| e.state != JobState::Complete)
            .map(|e| (e.book.clone(), e.offer.clone()))
            .collect();
        self.storage_error = self.prefs.save().err().map(|_| {
            "Could not save the archive queue. Check profile permissions and disk space.".into()
        });
        self.storage_error.is_none()
    }
}
#[derive(Default)]
struct Preview {
    gallery: String,
    listing: Option<Listing>,
    choice: Option<usize>,
    remove: bool,
    stop: Option<Arc<AtomicBool>>,
    notice: String,
    saved: Option<Gallery>,
    failed: bool,
}
impl Preview {
    fn clear_choice(&mut self) {
        self.listing = None;
        self.choice = None;
        self.remove = false;
    }
    fn error(&mut self, message: String) {
        self.clear_choice();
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
    Preview(Box<Listing>),
    Pages(Gallery),
    Message(String),
}
impl Work {
    fn run(self, book: &Gallery, stop: &AtomicBool) -> anyhow::Result<Answer> {
        anyhow::ensure!(!stop.load(Ordering::Acquire), "Stopped locally.");
        match self {
            Self::Preview(source) => provider::preview(book, source)
                .map(Box::new)
                .map(Answer::Preview),
            Self::Extract(saved) => provider::extract(&saved, stop).map(Answer::Pages),
            Self::Bot(bot, action) => Ok(Answer::Message(match action {
                BotAction::Key => {
                    bot.prompt()?;
                    if cfg!(target_os = "macos") {
                        format!("Key saved for {} in macOS Keychain.", bot.label())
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
                BotAction::Quote => return bot.preview(book).map(Box::new).map(Answer::Preview),
            })),
        }
    }
}

impl Desk {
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
                while let Ok(progress) = rx.recv().await {
                    let _ = view.update(cx, |s, cx| {
                        if Arc::ptr_eq(&epoch, &s.sources.epoch) {
                            s.sources.queue.progress(id, progress);
                            cx.notify();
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
        self.status = format!("{} · {}", entry.book.title, entry.message);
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
        self.sources.preview = Preview {
            gallery: book.url.clone(),
            stop: Some(stop.clone()),
            notice: notice.into(),
            ..Default::default()
        };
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
                match answer {
                    Ok(Answer::Preview(_)) if stop.load(Ordering::Acquire) => {
                        state.notice = "Stopped. No download or charge requested.".into()
                    }
                    Ok(Answer::Preview(list)) => {
                        state.notice = if list.offers().is_empty() {
                            "No available files for this gallery."
                        } else {
                            "Review the source and price before submitting."
                        }
                        .into();
                        state.listing = Some(*list);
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
                    Err(e) => state.error(e.to_string()),
                }
                if s.active
                    .as_ref()
                    .is_none_or(|g| g.url != s.sources.preview.gallery)
                {
                    s.status.clone_from(&s.sources.preview.notice);
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn begin_source_save(&mut self, index: usize, cx: &mut Context<Self>) {
        if !self.archives_writable() {
            return;
        }
        let folder = self.downloads_dir();
        let state = &mut self.sources.preview;
        if state.choice != Some(index)
            || self.active.as_ref().is_none_or(|g| g.url != state.gallery)
        {
            return;
        }
        let Some(list) = state.listing.take() else {
            return;
        };
        let result = list
            .job(index, &folder)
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
    pub(super) fn source_actions(&self, g: &Gallery, cx: &Context<Self>) -> AnyElement {
        let local = g.site == Site::Local;
        if local
            && !(g.url.contains("-site.") && (g.url.ends_with(".zip") || g.url.ends_with(".cbz")))
        {
            return div().into_any_element();
        }
        let t = self.theme();
        let state = &self.sources.preview;
        let mut panel = column().gap_2().child(self.archive_rows(Some(&g.url), cx));
        if let Some(stop) = &state.stop {
            let mut status = row().flex_wrap().child(meta(state.notice.clone(), t));
            if !stop.load(Ordering::Acquire) {
                status = status.child(self.button(
                    cx,
                    "source-stop",
                    ButtonKind::Secondary,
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
            return panel.child(status).into_any_element();
        }
        let mut choices = row().flex_wrap();
        if local {
            let saved = g.clone();
            choices = choices.child(self.button(
                cx,
                "source-extract-local",
                ButtonKind::Secondary,
                "Extract pages and keep archive",
                move |s, _, cx| s.start_source(Work::Extract(saved.clone()), cx),
            ));
        } else {
            for (source, id, label) in [
                (Source::Archives, "source-archives", "Official archives"),
                (Source::Torrents, "source-torrents", "Torrents"),
            ] {
                choices = choices.child(self.button(
                    cx,
                    id,
                    ButtonKind::Secondary,
                    label,
                    move |s, _, cx| s.start_source(Work::Preview(source), cx),
                ));
            }
            if matches!(g.site, Site::Eh | Site::Ex) {
                choices = choices.child(self.button(
                    cx,
                    "source-bot",
                    ButtonKind::Secondary,
                    "Archive bot",
                    |s, w, cx| s.bot_settings(w, cx),
                ));
            }
        }
        if state.gallery != g.url {
            return panel.child(choices).into_any_element();
        }
        choices = choices.child(self.button(
            cx,
            "source-close",
            ButtonKind::Quiet,
            "Close",
            |s, _, _| {
                s.sources.preview = Preview::default();
                s.sources.endpoint = None;
                s.sources.forget = None;
            },
        ));
        panel = panel.child(choices);
        if self.sources.endpoint.is_some() && state.listing.is_none() {
            panel = panel.child(self.bot_controls(cx));
        }
        if !state.notice.is_empty() {
            panel = panel.child(
                meta(state.notice.clone(), t).text_color(rgb(if state.failed {
                    t.danger
                } else {
                    t.muted
                })),
            );
        }
        if let Some(error) = &self.sources.storage_error {
            panel = panel.child(meta(error.clone(), t).text_color(rgb(t.danger)));
        }
        if let Some(book) = &state.saved {
            let saved = book.clone();
            panel = panel.child(self.button(
                cx,
                "source-read",
                ButtonKind::Primary,
                "Read saved book",
                move |s, w, cx| s.open_reader(saved.clone(), 1, w, cx),
            ));
        }
        let Some(list) = &state.listing else {
            return panel.into_any_element();
        };
        if !list.balance().is_empty() {
            panel = panel.child(meta(list.balance().to_owned(), t));
        }
        for (index, offer) in list.offers().iter().enumerate() {
            if state.choice.is_some_and(|i| i != index) {
                continue;
            }
            let mut item = column()
                .gap_1()
                .border_t_1()
                .border_color(rgb(t.rule))
                .pt_2()
                .child(title(offer.title.clone()))
                .child(meta(offer.detail.clone(), t));
            if offer.outdated {
                item = item.child(
                    meta("Outdated torrent · May not match this gallery version", t)
                        .text_color(rgb(t.attention)),
                );
            }
            let mut actions = row().flex_wrap();
            if state.choice == Some(index) {
                item=item.child(meta(format!("{} · {}. The selected provider may charge your account. Existing ZIPs stay unchanged.",g.site.host(),g.title),t).text_color(rgb(t.attention)));
                if offer.archive() {
                    let mut retention = row().flex_wrap();
                    for (remove, id, label) in [
                        (false, "source-retain", "Extract and keep new archive"),
                        (true, "source-remove", "Extract and remove new archive"),
                    ] {
                        retention = retention.child(self.button(
                            cx,
                            id,
                            if state.remove == remove {
                                ButtonKind::Selected
                            } else {
                                ButtonKind::Secondary
                            },
                            label,
                            move |s, _, _| s.sources.preview.remove = remove,
                        ));
                    }
                    item = item.child(retention);
                    if state.remove {
                        item=item.child(meta("The new archive will be discarded only after every extracted page passes verification.",t).text_color(rgb(t.danger)));
                    }
                }
                actions = actions
                    .child(self.button(
                        cx,
                        "source-decline",
                        ButtonKind::Secondary,
                        "Decline",
                        |s, _, _| {
                            s.sources.preview.choice = None;
                            s.sources.preview.remove = false;
                        },
                    ))
                    .child(self.button(
                        cx,
                        "source-authorize",
                        ButtonKind::Primary,
                        offer.authorization(),
                        move |s, _, cx| s.begin_source_save(index, cx),
                    ));
            } else {
                actions = actions.child(self.button(
                    cx,
                    format!("source-review-{index}"),
                    ButtonKind::Secondary,
                    "Review",
                    move |s, _, _| s.sources.preview.choice = Some(index),
                ));
                if let Some(link) = offer.magnet() {
                    actions = actions.child(self.button(
                        cx,
                        format!("source-copy-{index}"),
                        ButtonKind::Quiet,
                        "Copy magnet",
                        move |s, _, cx| {
                            s.sources.preview.notice = if copy_text(&link, cx) {
                                "Magnet copied. No client was started."
                            } else {
                                CLIPBOARD_BUSY
                            }
                            .into();
                        },
                    ));
                }
            }
            panel = panel.child(item.child(actions));
        }
        panel.into_any_element()
    }
}
