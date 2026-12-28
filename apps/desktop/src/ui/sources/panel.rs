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
    pub pending: Vec<(Gallery, String)>,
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
        self.sources.preview = Preview::default();
        self.sources.preview.gallery = self
            .active
            .as_ref()
            .map(|g| g.url.clone())
            .unwrap_or_default();
    }
    fn bot_action(&mut self, action: BotAction, cx: &mut Context<Self>) {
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
        let mut types = row().flex_wrap();
        for (home, id, protocol) in [
            (false, "bot-eh", Protocol::EhArBot),
            (true, "bot-home", Protocol::ArchiveAtHome),
        ] {
            types = types.child(self.button(
                cx,
                id,
                if home == prefs.home {
                    ButtonKind::Selected
                } else {
                    ButtonKind::Secondary
                },
                protocol.name(),
                move |s, _, _| {
                    s.sources.prefs.home = home;
                    s.sources.preview.clear_choice();
                },
            ));
        }
        types = types.child(self.button(
            cx,
            "bot-route",
            ButtonKind::Secondary,
            if prefs.direct {
                "Bot: direct"
            } else {
                "Bot: use app proxy settings"
            },
            |s, _, _| {
                s.sources.prefs.direct = !s.sources.prefs.direct;
                s.sources.preview.clear_choice();
            },
        ));
        let mut actions = row().flex_wrap();
        for (id, label, action) in [
            ("key", "Save key in Windows", BotAction::Key),
            ("balance", "Check balance", BotAction::Balance),
            ("daily", "Check in today", BotAction::CheckIn),
            ("quote", "Estimate archive cost", BotAction::Quote),
        ] {
            actions = actions.child(self.button(
                cx,
                format!("bot-{id}"),
                ButtonKind::Secondary,
                label,
                move |s, _, cx| s.bot_action(action, cx),
            ));
        }
        actions = actions.child(self.button(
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
            actions = actions.child(self.button(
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
        column().gap_2().child(meta("Use only an authorized bot. Its key is separate from gallery login. Enter an HTTPS service address, never a key, here.",t)).child(types).child(field.clone()).child(actions).into_any_element()
    }
    pub(in crate::ui) fn archive_queue(&self, cx: &Context<Self>) -> AnyElement {
        self.archive_rows(None, cx)
    }
    pub(super) fn archive_rows(&self, filter: Option<&str>, cx: &Context<Self>) -> AnyElement {
        use JobState::*;
        let t = self.theme();
        let mut panel = column().gap_2().flex_none();
        let queue = self.sources.queue.entries();
        if let Some(url) = filter
            && !queue.iter().any(|e| e.book.url == url)
        {
            return panel.into_any_element();
        }
        let mut header = row().flex_wrap().child(heading("Site archives", 18.));
        if filter.is_none() {
            for (jobs, label, n) in [
                (true, "Concurrent jobs", self.sources.prefs.jobs),
                (false, "Page workers per job", self.sources.prefs.workers),
            ] {
                header = header.child(self.button(
                    cx,
                    format!("archive-limit-{jobs}"),
                    ButtonKind::Secondary,
                    format!("{label}: {n}"),
                    move |s, _, cx| {
                        let prefs = &mut s.sources.prefs;
                        let field = if jobs {
                            &mut prefs.jobs
                        } else {
                            &mut prefs.workers
                        };
                        *field = *field % 4 + 1;
                        if s.sources.persist() {
                            s.pump_archives(cx);
                        }
                    },
                ));
            }
        }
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
            panel = panel.child(meta(error.clone(), t).text_color(rgb(t.danger)));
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
            let mut actions = row().flex_wrap();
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
                    ButtonKind::Primary,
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
                actions=actions.child(self.button(cx,format!("archive-reselect-{id}"),ButtonKind::Secondary,"Review sources / re-unlock",move|s,w,cx|{
                    if s.sources.preview.stop.is_some(){return;}
                    s.details(book.clone(),w,cx);
                    s.sources.endpoint=None;
                    s.sources.preview=Preview{gallery:book.url.clone(),notice:"Check existing sessions first. Choose a source and review the new price. No payment has been repeated.".into(),..Default::default()};
                }));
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
                    ButtonKind::Primary,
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
            panel = panel.child(
                column()
                    .gap_1()
                    .child(title(format!("{} · {}", entry.book.title, entry.offer)))
                    .child(
                        meta(format!("{state} · {}", entry.message), t).text_color(rgb(
                            if matches!(entry.state, Failed | Review)
                                && self.sources.preview.stop.is_none()
                            {
                                t.attention
                            } else {
                                t.muted
                            },
                        )),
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
