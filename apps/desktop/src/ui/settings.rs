use super::*;
use ButtonKind::*;
use koma_desktop::{
    frame,
    locale::Locale,
    options::{account_line, found},
};
use net::{
    account::{self, SessionState},
    usage::FavoriteNames,
};
use std::sync::atomic::{AtomicBool, Ordering};

pub(super) use koma_desktop::options::Section;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Action {
    Status,
    SignIn,
    Check,
    SignOut,
    Keep(bool),
}

pub(super) struct AccountEvent {
    site: Site,
    action: Action,
    status: [SessionState; 2],
    opens: Option<Result<(), String>>,
    message: Result<(), String>,
}

pub(super) struct Settings {
    pub(super) font: Font,
    pub(super) section: Section,
    pub(super) exhentai: bool,
    menu_open: bool,
    search: Entity<input::TextInput>,
    observed: bool,
    pending: Option<(Site, Action)>,
    sessions: Option<[SessionState; 2]>,
    cancel: Arc<AtomicBool>,
    checks: HashMap<Site, Result<(), String>>,
    outcome: Option<(Site, Result<&'static str, String>)>,
    remember: [bool; 2],
    confirm: Option<Site>,
    forget_history: bool,
    ordering: bool,
    recover: bool,
    names: Option<(Arc<FavoriteNames>, Vec<Entity<input::TextInput>>)>,
    names_note: Option<String>,
    servers: Option<Result<Vec<String>, String>>,
    blocked: Option<Result<Vec<(u64, String)>, String>>,
    editing_blocked: bool,
    asking: [bool; 3],
}

const NAMES: usize = 0;
const SERVERS: usize = 1;
const BLOCKED: usize = 2;

impl Settings {
    pub(super) fn new(cx: &mut App) -> Self {
        Self {
            font: theme::reading_font(theme::BODY),
            section: Section::default(),
            exhentai: false,
            menu_open: false,
            search: input::inline(cx, "Search settings"),
            observed: false,
            pending: None,
            sessions: None,
            cancel: Arc::default(),
            checks: HashMap::new(),
            outcome: None,
            remember: [true; 2],
            confirm: None,
            forget_history: false,
            ordering: false,
            recover: false,
            names: None,
            names_note: None,
            servers: None,
            blocked: None,
            editing_blocked: false,
            asking: [false; 3],
        }
    }

    pub(super) fn signed_in(&self, site: Site) -> bool {
        self.sessions
            .is_some_and(|sessions| sessions[family(site)].signed_in())
    }

    pub(super) fn signed_out(&self, site: Site) -> bool {
        self.sessions
            .is_some_and(|sessions| sessions[family(site)] == SessionState::SignedOut)
    }

    pub(super) fn changing_account(&self) -> bool {
        matches!(self.pending, Some((_, Action::SignIn | Action::SignOut)))
    }

    pub(super) fn select(&mut self, section: Section, w: &mut Window, cx: &mut App) {
        self.leave();
        self.section = section;
        self.menu_open = false;
        self.search.update(cx, |f, c| f.set("", w, c));
    }

    fn leave(&mut self) {
        self.exhentai = false;
        self.menu_open = false;
        self.confirm = None;
        self.forget_history = false;
        self.ordering = false;
        self.recover = false;
        self.names = None;
        self.names_note = None;
        self.editing_blocked = false;
        if matches!(self.servers, Some(Err(_))) {
            self.servers = None;
        }
    }
}

fn section_icon(section: Section) -> Icon {
    match section {
        Section::Accounts => Icon::Globe,
        Section::Appearance => Icon::Sun,
        Section::Library => Icon::Library,
        Section::Reading => Icon::Read,
        Section::Downloads => Icon::Download,
        Section::Enhancement => Icon::Spark,
        Section::Blocked => Icon::Filter,
        Section::Privacy => Icon::Lock,
        Section::Network => Icon::Compass,
        Section::Storage => Icon::Folder,
        Section::Help => Icon::Update,
    }
}

fn matching_sections(query: &str, tr: impl Fn(&'static str) -> &'static str) -> Vec<Section> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Section::ALL.to_vec();
    }
    let lowered = trimmed.to_lowercase();
    let english = found(trimmed);
    Section::ALL
        .into_iter()
        .filter(|section| {
            english.contains(section) || tr(section.label()).to_lowercase().contains(&lowered)
        })
        .collect()
}

fn family(site: Site) -> usize {
    usize::from(site == Site::Nh)
}

pub(super) fn actions() -> Div {
    row().flex_wrap().justify_end().gap(px(18.))
}

pub(super) const STAY: &str = if cfg!(target_os = "macos") {
    "Stay signed in on this Mac"
} else {
    "Stay signed in on this computer"
};

impl Desk {
    pub(super) fn tr(&self, key: &'static str) -> &'static str {
        Locale::from_code(&self.lib.locale).text(key).unwrap_or(key)
    }

    pub(super) fn account_status(&mut self) {
        self.account_action(Site::Ex, Action::Status);
    }

    fn account_action(&mut self, site: Site, action: Action) {
        if self.settings.pending.is_some() {
            return;
        }
        if self.usage.submitting() || self.community.busy() {
            self.status = "Wait for the current provider action to finish.".into();
            return;
        }
        self.usage.cancel_review();
        if matches!(action, Action::SignOut | Action::SignIn) {
            self.cancel_discovery();
            self.cancel_link();
            self.after_unlock = None;
            self.usage.provider = None;
        }
        let dark = self.lib.dark;
        let remember = self.settings.remember[family(site)];
        let cancel = Arc::new(AtomicBool::new(false));
        self.settings.cancel = cancel.clone();
        self.settings.confirm = None;
        self.settings.pending = Some((site, action));
        self.settings.outcome = None;
        let tx = self.tx.clone();
        thread::spawn(move || {
            let message = match action {
                Action::Status => Ok(()),
                Action::SignIn => account::sign_in(site, remember, dark, &cancel),
                Action::Check => account::check(site),
                Action::SignOut => account::forget(site),
                Action::Keep(kept) => account::remember(site, kept),
            }
            .map_err(|e| e.to_string());
            let opens = match action {
                Action::Check => Some(message.clone()),
                Action::SignIn if site == Site::Ex && message.is_ok() => {
                    Some(account::check(site).map_err(|e| e.to_string()))
                }
                _ => None,
            };
            let status = [account::status(Site::Ex), account::status(Site::Nh)];
            let _ = tx.send_blocking(Event::Account(AccountEvent {
                site,
                action,
                status,
                opens,
                message,
            }));
        });
    }

    pub(super) fn receive_account(&mut self, e: AccountEvent, w: &Window, cx: &mut Context<Self>) {
        let AccountEvent {
            site,
            action,
            status,
            opens,
            message,
        } = e;
        self.settings.sessions = Some(status);
        self.settings.pending = None;
        if action == Action::Status || (matches!(action, Action::Keep(_)) && message.is_ok()) {
            return;
        }
        let changed = action == Action::SignOut || (action == Action::SignIn && message.is_ok());
        if changed {
            self.settings.checks.remove(&site);
            if site == Site::Ex {
                self.settings.names = None;
            } else {
                self.settings.blocked = None;
            }
            if site == Site::Ex {
                net::usage::clear_profiles();
            }
            self.account_changed(site, w, cx);
            self.usage = Default::default();
            self.schedule_usage(cx);
        } else if action == Action::Check && message.is_err() {
            self.usage = Default::default();
            self.schedule_usage(cx);
        }
        if let Some(opens) = opens {
            self.settings.checks.insert(site, opens);
        }
        let outcome = message.map(|()| match action {
            Action::SignOut => "Signed out on this computer.",
            Action::SignIn => "Signed in.",
            _ => "Access confirmed.",
        });
        self.settings.outcome = Some((site, outcome));
    }

    pub(super) fn pick(
        &self,
        cx: &Context<Self>,
        id: impl Into<SharedString>,
        name: &'static str,
        options: Vec<(String, String)>,
        chosen: usize,
        f: impl Fn(&mut Desk, usize, &mut Window, &mut Context<Desk>) + Clone + 'static,
    ) -> AnyElement {
        let id: SharedString = id.into();
        let open = self.layer_open(&id);
        let value = options
            .get(chosen)
            .map_or_else(|| self.tr(name).to_owned(), |option| option.1.clone());
        let key = id.clone();
        let trigger = self.dropdown(cx, id.clone(), value, open, move |s, w, c| {
            s.toggle_layer(key.clone(), w, c)
        });
        let list = open.then(|| {
            let items = options
                .into_iter()
                .enumerate()
                .map(|(index, (option, label))| {
                    let f = f.clone();
                    MenuItem::new(option, label, move |s, w, c| f(s, index, w, c))
                        .on(index == chosen)
                })
                .collect();
            let menu = self.menu(cx, format!("{id}-menu"), items);
            deferred(
                anchored()
                    .snap_to_window_with_margin(px(8.))
                    .child(self.popover(Some(240.), menu)),
            )
        });
        column().children(list).child(trigger).into_any_element()
    }

    pub(super) fn choices(
        &self,
        cx: &Context<Self>,
        id: impl Into<SharedString>,
        labels: &[&'static str],
        chosen: usize,
        f: impl Fn(&mut Desk, usize, &mut Window, &mut Context<Desk>) + 'static,
    ) -> AnyElement {
        let labels: Vec<SharedString> = labels.iter().map(|label| self.tr(label).into()).collect();
        self.segmented(cx, id, &labels, chosen, f)
    }

    pub(super) fn toggle_row(
        &self,
        cx: &Context<Self>,
        id: &'static str,
        label: &'static str,
        hint: &'static str,
        on: bool,
        f: impl Fn(&mut Desk, &mut Window, &mut Context<Desk>) + 'static,
    ) -> AnyElement {
        let control = self.switch(cx, id, label, on, f);
        setting_row(label, hint, control, self.theme())
    }

    fn set_library(
        &mut self,
        change: impl FnOnce(&mut Library),
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        change(&mut self.lib);
        self.follow_appearance(w, cx);
        self.apply_preferences(cx);
        self.invalidate();
        self.save();
    }

    fn library_toggle(
        &self,
        cx: &Context<Self>,
        id: &'static str,
        label: &'static str,
        hint: &'static str,
        on: bool,
        change: fn(&mut Library),
    ) -> AnyElement {
        self.toggle_row(cx, id, label, hint, on, move |s, w, c| {
            s.set_library(change, w, c)
        })
    }

    pub(super) fn sign_in(&mut self, site: Site) {
        self.account_action(site, Action::SignIn);
    }

    pub(super) fn cancel_sign_in(&mut self) {
        self.settings.cancel.store(true, Ordering::Release);
    }

    pub(super) fn check_access(&mut self, site: Site) {
        self.account_action(site, Action::Check);
    }

    pub(super) fn stay_signed_in(&self, site: Site, cx: &Context<Self>) -> AnyElement {
        let slot = family(site);
        let status = self.settings.sessions.map(|sessions| sessions[slot]);
        let kept = match status {
            Some(SessionState::Temporary | SessionState::ExpiredTemporary) => false,
            Some(SessionState::Remembered | SessionState::ExpiredRemembered) => true,
            _ => self.settings.remember[slot],
        };
        let signed = status.is_some_and(|s| s != SessionState::SignedOut);
        self.switch(cx, format!("stay-{site:?}"), STAY, kept, move |s, _, _| {
            s.settings.remember[family(site)] = !kept;
            if signed {
                s.account_action(site, Action::Keep(!kept));
            }
        })
    }

    fn ask<T: Send + 'static>(
        &mut self,
        slot: usize,
        w: &Window,
        cx: &mut Context<Self>,
        task: impl FnOnce() -> anyhow::Result<T> + Send + 'static,
        done: impl FnOnce(&mut Self, Result<T, String>, &mut Window, &mut Context<Self>) + 'static,
    ) {
        if std::mem::replace(&mut self.settings.asking[slot], true) {
            return;
        }
        let job = cx.background_spawn(async move { task().map_err(|e| e.to_string()) });
        cx.spawn_in(w, async move |this, cx| {
            let result = job.await;
            let _ = this.update_in(cx, |s, w, cx| {
                s.settings.asking[slot] = false;
                done(s, result, w, cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn name_inputs(
        &mut self,
        found: Arc<FavoriteNames>,
        names: &[String],
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let inputs = names
            .iter()
            .map(|name| {
                let field = input::inline(cx, "List name");
                field.update(cx, |field, cx| field.set(name, w, cx));
                field
            })
            .collect();
        self.settings.names = Some((found, inputs));
    }

    pub(super) fn favorite_list_rows(&self, cx: &Context<Self>) -> Div {
        let t = self.theme();
        let state = &self.settings;
        let hint = state
            .names_note
            .clone()
            .unwrap_or_else(|| self.tr("10 lists with your own names").to_owned());
        let control = if state.asking[NAMES] {
            row()
                .w(px(160.))
                .min_h(px(40.))
                .justify_end()
                .child(meta("Working…", t).truncate())
                .into_any_element()
        } else if state.names.is_some() {
            actions()
                .child(
                    self.button(cx, "names-save", Primary, "Save names", |s, w, c| {
                        let Some((found, inputs)) = &s.settings.names else {
                            return;
                        };
                        let found = found.clone();
                        let names: Vec<String> = inputs
                            .iter()
                            .map(|field| field.read(c).content.to_string())
                            .collect();
                        s.ask(
                            NAMES,
                            w,
                            c,
                            move || found.save(&names),
                            |s, result, _, _| match result {
                                Ok(_) => {
                                    s.settings.names = None;
                                    s.settings.names_note = Some("Names saved.".into());
                                }
                                Err(reason) => s.settings.names_note = Some(reason),
                            },
                        );
                    }),
                )
                .child(
                    self.button(cx, "names-cancel", Secondary, "Cancel", |s, _, _| {
                        s.settings.names = None
                    }),
                )
                .into_any_element()
        } else {
            self.button(cx, "rename-favorites", Secondary, "Rename", |s, w, c| {
                s.settings.names_note = None;
                s.ask(
                    NAMES,
                    w,
                    c,
                    FavoriteNames::load,
                    |s, result, w, cx| match result {
                        Ok(found) => {
                            let names = found.names.clone();
                            s.name_inputs(Arc::new(found), &names, w, cx);
                        }
                        Err(reason) => s.settings.names_note = Some(reason),
                    },
                );
            })
            .into_any_element()
        };
        let mut rows = column().child(setting_row("Favorite lists", hint, control, t));
        if let Some((_, inputs)) = &state.names {
            rows = rows.children(inputs.iter().cloned());
        }
        rows
    }

    fn blocked_tag_rows(&self, cx: &Context<Self>) -> Div {
        let t = self.theme();
        let state = &self.settings;
        let signed = state.signed_in(Site::Nh);
        let hint = match &state.blocked {
            _ if !signed => self.tr("Sign in to see them").to_owned(),
            None => self.tr("Checking…").to_owned(),
            Some(Ok(tags)) => format!("{} {}", tags.len(), self.tr("tags")),
            Some(Err(reason)) => reason.clone(),
        };
        let edit = self.button(
            cx,
            "account-blocked",
            Secondary,
            if state.editing_blocked {
                "Done"
            } else {
                "Edit"
            },
            |s, _, _| {
                s.settings.editing_blocked = !s.settings.editing_blocked;
                if matches!(s.settings.blocked, Some(Err(_))) {
                    s.settings.blocked = None;
                }
            },
        );
        let mut rows = column().child(setting_row(
            "Tags blocked by your account",
            hint,
            edit.into_any_element(),
            t,
        ));
        if signed
            && state.editing_blocked
            && let Some(Ok(tags)) = &state.blocked
        {
            for (id, name) in tags {
                let id = *id;
                let remove = self.button(
                    cx,
                    format!("unblock-{id}"),
                    Secondary,
                    "Unblock",
                    move |s, w, c| {
                        s.ask(
                            BLOCKED,
                            w,
                            c,
                            move || net::community::unblock_tag(id),
                            |s, result, _, _| s.settings.blocked = Some(result),
                        );
                    },
                );
                rows = rows.child(setting_row(name.clone(), "", remove.into_any_element(), t));
            }
            rows = rows.child(meta("Block another from a book's Rate tab.", t));
        }
        rows
    }

    fn server_row(&self, cx: &Context<Self>) -> AnyElement {
        let chosen = &self.lib.nh_server;
        let mut servers = match &self.settings.servers {
            Some(Ok(servers)) => servers.clone(),
            _ => Vec::new(),
        };
        if let Some(server) = chosen
            && !servers.contains(server)
        {
            servers.push(server.clone());
        }
        let at = chosen
            .as_ref()
            .and_then(|server| servers.iter().position(|s| s == server))
            .map_or(0, |at| at + 1);
        let options = std::iter::once((
            "server-fastest".to_owned(),
            self.tr("Fastest one").to_owned(),
        ))
        .chain(
            servers
                .iter()
                .map(|server| (format!("server-{server}"), server.clone())),
        )
        .collect();
        let control = self.pick(
            cx,
            "picture-server",
            "Picture servers",
            options,
            at,
            move |s, i, w, c| {
                let server = i.checked_sub(1).map(|at| servers[at].clone());
                net::use_nh_server(server.as_deref());
                s.set_library(|lib| lib.nh_server = server, w, c);
            },
        );
        let hint = match &self.settings.servers {
            Some(Err(reason)) => reason.clone(),
            _ => String::new(),
        };
        setting_row("Picture servers", hint, control, self.theme())
    }

    fn account_rows(&self, site: Site, cx: &Context<Self>) -> Div {
        let t = self.theme();
        let state = &self.settings;
        let slot = family(site);
        let status = state.sessions.map(|sessions| sessions[slot]);
        let signed = status.is_some_and(|s| s != SessionState::SignedOut);
        let ready = status.is_some_and(SessionState::signed_in);
        let refused = status == Some(SessionState::NoAccess);
        let sign_in = |label: &'static str| {
            self.button(
                cx,
                format!("sign-in-{site:?}"),
                Primary,
                label,
                move |s, _, _| s.account_action(site, Action::SignIn),
            )
        };
        let who = self.usage_name(site).map_or_else(
            || self.tr("Signed in").to_owned(),
            |name| format!("{} {name}", self.tr("Signed in as")),
        );
        let label = match status {
            None => self.tr("Checking…").to_owned(),
            Some(_) if ready => who,
            Some(status) => self.tr(status.label()).to_owned(),
        };
        let hint = match (site, ready, state.checks.get(&site)) {
            (Site::Ex, true, None) if refused => self.tr(account_line(Some(false))).to_owned(),
            (Site::Ex, true, Some(Err(reason))) => {
                format!("{} {reason}", self.tr(account_line(Some(false))))
            }
            (Site::Ex, true, check) => self.tr(account_line(check.map(Result::is_ok))).to_owned(),
            (Site::Ex, false, _) => self
                .tr("Sign in with your E-Hentai account. Koma then checks that ExHentai opens.")
                .to_owned(),
            _ => self.tr("Needed only for favorites and comments").to_owned(),
        };
        let mut control = row()
            .w(px(300.))
            .min_h(px(40.))
            .justify_end()
            .gap(px(18.))
            .children(self.usage_avatar(site));
        match state.pending {
            Some((source, action)) if family(source) == slot => {
                control = control.child(
                    meta(
                        match action {
                            Action::SignIn => "Finish in the sign-in window.",
                            Action::SignOut => "Signing out…",
                            _ => "Checking…",
                        },
                        t,
                    )
                    .flex_1()
                    .min_w_0()
                    .text_right()
                    .truncate(),
                );
                if action == Action::SignIn && !state.cancel.load(Ordering::Acquire) {
                    control = control.child(self.button(
                        cx,
                        format!("sign-in-cancel-{site:?}"),
                        Secondary,
                        "Cancel",
                        |s, _, _| s.settings.cancel.store(true, Ordering::Release),
                    ));
                }
            }
            Some(_) => {}
            None if state.confirm == Some(site) => {
                control = control
                    .child(self.button(
                        cx,
                        format!("sign-out-yes-{site:?}"),
                        Danger,
                        "Sign out",
                        move |s, _, _| s.account_action(site, Action::SignOut),
                    ))
                    .child(self.button(
                        cx,
                        format!("sign-out-no-{site:?}"),
                        Secondary,
                        "Cancel",
                        |s, _, _| s.settings.confirm = None,
                    ));
            }
            None if signed => {
                control = control
                    .child(if ready {
                        self.button(
                            cx,
                            format!("check-{site:?}"),
                            Secondary,
                            "Check again",
                            move |s, _, _| s.account_action(site, Action::Check),
                        )
                    } else {
                        sign_in("Sign in")
                    })
                    .child(self.button(
                        cx,
                        format!("sign-out-{site:?}"),
                        Secondary,
                        "Sign out",
                        move |s, _, _| s.settings.confirm = Some(site),
                    ));
            }
            None => control = control.child(sign_in("Sign in")),
        }
        let vault = if cfg!(target_os = "macos") {
            "Kept on this Mac, in a file only your account can open"
        } else {
            "Kept in Windows Credential Manager"
        };
        let mut group = column()
            .child(setting_row(label, hint, control.into_any_element(), t))
            .child(setting_row(STAY, vault, self.stay_signed_in(site, cx), t));
        if let Some((source, answer)) = &state.outcome
            && family(*source) == slot
        {
            group = group.child(match answer {
                Ok(note) => meta(*note, t).text_color(rgb(t.accent)),
                Err(reason) => told(reason.clone(), t).text_color(rgb(t.coral)),
            });
        }
        group
    }

    fn accounts_page(&self, cx: &Context<Self>) -> Div {
        let t = self.theme();
        let limits = self.button(cx, "account-limits", Secondary, "Open", |s, _, _| {
            s.settings.exhentai = true
        });
        column()
            .children(self.close_provider_control(cx))
            .child(section_title("ExHentai", t))
            .child(self.account_rows(Site::Ex, cx))
            .child(setting_row(
                "Limits, lists and reminders",
                self.usage_pictures().unwrap_or_default(),
                limits,
                t,
            ))
            .child(section_title("nhentai", t))
            .child(self.account_rows(Site::Nh, cx))
            .child(self.blocked_tag_rows(cx))
            .child(self.server_row(cx))
    }

    fn theme_previews(&self, cx: &Context<Self>) -> AnyElement {
        let t = self.theme();
        let chosen = match (self.lib.manual_theme, self.lib.dark) {
            (false, _) => 2,
            (true, true) => 0,
            (true, false) => 1,
        };
        let (dark, light) = (Theme::for_mode(true), Theme::for_mode(false));
        let mut row = row().gap(px(16.)).flex_wrap();
        for (index, (name, ground, side, accent)) in [
            ("Dark", dark.ground, dark.hover, dark.accent),
            ("Light", light.ground, light.selected, light.accent),
            ("Like the system", light.edge, dark.ground, dark.accent),
        ]
        .into_iter()
        .enumerate()
        {
            let on = index == chosen;
            row = row.child(
                self.trigger(format!("theme-{index}"), name, cx, move |s, w, c| {
                    s.set_library(
                        |lib| {
                            lib.manual_theme = index != 2;
                            if index != 2 {
                                lib.dark = index == 0;
                            }
                        },
                        w,
                        c,
                    )
                })
                .when(on, |d| d.aria_description(self.tr("Chosen")))
                .flex()
                .flex_col()
                .gap(px(8.))
                .w(px(148.))
                .child(
                    div()
                        .flex()
                        .h(px(88.))
                        .p(px(4.))
                        .gap(px(4.))
                        .rounded(px(8.))
                        .bg(rgb(ground))
                        .border(px(if on { 3. } else { 1. }))
                        .border_color(if on { rgb(t.accent) } else { rgb(t.rule) })
                        .child(div().flex_grow(1.6).h_full().rounded(px(4.)).bg(rgb(side)))
                        .child(div().flex_grow(1.).h_full().rounded(px(4.)).bg(rgb(accent))),
                )
                .child(
                    div()
                        .text_color(rgb(if on { t.accent } else { t.ink }))
                        .child(self.tr(name)),
                ),
            );
        }
        row.into_any_element()
    }

    fn accent_swatches(&self, cx: &Context<Self>) -> AnyElement {
        let t = self.theme();
        let dark = self.lib.dark;
        let choice = if dark {
            self.lib.dark_accent
        } else {
            self.lib.light_accent
        };
        let mut swatches = row().gap(px(18.));
        for (name, accent) in theme::accents(dark) {
            let on = accent == choice;
            swatches = swatches.child(
                self.trigger(format!("accent-{name}"), name, cx, move |s, w, c| {
                    s.set_library(
                        |lib| {
                            if lib.dark {
                                lib.dark_accent = accent;
                            } else {
                                lib.light_accent = accent;
                            }
                        },
                        w,
                        c,
                    )
                })
                .when(on, |d| d.aria_description(self.tr("Chosen")))
                .flex()
                .flex_col()
                .items_center()
                .min_w(px(44.))
                .min_h(px(44.))
                .child(
                    div()
                        .w(px(44.))
                        .h(px(30.))
                        .rounded(px(6.))
                        .border(px(if on { 2. } else { 1. }))
                        .border_color(if on { rgb(t.ink) } else { rgb(t.rule) })
                        .bg(rgb(Theme::accent(dark, accent).accent)),
                )
                .child(
                    div()
                        .text_size(px(13.))
                        .line_height(px(30.))
                        .text_color(rgb(if on { t.ink } else { t.second }))
                        .child(self.tr(name)),
                ),
            );
        }
        swatches.into_any_element()
    }

    fn appearance_page(&self, cx: &Context<Self>) -> Div {
        let t = self.theme();
        let language = self.pick(
            cx,
            "language",
            "Language of the app",
            Locale::ALL
                .iter()
                .map(|l| (format!("locale-{}", l.code()), l.name().to_owned()))
                .collect(),
            Locale::ALL
                .iter()
                .position(|l| *l == Locale::from_code(&self.lib.locale))
                .unwrap_or_default(),
            |s, i, w, c| {
                s.set_library(|lib| lib.locale = Locale::ALL[i].code().into(), w, c);
                c.refresh_windows();
            },
        );
        const SIZES: [Density; 3] = [Density::Small, Density::Medium, Density::Large];
        let size = self.choices(
            cx,
            "cover-size",
            &["Small", "Medium", "Large"],
            SIZES
                .iter()
                .position(|d| *d == self.lib.density)
                .unwrap_or(1),
            |s, i, w, c| s.set_library(|lib| lib.density = SIZES[i], w, c),
        );
        let tags = self.choices(
            cx,
            "cover-tags",
            &CardTags::ALL.map(CardTags::label),
            CardTags::ALL
                .iter()
                .position(|tags| *tags == self.lib.card_tags)
                .unwrap_or_default(),
            |s, i, w, c| s.set_library(|lib| lib.card_tags = CardTags::ALL[i], w, c),
        );
        const BARS: [ShelfBar; 3] = [ShelfBar::Off, ShelfBar::HideDown, ShelfBar::HideUp];
        let bar = self.choices(
            cx,
            "hide-bar",
            &["Off", "Scrolling down", "Scrolling up"],
            BARS.iter()
                .position(|bar| *bar == self.lib.shelf_options.bar)
                .unwrap_or_default(),
            |s, i, w, c| s.set_library(|lib| lib.shelf_options.bar = BARS[i], w, c),
        );
        let titles = self.choices(
            cx,
            "titles",
            &["Translated", "Original"],
            usize::from(self.lib.details.japanese),
            |s, i, w, c| s.set_library(|lib| lib.details.japanese = i == 1, w, c),
        );
        column()
            .child(setting_row("Theme", "", self.theme_previews(cx), t))
            .child(setting_row(
                "Color",
                "Marks what is chosen and the main action",
                self.accent_swatches(cx),
                t,
            ))
            .child(setting_row("Language of the app", "", language, t))
            .child(setting_row(
                "Cover size",
                "How many books fit side by side",
                size,
                t,
            ))
            .child(setting_row("Tags under covers", "", tags, t))
            .child(setting_row("Titles", "", titles, t))
            .child(setting_row(
                "Hide the top bar",
                "On pages that list books",
                bar,
                t,
            ))
            .child(self.library_toggle(
                cx,
                "motion",
                "Moving effects",
                "Follows the system when it asks for less motion",
                !self.lib.reduced_motion,
                |lib| lib.reduced_motion = !lib.reduced_motion,
            ))
            .child(self.library_toggle(
                cx,
                "crop",
                "Crop covers to fill",
                "",
                !self.lib.whole_covers,
                |lib| lib.whole_covers = !lib.whole_covers,
            ))
            .child(self.toggle_row(
                cx,
                "fullscreen",
                "Full screen",
                "",
                self.lib.fullscreen,
                |s, w, c| {
                    w.toggle_fullscreen();
                    s.set_library(|lib| lib.fullscreen = !lib.fullscreen, w, c);
                },
            ))
            .child(self.library_toggle(
                cx,
                "edge",
                "Edge gestures",
                "Drag in from the left to go back, from the right for saved searches",
                self.lib.edge_swipe,
                |lib| lib.edge_swipe = !lib.edge_swipe,
            ))
            .child(self.library_toggle(
                cx,
                "exit",
                "Press Back twice to exit",
                "",
                self.lib.confirm_exit,
                |lib| lib.confirm_exit = !lib.confirm_exit,
            ))
    }

    fn library_page(&mut self, cx: &mut Context<Self>) -> Div {
        let sources = self.import_sources(cx);
        let t = self.theme();
        let import = self.button(
            cx,
            "import-folders",
            Primary,
            "Import folders",
            |s, _, c| s.navigate(9, c),
        );
        let starts: Vec<(usize, &'static str)> = frame::KEYS
            .iter()
            .map(|tab| {
                let label = match tab {
                    4 => "History",
                    5 => "Favorites",
                    6 => "Read later",
                    tab => frame::Place::of(*tab).label(),
                };
                (*tab, label)
            })
            .collect();
        let chosen = starts
            .iter()
            .position(|(tab, _)| *tab == self.lib.startup)
            .unwrap_or_default();
        let tabs: Vec<usize> = starts.iter().map(|(tab, _)| *tab).collect();
        let start = self.pick(
            cx,
            "startup",
            "Start with",
            starts
                .iter()
                .map(|(tab, label)| (format!("start-{tab}"), self.tr(label).to_owned()))
                .collect(),
            chosen,
            move |s, i, w, c| {
                let tab = tabs[i];
                s.set_library(|lib| lib.startup = tab, w, c);
            },
        );
        let places = frame::menu_order(&self.lib.tab_order);
        let order = places
            .iter()
            .map(|place| self.tr(place.label()))
            .collect::<Vec<_>>()
            .join(", ");
        let change = self.button(
            cx,
            "menu-order",
            Secondary,
            if self.settings.ordering {
                "Done"
            } else {
                "Change"
            },
            |s, _, _| s.settings.ordering = !s.settings.ordering,
        );
        let mut page = column()
            .child(setting_row(
                "Books on this computer",
                "Each folder of pictures, ZIP or CBZ file becomes a book",
                import,
                t,
            ))
            .child(sources)
            .child(setting_row("Start with", "", start, t))
            .child(setting_row("Order of the menu", order, change, t));
        if self.settings.ordering {
            for (at, place) in places.iter().enumerate() {
                let mut control = actions();
                for (to, icon, verb) in [
                    (at.checked_sub(1), Icon::Up, "Move up"),
                    (
                        Some(at + 1).filter(|n| *n < places.len()),
                        Icon::Down,
                        "Move down",
                    ),
                ] {
                    let Some(to) = to else { continue };
                    let mut next = places.clone();
                    next.swap(at, to);
                    control = control.child(self.icon_button(
                        cx,
                        format!("menu-move-{at}-{to}"),
                        icon,
                        format!("{}, {}", self.tr(verb), self.tr(place.label())),
                        move |s, w, c| {
                            let order = next.iter().map(|p| p.tab()).collect();
                            s.set_library(|lib| lib.tab_order = order, w, c);
                        },
                    ));
                }
                page = page.child(setting_row(
                    place.label(),
                    "",
                    control.into_any_element(),
                    t,
                ));
            }
        }
        let split = &self.lib.shelf_options;
        page = page.child(self.library_toggle(
            cx,
            "aspect",
            "Follow window shape",
            "Choose for tall and wide windows separately",
            split.follow_aspect,
            |lib| lib.shelf_options.follow_aspect = !lib.shelf_options.follow_aspect,
        ));
        page = if split.follow_aspect {
            page.child(self.library_toggle(
                cx,
                "split-wide",
                "Beside the list in wide windows",
                "",
                split.wide_split,
                |lib| lib.shelf_options.wide_split = !lib.shelf_options.wide_split,
            ))
            .child(self.library_toggle(
                cx,
                "split-tall",
                "Beside the list in tall windows",
                "",
                split.tall_split,
                |lib| lib.shelf_options.tall_split = !lib.shelf_options.tall_split,
            ))
        } else {
            page.child(self.library_toggle(
                cx,
                "beside",
                "Open a book beside the list",
                "For wide windows",
                split.beside,
                |lib| lib.shelf_options.beside = !lib.shelf_options.beside,
            ))
        };
        page.child(self.library_toggle(
            cx,
            "return-top",
            "Back to the top",
            "A button that appears after one screen",
            self.lib.shelf_options.return_top,
            |lib| lib.shelf_options.return_top = !lib.shelf_options.return_top,
        ))
        .child(self.library_toggle(
            cx,
            "prefetch",
            "Load covers ahead",
            "One screen before you get there",
            self.lib.shelf_options.prefetch,
            |lib| lib.shelf_options.prefetch = !lib.shelf_options.prefetch,
        ))
        .child(self.library_toggle(
            cx,
            "simple-home",
            "Simple Home",
            "",
            self.lib.simple_home,
            |lib| lib.simple_home = !lib.simple_home,
        ))
        .child(self.library_toggle(
            cx,
            "japanese-titles",
            "Use the Japanese title",
            "",
            self.lib.details.japanese,
            |lib| lib.details.japanese = !lib.details.japanese,
        ))
        .child(self.toggle_row(
            cx,
            "chinese-tags",
            "Chinese tag names",
            "Shown beside the English ones",
            self.lib.chinese_tags,
            |s, w, c| {
                s.set_library(|lib| lib.chinese_tags = !lib.chinese_tags, w, c);
                s.init_vocabulary();
            },
        ))
        .child(self.library_toggle(
            cx,
            "chinese-first",
            "Prefer Chinese matches",
            "",
            self.lib.chinese_first,
            |lib| lib.chinese_first = !lib.chinese_first,
        ))
        .child(self.toggle_row(
            cx,
            "clipboard",
            "Offer to open copied book links",
            "Looks at the clipboard when you return to Koma",
            self.lib.clipboard,
            |s, w, c| {
                s.set_library(|lib| lib.clipboard = !lib.clipboard, w, c);
                if !s.lib.clipboard {
                    s.clipboard_link = None;
                }
            },
        ))
    }

    fn downloads_page(&mut self, cx: &mut Context<Self>) -> Div {
        let folder = self.download_folder_rows(cx);
        let t = self.theme();
        let options = &self.lib.transfer_options;
        let workers = self.stepper(
            cx,
            "books-at-once",
            options.workers.to_string(),
            |s, delta, _, _| {
                if s.can_modify_downloads() {
                    let next = s
                        .lib
                        .transfer_options
                        .workers
                        .saturating_add_signed(delta as isize)
                        .clamp(1, 4);
                    s.lib.transfer_options.workers = next;
                    s.pump_downloads();
                    s.save();
                }
            },
        );
        let pictures = self.choices(
            cx,
            "download-pictures",
            &["Original", "Smaller"],
            usize::from(!options.original),
            |s, i, _, _| {
                if s.can_modify_downloads() {
                    s.lib.transfer_options.original = i == 0;
                    s.save();
                }
            },
        );
        let archives = self.choices(
            cx,
            "download-archives",
            &["Original", "Smaller"],
            usize::from(!options.archive_original),
            |s, i, _, _| {
                if s.can_modify_downloads() {
                    s.lib.transfer_options.archive_original = i == 0;
                    s.save();
                }
            },
        );
        let newest = self.toggle_row(
            cx,
            "newest-group",
            "Newest group first",
            "",
            options.newest_group_first,
            |s, _, _| {
                if s.can_modify_downloads() {
                    s.lib.transfer_options.newest_group_first ^= true;
                    s.save();
                }
            },
        );
        let zip_tags = self.toggle_row(
            cx,
            "zip-tags",
            "Write tags into the ZIP",
            "So other readers can show them",
            options.tags_in_zip,
            |s, _, _| {
                if s.can_modify_downloads() {
                    s.lib.transfer_options.tags_in_zip ^= true;
                    s.save();
                }
            },
        );
        const RATES: [usize; 7] = [0, 1, 2, 5, 10, 20, 50];
        let speed = self.pick(
            cx,
            "speed-limit",
            "Speed limit",
            RATES
                .iter()
                .map(|rate| {
                    let label = if *rate == 0 {
                        self.tr("No limit").to_owned()
                    } else {
                        format!("{rate} / {} s", options.period)
                    };
                    (format!("speed-{rate}"), label)
                })
                .collect(),
            RATES
                .iter()
                .position(|rate| *rate == options.images)
                .unwrap_or(RATES.len()),
            |s, i, _, _| {
                if s.can_modify_downloads() {
                    s.lib.transfer_options.images = RATES[i];
                    s.pump_downloads();
                    s.save();
                }
            },
        );
        let restart = self.choices(
            cx,
            "after-restart",
            &["Go on", "Wait"],
            usize::from(options.manual),
            |s, i, _, _| {
                s.lib.transfer_options.manual = i == 1;
                s.save();
            },
        );
        let more = self.button(cx, "download-options", Secondary, "Open", |s, _, c| {
            s.navigate(3, c)
        });
        column()
            .child(folder)
            .child(setting_row("Books at the same time", "", workers, t))
            .child(setting_row("Pictures", "", pictures, t))
            .child(setting_row("Site archives", "", archives, t))
            .child(self.library_toggle(
                cx,
                "png",
                "Turn WebP into PNG",
                "For new downloads only",
                self.lib.png,
                |lib| lib.png = !lib.png,
            ))
            .child(setting_row("Speed limit", "", speed, t))
            .child(newest)
            .child(zip_tags)
            .child(self.toggle_row(
                cx,
                "recovery-data",
                "Store recovery metadata",
                "",
                self.lib.transfer_options.remember,
                |s, _, _| {
                    s.lib.transfer_options.remember = !s.lib.transfer_options.remember;
                    s.persist_downloads();
                    s.save();
                },
            ))
            .child(setting_row("After a restart", "", restart, t))
            .child(setting_row("Groups and other options", "", more, t))
    }

    fn privacy_page(&self, cx: &Context<Self>) -> Div {
        let t = self.theme();
        let covers = self.choices(
            cx,
            "covers",
            &["Show", "Off"],
            usize::from(self.lib.hide_covers),
            |s, i, w, c| {
                s.revealed = None;
                s.clear_images(c);
                s.set_library(|lib| lib.hide_covers = i == 1, w, c);
            },
        );
        let mut history = actions();
        if self.settings.forget_history {
            history = history
                .child(
                    self.button(cx, "history-yes", Danger, "Clear history", |s, _, _| {
                        s.lib.clear_history();
                        s.settings.forget_history = false;
                        s.invalidate();
                        s.save();
                    }),
                )
                .child(
                    self.button(cx, "history-no", Secondary, "Cancel", |s, _, _| {
                        s.settings.forget_history = false
                    }),
                );
        } else if !self.lib.history.is_empty() {
            history =
                history.child(
                    self.button(cx, "history-clear", Danger, "Clear", |s, _, _| {
                        s.settings.forget_history = true
                    }),
                );
        }
        let images = |id, label, hint, on, change: fn(&mut Library)| {
            self.toggle_row(cx, id, label, hint, on, move |s, w, c| {
                s.revealed = None;
                s.clear_images(c);
                s.set_library(change, w, c);
            })
        };
        column()
            .child(self.lock_settings(cx))
            .child(self.library_toggle(
                cx,
                "hide-inactive",
                "Hide the window in the app switcher",
                "",
                self.lib.privacy,
                |lib| lib.privacy = !lib.privacy,
            ))
            .child(setting_row("Covers", "Off shows titles only", covers, t))
            .child(images(
                "no-images",
                "No images",
                "Hides pages and covers without removing files",
                self.lib.no_images,
                |lib| lib.no_images = !lib.no_images,
            ))
            .child(images(
                "flagged",
                "Open flagged books right away",
                "Without the warning the site shows first",
                self.lib.show_sensitive,
                |lib| lib.show_sensitive = !lib.show_sensitive,
            ))
            .child(setting_row(
                "History",
                format!(
                    "{} {}",
                    self.lib.history.len(),
                    self.tr("books. Your places and books stay.")
                ),
                history.into_any_element(),
                t,
            ))
    }

    fn storage_page(&mut self, cx: &mut Context<Self>) -> Div {
        if self.reviewing_backup() {
            return column().child(self.record_settings(cx));
        }
        let cache = self.image_cache_rows(cx);
        let t = self.theme();
        let show = self.button(cx, "open-data-folder", Secondary, "Show", |s, _, c| {
            let dir = root();
            if std::fs::create_dir_all(&dir).is_ok() {
                let target = super::state();
                c.reveal_path(if target.exists() { &target } else { &dir });
            } else {
                s.status = "Cannot open the data folder.".into();
            }
        });
        let mut page = column();
        if self.protected {
            let mut control = actions();
            if self.settings.recover {
                control = control
                    .child(self.button(
                        cx,
                        "backup-original",
                        Danger,
                        "Keep damaged file and start fresh",
                        |s, _, _| {
                            s.settings.recover = false;
                            match Profile::recover(&super::state()) {
                                Ok(path) => {
                                    s.protected = false;
                                    s.save();
                                    s.status = format!(
                                        "Original kept as {}.",
                                        path.file_name().unwrap_or_default().to_string_lossy()
                                    );
                                }
                                Err(_) => {
                                    s.status = "Could not preserve the file. Check permissions or use a newer Koma. No file was replaced.".into()
                                }
                            }
                        },
                    ))
                    .child(
                        self.button(cx, "recovery-stop", Secondary, "Cancel", |s, _, _| {
                            s.settings.recover = false
                        }),
                    );
            } else {
                control = control.child(self.button(
                    cx,
                    "recover-library",
                    Secondary,
                    "Start a new library…",
                    |s, _, _| s.settings.recover = true,
                ));
            }
            page = page.child(setting_row(
                "Library recovery",
                "Close Koma to restore a backup, or keep the damaged file and start a new library. No downloaded files move.",
                control.into_any_element(),
                t,
            ));
        }
        page.child(cache)
            .child(setting_row(
                "Koma folder",
                root().display().to_string(),
                show,
                t,
            ))
            .child(self.record_settings(cx))
    }

    fn load_settings(&mut self, section: Section, w: &Window, cx: &mut Context<Self>) {
        if section == Section::Storage {
            self.load_backups(cx);
        }
        if section == Section::Blocked {
            self.find_tags(cx);
        }
        if section == Section::Enhancement {
            self.restore.engine.wake();
        }
        if section != Section::Accounts {
            return;
        }
        self.load_account(cx);
        if self.settings.exhentai {
            self.load_exhentai(cx);
            self.load_tag_sets(w, cx);
        }
        if self.settings.servers.is_none() {
            self.ask(SERVERS, w, cx, net::nh_servers, |s, result, _, _| {
                s.settings.servers = Some(result)
            });
        }
        if self.settings.blocked.is_none() && self.settings.signed_in(Site::Nh) {
            self.ask(
                BLOCKED,
                w,
                cx,
                net::community::blocked_tags,
                |s, result, _, _| s.settings.blocked = Some(result),
            );
        }
    }

    pub(super) fn render_settings(&mut self, w: &Window, cx: &mut Context<Self>) -> AnyElement {
        if !self.settings.observed {
            self.settings.observed = true;
            cx.observe(&self.settings.search, |_, _, cx| cx.notify())
                .detach();
            self.watch_rule_input(cx);
        }
        let query = self.settings.search.read(cx).content.clone();
        let matches = matching_sections(&query, |key| self.tr(key));
        let section = if matches.contains(&self.settings.section) {
            self.settings.section
        } else {
            matches.first().copied().unwrap_or(self.settings.section)
        };
        let exhentai = section == Section::Accounts && self.settings.exhentai;
        self.load_settings(section, w, cx);
        let page = match section {
            Section::Accounts if exhentai => self.exhentai_page(cx),
            Section::Accounts => self.accounts_page(cx),
            Section::Appearance => self.appearance_page(cx),
            Section::Library => self.library_page(cx),
            Section::Reading => self.reading_settings(cx),
            Section::Downloads => self.downloads_page(cx),
            Section::Enhancement => self.enhance_settings(cx),
            Section::Blocked => column().child(self.rule_settings(cx)),
            Section::Privacy => self.privacy_page(cx),
            Section::Network => self.connection_settings(cx),
            Section::Storage => self.storage_page(cx),
            Section::Help => self.maintenance_settings(cx),
        };
        let title = if exhentai {
            "ExHentai account"
        } else if section == Section::Storage && self.reviewing_backup() {
            "What is in this backup"
        } else {
            section.label()
        };
        let t = self.theme();
        let narrow = self.narrow();
        let has_update = self.update_notice().is_some();
        let has_query = !query.trim().is_empty();
        let search_box = row()
            .w_full()
            .h(px(40.))
            .px(px(12.))
            .gap(px(8.))
            .rounded(px(8.))
            .bg(rgb(t.raised))
            .border_1()
            .border_color(rgb(t.rule))
            .child(Icon::Search.draw(15., t.third))
            .child(div().flex_1().min_w_0().child(self.settings.search.clone()))
            .when(has_query, |d| {
                d.child(self.icon_button(
                    cx,
                    "settings-search-clear",
                    Icon::Close,
                    "Clear",
                    |s, w, c| s.settings.search.update(c, |f, cx| f.set("", w, cx)),
                ))
            });
        let mut list = column().w_full().gap(px(2.));
        if matches.is_empty() {
            list = list.child(meta("No matching settings", t).px(px(12.)).py(px(10.)));
        } else {
            for item in matches {
                let on = item == section;
                let label = self.tr(item.label());
                let dot = item == Section::Help && has_update;
                list = list.child(
                    self.trigger(format!("settings-{item:?}"), label, cx, move |s, w, c| {
                        s.settings.select(item, w, c);
                    })
                    .when(on, |d| d.aria_description(self.tr("Chosen")))
                    .w_full()
                    .h(px(44.))
                    .px(px(12.))
                    .gap(px(10.))
                    .flex()
                    .items_center()
                    .rounded(px(8.))
                    .when(on, |d| d.bg(rgb(t.selected)))
                    .text_color(rgb(if on { t.ink } else { t.second }))
                    .when(on, |d| d.font_weight(FontWeight::SEMIBOLD))
                    .hover(move |h| h.bg(rgb(t.hover)).text_color(rgb(t.ink)))
                    .child(section_icon(item).draw(16., if on { t.accent } else { t.third }))
                    .child(div().flex_1().min_w_0().truncate().child(label))
                    .when(dot, |d| {
                        d.child(div().w(px(7.)).h(px(7.)).rounded_full().bg(rgb(t.accent)))
                    }),
                );
            }
        }
        let menu: AnyElement = if narrow {
            let open = self.settings.menu_open;
            let toggle_label = if open { "Hide menu" } else { "Choose section" };
            column()
                .w_full()
                .flex_shrink_0()
                .gap(px(8.))
                .child(
                    self.trigger("settings-menu-toggle", toggle_label, cx, |s, _, _| {
                        s.settings.menu_open = !s.settings.menu_open
                    })
                    .w_full()
                    .h(px(44.))
                    .px(px(12.))
                    .gap(px(10.))
                    .flex()
                    .items_center()
                    .rounded(px(8.))
                    .bg(rgb(if open { t.hover } else { t.raised }))
                    .border_1()
                    .border_color(rgb(t.rule))
                    .text_color(rgb(t.ink))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(section_icon(section).draw(16., t.accent))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(self.tr(section.label())),
                    )
                    .when(has_update, |d| {
                        d.child(div().w(px(7.)).h(px(7.)).rounded_full().bg(rgb(t.accent)))
                    })
                    .child((if open { Icon::Up } else { Icon::Down }).draw(16., t.third)),
                )
                .when(open, |d| {
                    d.child(
                        div()
                            .id("settings-menu-panel")
                            .w_full()
                            .max_h(px(360.))
                            .overflow_y_scroll()
                            .p(px(10.))
                            .rounded(px(10.))
                            .bg(rgb(t.raised))
                            .border_1()
                            .border_color(rgb(t.rule))
                            .child(column().w_full().gap(px(8.)).child(search_box).child(list)),
                    )
                })
                .into_any_element()
        } else {
            column()
                .w(px(252.))
                .flex_shrink_0()
                .gap(px(12.))
                .child(search_box)
                .child(list)
                .into_any_element()
        };
        let body = div()
            .id(format!("settings-page-{section:?}-{exhentai}"))
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_y_scroll()
            .child(
                column()
                    .w_full()
                    .max_w(px(860.))
                    .pb(px(32.))
                    .child(heading(title, 28.))
                    .child(page),
            );
        column()
            .size_full()
            .min_h_0()
            .px(px(self.pad()))
            .pt(px(16.))
            .child(heading("Settings", 30.).mb(px(16.)))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .when(narrow, |d| d.flex_col().gap(px(16.)))
                    .when(!narrow, |d| d.gap(px(48.)))
                    .child(menu)
                    .child(body),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{Section, matching_sections};

    #[test]
    fn matching_sections_checks_english_keywords_and_localized_labels() {
        assert_eq!(matching_sections("", |k| k), Section::ALL.to_vec());
        assert_eq!(matching_sections("   ", |k| k), Section::ALL.to_vec());
        assert!(matching_sections("Updates", |k| k).contains(&Section::Help));
        let localized = matching_sections("обновлен", |k| match k {
            "Updates and help" => "Обновления и справка",
            other => other,
        });
        assert_eq!(localized, vec![Section::Help]);
        assert!(matching_sections("zzzz-no-such-setting", |k| k).is_empty());
    }
}
