use super::*;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{ErrorKind, Write},
};

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Preferences {
    pub jobs: usize,
    pub workers: usize,
    pub endpoint: String,
    pub home: bool,
    pub direct: bool,
    pub checkins: HashMap<String, u64>,
    pub pending: Vec<KeptArchive>,
}
impl Preferences {
    fn path() -> PathBuf {
        root().join("site-archives.json")
    }
    pub fn load() -> anyhow::Result<Self> {
        let mut prefs: Self = match fs::read(Self::path()) {
            Ok(data) => serde_json::from_slice(&data)?,
            Err(e) if e.kind() == ErrorKind::NotFound => Self::default(),
            Err(e) => return Err(e.into()),
        };
        prefs.jobs = prefs.jobs.clamp(1, 4);
        prefs.workers = prefs.workers.clamp(1, 4);
        Ok(prefs)
    }
    pub fn save(&self) -> anyhow::Result<()> {
        fs::create_dir_all(root())?;
        let mut file = tempfile::NamedTempFile::new_in(root())?;
        file.write_all(&serde_json::to_vec(self)?)?;
        file.as_file().sync_all()?;
        file.persist(Self::path())?;
        Ok(())
    }
    pub fn protocol(&self) -> Protocol {
        if self.home {
            Protocol::ArchiveAtHome
        } else {
            Protocol::EhArBot
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum BotAction {
    Key,
    Forget,
    Balance,
    CheckIn,
    Quote,
}

impl Desk {
    pub(super) fn bot_settings(&mut self, w: &Window, cx: &mut Context<Self>) {
        let field = input::create(cx, "HTTPS bot endpoint");
        field.update(cx, |i, c| i.set(&self.sources.prefs.endpoint, w, c));
        self.sources.endpoint = Some(field);
        let url = self
            .active
            .as_ref()
            .map(|g| g.url.clone())
            .unwrap_or_default();
        if self.sources.preview.gallery != url {
            self.sources.preview = Preview {
                gallery: url,
                ..Default::default()
            };
        }
    }
    pub(super) fn bot_action(&mut self, action: BotAction, cx: &mut Context<Self>) {
        if self.sources.preview.stop.is_some() || !self.archives_writable() {
            return;
        }
        let Some(field) = &self.sources.endpoint else {
            return;
        };
        let endpoint = field.read(cx).content.trim().to_owned();
        let prefs = &mut self.sources.prefs;
        let bot = match Bot::new(prefs.protocol(), &endpoint, !prefs.direct) {
            Ok(api) => api,
            Err(e) => {
                self.sources.preview.error(e.to_string());
                return;
            }
        };
        prefs.endpoint = endpoint;
        let label = bot.label();
        if matches!(action, BotAction::CheckIn) && !bot.reserve_check_in(&mut prefs.checkins) {
            self.sources.preview.error("Check-in already attempted today (UTC). Check your balance before trying another day.".into());
            return;
        }
        if !self.sources.persist() {
            if matches!(action, BotAction::CheckIn) {
                self.sources.prefs.checkins.remove(&label);
            }
            return;
        }
        self.start_source(Work::Bot(bot, action), cx);
    }
    pub(super) fn bot_controls(&self, cx: &Context<Self>) -> AnyElement {
        let Some(field) = &self.sources.endpoint else {
            return div().into_any_element();
        };
        let prefs = &self.sources.prefs;
        let t = self.theme();
        let protocols = [
            (false, "bot-eh", Protocol::EhArBot),
            (true, "bot-home", Protocol::ArchiveAtHome),
        ];
        let kind = self.segmented(
            cx,
            "bot-protocol",
            &protocols.map(|(_, _, protocol)| protocol.name().into()),
            usize::from(prefs.home),
            |s, i, _, _| {
                s.sources.prefs.home = i == 1;
                s.sources.preview.clear_choice();
            },
        );
        let route = setting_row(
            "Use app proxy settings",
            "",
            self.switch(
                cx,
                "bot-route",
                "Use app proxy settings",
                !prefs.direct,
                |s, _, _| {
                    s.sources.prefs.direct = !s.sources.prefs.direct;
                    s.sources.preview.clear_choice();
                },
            ),
            t,
        );
        let mut controls = row().flex_wrap();
        for (id, label, action) in [
            ("key", "Save key in Windows", BotAction::Key),
            ("balance", "Check balance", BotAction::Balance),
            ("daily", "Check in today", BotAction::CheckIn),
            ("quote", "Estimate archive cost", BotAction::Quote),
        ] {
            controls = controls.child(self.button(
                cx,
                format!("bot-{id}"),
                ButtonKind::Secondary,
                label,
                move |s, _, cx| s.bot_action(action, cx),
            ));
        }
        controls = controls.child(self.button(
            cx,
            "bot-forget",
            ButtonKind::Quiet,
            "Forget key…",
            |s, _, cx| {
                if let Some(field) = &s.sources.endpoint {
                    s.sources.forget =
                        Some((s.sources.prefs.home, field.read(cx).content.to_string()));
                }
            },
        ));
        if let Some((home, endpoint)) = &self.sources.forget
            && *home == prefs.home
            && field.read(cx).content.as_ref() == endpoint.as_str()
        {
            controls = controls.child(self.button(
                cx,
                "bot-forget-confirm",
                ButtonKind::Danger,
                "Remove this key from Windows",
                |s, _, cx| {
                    if let Some((home, endpoint)) = s.sources.forget.take()
                        && home == s.sources.prefs.home
                        && s.sources
                            .endpoint
                            .as_ref()
                            .is_some_and(|f| f.read(cx).content.as_ref() == endpoint.as_str())
                    {
                        s.bot_action(BotAction::Forget, cx);
                    }
                },
            ));
        }
        column().gap(px(8.)).child(meta("Use only an authorized bot. Its key is separate from gallery login. Enter an HTTPS service address, never a key, here.",t)).child(setting_row("Archive bot","",kind,t)).child(route).child(field.clone()).child(controls).into_any_element()
    }
    pub(super) fn archive_rows(&self, filter: Option<&str>, cx: &Context<Self>) -> AnyElement {
        use JobState::*;
        let t = self.theme();
        let mut panel = column().w_full().gap(px(8.)).flex_none();
        let queue = self.sources.queue.entries();
        if let Some(url) = filter
            && !queue.iter().any(|e| e.book.url == url)
        {
            return panel.into_any_element();
        }
        let mut header = row()
            .w_full()
            .min_h(px(40.))
            .flex_wrap()
            .px(px(12.))
            .child(heading("Site archives", 15.));
        if queue.iter().any(|e| matches!(e.state, Queued | Running)) {
            header = header.child(self.button(
                cx,
                "archives-pause",
                ButtonKind::Secondary,
                "Pause all site tasks",
                |s, _, _| s.sources.queue.pause(None),
            ));
        }
        if queue.iter().any(|e| e.state == Paused) {
            header = header.child(self.button(
                cx,
                "archives-resume",
                ButtonKind::Secondary,
                "Resume paused site tasks",
                |s, _, cx| s.resume_archives(None, cx),
            ));
        }
        panel = panel.child(header);
        if let Some(error) = &self.sources.storage_error {
            panel = panel.child(told(error.clone(), t).text_color(rgb(t.coral)));
        }
        if queue.is_empty() {
            panel=panel.child(meta("Choose a site archive or torrent in gallery details. These limits do not affect gallery downloads.",t));
        }
        for entry in queue
            .iter()
            .filter(|e| filter.is_none_or(|url| url == e.book.url))
        {
            let id = entry.id;
            let state = match entry.state {
                Queued => "Queued",
                Running => "Active",
                Paused => "Paused",
                Pausing => "Pausing",
                Resetting => "Stopping for account change",
                Canceling => "Stopping locally",
                Failed => "Failed",
                Review => "Review required",
                Complete => "Complete",
            };
            let mut actions = row()
                .flex_wrap()
                .min_h(px(40.))
                .max_w_full()
                .min_w(px(184.))
                .justify_end();
            if matches!(entry.state, Queued | Running) {
                actions = actions.child(self.button(
                    cx,
                    format!("archive-pause-{id}"),
                    ButtonKind::Secondary,
                    "Pause",
                    move |s, _, _| s.sources.queue.pause(Some(id)),
                ));
            } else if matches!(entry.state, Paused | Failed) {
                actions = actions.child(self.button(
                    cx,
                    format!("archive-resume-{id}"),
                    ButtonKind::Secondary,
                    if entry.state == Failed {
                        "Retry existing link"
                    } else {
                        "Resume"
                    },
                    move |s, _, cx| s.resume_archives(Some(id), cx),
                ));
            }
            if matches!(entry.state, Failed | Review) && self.sources.preview.stop.is_none() {
                let book = entry.book.clone();
                actions = actions.child(self.button(
                    cx,
                    format!("archive-reselect-{id}"),
                    ButtonKind::Secondary,
                    "Review sources / re-unlock",
                    move |s, w, cx| {
                        if s.sources.preview.stop.is_some() {
                            return;
                        }
                        s.open_book_at(&book, w, cx);
                        s.sources.endpoint = None;
                        s.sources.preview = Preview {
                            gallery: book.url.clone(),
                            ..Default::default()
                        };
                        s.open_tab(koma_desktop::book::BookTab::Download, w, cx);
                    },
                ));
            }
            if let Some(saved) = entry
                .pages
                .as_ref()
                .or(entry.saved.as_ref())
                .and_then(|book| self.lib.entries.iter().find(|g| g.url == book.url))
            {
                let saved = saved.clone();
                actions = actions.child(self.button(
                    cx,
                    format!("archive-read-{id}"),
                    ButtonKind::Secondary,
                    "Read saved book",
                    move |s, w, cx| s.open_reader(saved.clone(), 1, w, cx),
                ));
            }
            if entry.state != Canceling {
                actions = actions.child(self.button(
                    cx,
                    format!("archive-stop-{id}"),
                    ButtonKind::Quiet,
                    if matches!(entry.state, Review | Complete) {
                        "Dismiss"
                    } else {
                        "Cancel locally"
                    },
                    move |s, _, cx| {
                        s.sources.queue.cancel(id);
                        s.sources.persist();
                        s.pump_archives(cx);
                    },
                ));
            }
            let tone = match entry.state {
                Failed if self.sources.preview.stop.is_none() => t.coral,
                Review if self.sources.preview.stop.is_none() => t.amber,
                Running => t.blue,
                _ => t.second,
            };
            panel = panel.child(
                row()
                    .flex_wrap()
                    .w_full()
                    .min_h(px(56.))
                    .px(px(12.))
                    .py(px(6.))
                    .border_b_1()
                    .border_color(rgb(t.rule))
                    .child(
                        column()
                            .flex_1()
                            .min_w(px(180.))
                            .child(title(entry.book.title.clone()).truncate())
                            .child(
                                meta(
                                    format!(
                                        "{} · {}",
                                        entry.offer,
                                        self.translated(&entry.message)
                                    ),
                                    t,
                                )
                                .truncate(),
                            ),
                    )
                    .child(
                        meta(state, t)
                            .w(px(120.))
                            .flex_none()
                            .truncate()
                            .text_color(rgb(tone)),
                    )
                    .child(actions),
            );
        }
        if !queue.is_empty() {
            panel=panel.child(meta("Local controls never refund a charge or cancel an external submission. Use the provider session choice to invalidate links.",t));
        }
        panel.into_any_element()
    }
}
