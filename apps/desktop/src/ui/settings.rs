use super::*;
use ButtonKind::*;
use koma_desktop::locale::Locale;
use net::account::{self, SessionState};
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) enum Section {
    #[default]
    Appearance,
    Reading,
    Storage,
    Downloads,
    Accounts,
    Privacy,
    Backups,
    Connection,
    Maintenance,
    About,
}
impl Section {
    const ALL: [(Self, &'static str); 10] = [
        (Self::Appearance, "Appearance"),
        (Self::Reading, "Reading"),
        (Self::Storage, "Storage"),
        (Self::Downloads, "Downloads"),
        (Self::Accounts, "Sources"),
        (Self::Privacy, "Privacy"),
        (Self::Backups, "Backups"),
        (Self::Connection, "Connection"),
        (Self::Maintenance, "Maintenance"),
        (Self::About, "About"),
    ];
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Action {
    Status,
    Once,
    Remember,
    Check,
    SignOut,
}

pub(super) struct AccountEvent {
    site: Site,
    action: Action,
    status: [SessionState; 2],
    message: Result<(), String>,
}

pub(super) struct Settings {
    pub(super) font: Font,
    pub(super) section: Section,
    pending: Option<(Site, Action)>,
    sessions: Option<[SessionState; 2]>,
    cancel: Arc<AtomicBool>,
    checks: HashMap<Site, Result<(), String>>,
    outcome: Option<(Site, Result<String, String>)>,
    confirm: Option<Site>,
    recover: bool,
}
impl Settings {
    pub(super) fn changing_account(&self) -> bool {
        matches!(
            self.pending,
            Some((_, Action::SignOut | Action::Once | Action::Remember))
        )
    }
}
impl Default for Settings {
    fn default() -> Self {
        let font = theme::reading_font(theme::BODY);
        Self {
            font,
            section: Default::default(),
            sessions: None,
            cancel: Arc::default(),
            checks: Default::default(),
            outcome: None,
            confirm: None,
            recover: false,
            pending: None,
        }
    }
}

fn family(site: Site) -> usize {
    usize::from(site == Site::Nh)
}
fn state(active: bool) -> ButtonKind {
    if active { Selected } else { Secondary }
}

macro_rules! preferences {
    ($($key:ident: $label:literal, $($field:ident).+;)*)=>{
        #[derive(Clone,Copy,Debug)]
        enum Preference {$($key,)* Windows}
        impl Preference {
            fn value(self,lib:&Library)->bool {match self {$(Self::$key=>lib.$($field).+,)*Self::Windows=>!lib.manual_theme}}
            fn label(self)->&'static str {match self {$(Self::$key=>$label,)*Self::Windows=>if cfg!(target_os = "macos") { "Follow macOS" } else { "Follow Windows" }}}
            fn toggle(self,lib:&mut Library){
                if matches!(self,Self::Dark){lib.manual_theme=true;}
                match self {$(Self::$key=>lib.$($field).+ = !lib.$($field).+,)*Self::Windows=>lib.manual_theme=!lib.manual_theme}
            }
        }
    }
}
preferences! {
    Dark: "Dark theme",dark;
    Motion: "Reduce motion", reduced_motion;
    Home: "Simple Home",simple_home;
    Covers: "Hide covers",hide_covers;
    Images: "No images",no_images;
    Sensitive: "Show flagged images directly",show_sensitive;
    Hide: "Hide when inactive",privacy;
    Clipboard: "Detect gallery links",clipboard;
    Png: "Convert WebP to PNG",png;
    Manual: "Resume manually after restart",transfer_options.manual;
    Crop: "Crop covers to fill",crop_covers;
    Edge: "Edge gestures",edge_swipe;
    Exit: "Press Back twice to exit",confirm_exit;
    Fullscreen: "Full screen",fullscreen;
}

impl Desk {
    pub(super) fn tr(&self, key: &'static str) -> &'static str {
        Locale::from_code(&self.lib.locale).text(key).unwrap_or(key)
    }
    pub(super) fn account_status(&mut self) {
        self.account_action(Site::Eh, Action::Status);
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
        if matches!(action, Action::SignOut | Action::Once | Action::Remember) {
            self.cancel_discovery();
            self.cancel_link();
            self.after_unlock = None;
            self.usage.provider = None;
        }
        let dark = self.lib.dark;
        let cancel = Arc::new(AtomicBool::new(false));
        self.settings.cancel = cancel.clone();
        self.settings.confirm = None;
        self.settings.pending = Some((site, action));
        self.settings.outcome = None;
        let tx = self.tx.clone();
        thread::spawn(move || {
            let message = match action {
                Action::Status => Ok(()),
                Action::Once | Action::Remember => {
                    account::sign_in(site, action == Action::Remember, dark, &cancel)
                }
                Action::Check => account::check(site),
                Action::SignOut => account::forget(site),
            }
            .map_err(|e| e.to_string());
            let status = [account::status(Site::Eh), account::status(Site::Nh)];
            let _ = tx.send_blocking(Event::Account(AccountEvent {
                site,
                action,
                status,
                message,
            }));
        });
    }
    pub(super) fn receive_account(&mut self, e: AccountEvent, w: &Window, cx: &mut Context<Self>) {
        let AccountEvent {
            site,
            action,
            status,
            message,
        } = e;
        self.settings.sessions = Some(status);
        self.settings.pending = None;
        if action == Action::Status {
            return;
        }
        if action == Action::Check {
            if message.is_err() {
                self.usage = Default::default();
                self.schedule_usage(cx);
            }
            self.settings.checks.insert(site, message.clone());
        }
        if action == Action::SignOut
            || (matches!(action, Action::Once | Action::Remember) && message.is_ok())
        {
            self.settings
                .checks
                .retain(|s, _| family(*s) != family(site));
            if family(site) == 0 {
                net::usage::clear_profiles();
            }
            if action != Action::SignOut {
                self.settings
                    .checks
                    .insert(if site == Site::Nh { site } else { Site::Eh }, Ok(()));
            }
            self.catalog.reset();
            self.search_pool.clear();
            self.suggestion_tags.clear();
            self.shelves[1].reset();
            self.community = community::Community::new(cx);
            self.usage = Default::default();
            self.schedule_usage(cx);
            self.sources.account_changed();
            self.revealed = None;
            if self.advanced.private() {
                self.queries[1] = Default::default();
                if self.tab == 1 {
                    self.query = Default::default();
                }
                self.fields[1].update(cx, |f, c| f.set("", w, c));
            }
            self.advanced = advanced::Panel::new(cx);
            self.clear_images(cx);
            self.cancel_link();
            self.init_vocabulary();
        }
        let outcome = message.map(|_| match action {
            Action::SignOut => "Signed out on this PC.".to_owned(),
            Action::Once | Action::Remember => if site == Site::Nh {
                "nhentai access confirmed."
            } else {
                "E-Hentai access confirmed. Check ExHentai separately."
            }
            .to_owned(),
            Action::Check => format!("{} access confirmed.", site.name()),
            Action::Status => String::new(),
        });
        self.settings.outcome = Some((site, outcome));
    }
    fn account_group(&self, site: Site, cx: &Context<Self>) -> AnyElement {
        let t = self.theme();
        let a = &self.settings;
        let nh = site == Site::Nh;
        let name = if nh { "nhentai" } else { "E-Hentai + ExHentai" };
        let status = a.sessions.map(|sessions| sessions[family(site)]);
        let mut group=column().gap_2().w_full().child(heading(name,18.)).child(title(self.tr(status.map_or("Checking…",SessionState::label)))).child(meta(if nh{"Your nhentai account is separate. Koma also requests remote logout when you sign out here."}else{"Sign in once. The two sites share your forum session, but each decides whether you have access."},t));
        if let Some((source, action)) = a.pending
            && family(source) == family(site)
        {
            group=group.child(meta(match action {
                Action::Status=>if cfg!(target_os = "macos") { "Checking macOS Keychain…" } else { "Checking Windows Credential Manager…" },Action::Check=>"Checking source access…",Action::SignOut=>"Signing out…",_=>"Finish in the private window or close it to cancel. Sign-in ends after 10 minutes.",
            },t).text_color(rgb(t.attention)));
            if matches!(action, Action::Once | Action::Remember) {
                if a.cancel.load(Ordering::Acquire) {
                    group = group.child(meta("Canceling sign-in…", t));
                } else {
                    group = group.child(self.button(
                        cx,
                        format!("cancel-login-{site:?}"),
                        Quiet,
                        "Cancel sign-in",
                        |s, _, _| s.settings.cancel.store(true, Ordering::Release),
                    ));
                }
            }
        } else if a.pending.is_none() {
            if a.confirm == Some(site) {
                group = group.child(
                    row()
                        .flex_wrap()
                        .child(title(format!("Sign out of {name} on this PC?")))
                        .child(self.button(
                            cx,
                            format!("confirm-out-{site:?}"),
                            Danger,
                            "Sign out",
                            move |s, _, _| s.account_action(site, Action::SignOut),
                        ))
                        .child(self.button(
                            cx,
                            format!("cancel-out-{site:?}"),
                            Quiet,
                            "Cancel",
                            |s, _, _| s.settings.confirm = None,
                        )),
                );
            } else {
                let mut actions = row()
                    .flex_wrap()
                    .child(self.button(
                        cx,
                        format!("once-{site:?}"),
                        Primary,
                        "Sign in for this session",
                        move |s, _, _| s.account_action(site, Action::Once),
                    ))
                    .child(self.button(
                        cx,
                        format!("remember-{site:?}"),
                        Secondary,
                        "Remember on this PC",
                        move |s, _, _| s.account_action(site, Action::Remember),
                    ));
                if status.is_some_and(|s| s != SessionState::SignedOut) {
                    actions = actions.child(self.button(
                        cx,
                        format!("forget-{site:?}"),
                        Quiet,
                        "Sign out",
                        move |s, _, _| s.settings.confirm = Some(site),
                    ));
                }
                group = group.child(actions);
            }
        }
        if let Some((source, answer)) = &a.outcome
            && family(*source) == family(site)
        {
            group = group.child(match answer {
                Ok(note) => meta(note.clone(), t).text_color(rgb(t.primary)),
                Err(reason) => meta(reason.clone(), t).text_color(rgb(t.danger)),
            });
        }
        if status.is_some_and(SessionState::valid) {
            for host in Site::ALL.into_iter().filter(|h| family(*h) == family(site)) {
                let outcome = match a.checks.get(&host) {
                    None => meta("Access not checked", t),
                    Some(Ok(())) => meta("Access confirmed", t).text_color(rgb(t.primary)),
                    Some(Err(reason)) => meta(reason.clone(), t).text_color(rgb(t.danger)),
                };
                let mut line = row().flex_wrap().child(title(host.name())).child(outcome);
                if a.pending.is_none() {
                    line = line.child(self.button(
                        cx,
                        format!("check-{host:?}"),
                        Secondary,
                        "Check access",
                        move |s, _, _| s.account_action(host, Action::Check),
                    ));
                }
                group = group.child(line);
            }
        }
        group.into_any_element()
    }
    fn sources_settings(&self, cx: &Context<Self>) -> AnyElement {
        let mut routes = row().flex_wrap();
        for (choice, label) in [
            (None, "As linked"),
            (Some(Site::Eh), "E-Hentai"),
            (Some(Site::Ex), "ExHentai"),
        ] {
            routes = routes.child(self.button(
                cx,
                format!("route-{choice:?}"),
                state(self.lib.forum_links == choice),
                label,
                move |s, _, _| {
                    s.lib.forum_links = choice;
                    s.clipboard_link = None;
                    s.save();
                },
            ));
        }
        column().gap(px(24.)).child(meta(if cfg!(target_os = "macos") {
            "Provider pages open in an isolated WebKit window. Session-only access ends when Koma closes. Remembered sessions use macOS Keychain."
        } else {
            "Provider pages open in an isolated WebView2 window. Session-only access ends when Koma closes. Remembered sessions use Windows Credential Manager."
        },self.theme())).child(self.account_group(Site::Eh,cx)).child(self.account_group(Site::Nh,cx)).child(column().gap_2().child(title("Open forum gallery links")).child(routes).child(meta("Applies to clipboard and command-line links from those two sites only. Search and saved books keep their original source. Koma never switches sites after an access error.",self.theme()))).when(self.settings.pending.is_none(),|d|d.child(self.usage_settings(cx))).into_any_element()
    }
    fn preference(&self, cx: &Context<Self>, setting: Preference) -> AnyElement {
        let active = setting.value(&self.lib);
        self.button(
            cx,
            format!("{setting:?}").to_ascii_lowercase(),
            state(active),
            format!(
                "{} · {}",
                self.tr(setting.label()),
                self.tr(if active { "On" } else { "Off" })
            ),
            move |s, w, c| {
                setting.toggle(&mut s.lib);
                match setting {
                    Preference::Covers | Preference::Images | Preference::Sensitive => {
                        s.revealed = None;
                        s.clear_images(c);
                    }
                    Preference::Clipboard if !s.lib.clipboard => s.clipboard_link = None,
                    Preference::Fullscreen => w.toggle_fullscreen(),
                    Preference::Dark | Preference::Windows => {
                        s.color_input.update(c, |f, c| f.set("", w, c));
                    }
                    _ => {}
                }
                s.follow_appearance(w, c);
                s.invalidate();
                s.save();
            },
        )
    }
    fn set_accent(&mut self, accent: Option<u32>, w: &Window, c: &mut Context<Self>) {
        if self.lib.dark {
            self.lib.dark_accent = accent;
        } else {
            self.lib.light_accent = accent;
        }
        self.color_input.update(c, |f, c| f.set("", w, c));
        self.apply_preferences(c);
        self.save();
    }
    fn accent_options(&self, cx: &Context<Self>) -> AnyElement {
        let t = self.theme();
        let choice = if self.lib.dark {
            self.lib.dark_accent
        } else {
            self.lib.light_accent
        };
        let mut choices = row().flex_wrap();
        for (label, accent) in [
            ("Studio", None),
            ("Indigo", Some(0x5553ba)),
            ("Clay", Some(0xa34627)),
            ("Plum", Some(0x913d74)),
        ] {
            let colors = Theme::accent(self.lib.dark, accent);
            choices = choices.child(
                self.trigger(format!("accent-{label}"), label, cx, move |s, w, c| {
                    s.set_accent(accent, w, c)
                })
                .flex()
                .items_center()
                .gap_2()
                .px_2()
                .h(px(32.))
                .rounded(px(4.))
                .aria_selected(accent == choice)
                .when(accent == choice, |d| d.bg(rgb(t.selection)))
                .hover(move |d| d.bg(rgb(t.surface_2)))
                .child(div().rounded_full().size(px(14.)).bg(rgb(colors.primary)))
                .child(label),
            );
        }
        let value = self
            .color_input
            .read(cx)
            .content
            .trim()
            .trim_start_matches('#');
        let color = (value.len() == 6)
            .then(|| u32::from_str_radix(value, 16).ok())
            .flatten();
        let mut custom = row()
            .flex_wrap()
            .child(div().w(px(184.)).child(self.color_input.clone()));
        if let Some(value) = color {
            let preview = Theme::accent(self.lib.dark, Some(value));
            custom = custom.child(
                self.trigger("accent-apply", "Apply preview", cx, move |s, w, c| {
                    s.set_accent(Some(value), w, c)
                })
                .flex()
                .items_center()
                .h(px(32.))
                .px_3()
                .rounded(px(4.))
                .bg(rgb(preview.primary))
                .text_color(rgb(preview.on_primary))
                .hover(move |h| h.bg(rgb(preview.primary_hover)))
                .child(format!("Apply #{:06X}", preview.primary)),
            );
        } else {
            custom = custom.child(meta(
                if value.is_empty() {
                    "Use six hex digits to preview a color."
                } else {
                    "Enter a six-digit color such as #006948."
                },
                t,
            ));
        }
        column().gap_2().child(title(if self.lib.dark{"Dark accent"}else{"Light accent"})).child(choices).child(custom).child(meta(format!("Current #{:06X} · Koma adjusts brightness to keep text readable. Each theme keeps its own accent.",t.primary),t)).into_any_element()
    }
    fn appearance(&self, cx: &Context<Self>) -> AnyElement {
        let t = self.theme();
        let mut languages = row().flex_wrap();
        for locale in Locale::ALL {
            languages = languages.child(self.button(
                cx,
                format!("locale-{}", locale.code()),
                state(locale == Locale::from_code(&self.lib.locale)),
                locale.name(),
                move |s, _, c| {
                    s.lib.locale = locale.code().into();
                    s.apply_preferences(c);
                    s.save();
                    c.refresh_windows();
                },
            ));
        }
        let mut order = column()
            .gap_1()
            .child(heading("Navigation order", 18.))
            .child(meta(
                "Choose a starting view. Ctrl+1–8 keep their original destinations.",
                t,
            ));
        for (pos, i) in self.ordered_tabs().into_iter().chain([7]).enumerate() {
            let mut line = row()
                .child(heading(format!("{:02}", pos + 1), 14.))
                .child(meta(format!("Ctrl+{}", i + 1), t))
                .child(self.button(
                    cx,
                    format!("start-{i}"),
                    state(self.lib.startup == i),
                    NAV[i].0,
                    move |s, _, _| {
                        s.lib.startup = i;
                        s.save();
                    },
                ));
            if i < 7 {
                for (direction, icon, label) in
                    [(-1, Icon::Up, "Move up"), (1, Icon::Down, "Move down")]
                {
                    if let Some(dest) = pos.checked_add_signed(direction).filter(|n| *n < 7) {
                        line = line.child(self.icon_button(
                            cx,
                            format!("tab-move-{i}-{dest}"),
                            icon,
                            format!("{label} · {}", NAV[i].0),
                            move |s, _, _| {
                                let mut current = s.ordered_tabs();
                                current.swap(pos, dest);
                                s.lib.tab_order = current;
                                s.save();
                            },
                        ));
                    }
                }
            }
            if self.lib.startup == i {
                line = line.child(meta("On launch", t).text_color(rgb(t.primary)));
            }
            order = order.child(line);
        }
        column()
            .gap_4()
            .child(
                row()
                    .flex_wrap()
                    .child(self.preference(cx,Preference::Windows))
                    .child(self.preference(cx,Preference::Dark))
                    .child(
                        self.preference(cx,Preference::Motion),
                    )
                    .child(self.preference(cx,Preference::Home)),
            )
            .child(meta(
                if self.motion {
                    "Motion follows Windows. Ctrl+B toggles the navigation rail."
                } else {
                    "Motion is off. Windows animation settings take precedence."
                },
                t,
            ))
            .child(self.accent_options(cx))
            .child(row().flex_wrap().child(self.preference(cx,Preference::Crop)).child(self.preference(cx,Preference::Fullscreen)).child(self.preference(cx,Preference::Edge)).child(self.preference(cx,Preference::Exit)))
            .child(meta("Alt+Left goes back. Drag inward from the left for navigation or Back, and from the right for quick searches. Reader gestures are separate.",t))
            .child(heading(self.tr("Language"), 18.))
            .child(languages)
            .child(order)
            .into_any_element()
    }
    fn storage_preferences(&self, cx: &Context<Self>) -> AnyElement {
        let t = self.theme();
        let mut group = column().gap_4();
        if self.protected {
            let mut warning=column().gap_2().child(title("Library recovery")).child(meta("Close Koma to restore a backup or open the file with a newer version. You can also preserve a damaged file separately and start a new library here. No downloaded files move.",t));
            if self.settings.recover {
                warning=warning.child(row().flex_wrap().child(self.button(cx,"backup-original",Danger,"Keep damaged file and start fresh",|s,_,_|{
                    s.settings.recover=false;
                    match Profile::recover(&super::state()) {
                        Ok(path)=>{s.protected=false;s.save();s.status=format!("Original kept as {}.",path.file_name().unwrap_or_default().to_string_lossy());}
                        Err(_)=>s.status="Could not preserve the file. Check permissions or use a newer Koma. No file was replaced.".into(),
                    }
                })).child(self.button(cx,"recovery-stop",Quiet,"Cancel",|s,_,_|s.settings.recover=false)));
            } else {
                warning = warning.child(row().child(self.button(
                    cx,
                    "recover-library",
                    Secondary,
                    "Start a new library…",
                    |s, _, _| s.settings.recover = true,
                )));
            }
            group = group.child(warning);
        }
        group
            .child(self.storage_settings(cx))
            .child(
                row()
                    .flex_wrap()
                    .child(self.button(
                        cx,
                        "cache-clear",
                        Secondary,
                        "Clear image cache · Ctrl+Shift+I",
                        |s, _, c| s.clear_cached_images(c),
                    ))
                    .child(self.button(
                        cx,
                        "open-library-folder",
                        Quiet,
                        "Open data folder",
                        |s, _, c| {
                            let dir = root();
                            if std::fs::create_dir_all(&dir).is_ok() {
                                let target = super::state();
                                if target.exists() {
                                    c.reveal_path(&target);
                                } else {
                                    c.reveal_path(&dir);
                                }
                            } else {
                                s.status = "Cannot open the data folder.".into();
                            }
                        },
                    )),
            )
            .into_any_element()
    }
    fn download_preferences(&self, cx: &Context<Self>) -> AnyElement {
        let t = self.theme();
        column().gap_3().child(heading(self.tr("Downloads"),18.)).child(row().flex_wrap().child(self.preference(cx,Preference::Png)).child(self.preference(cx,Preference::Manual)))
            .child(meta("Each job keeps the format chosen when it was added. Other formats and completed ZIPs never change.",t)).child(meta(format!("{} parallel jobs · {}",self.lib.transfer_options.workers.clamp(1,2),self.downloads_dir().display()),t))
            .child(row().flex_wrap().child(self.button(cx,"manage-jobs",Secondary,"Manage downloads and groups",|s,_,_|s.navigate(3))).child(self.button(cx,"folder-settings",Quiet,"Storage",|s,_,_|s.settings.section=Section::Storage))).into_any_element()
    }
    fn privacy_settings(&self, cx: &Context<Self>) -> AnyElement {
        column().gap_3().child(row().flex_wrap().child(self.preference(cx,Preference::Hide)).child(self.preference(cx,Preference::Covers)).child(self.preference(cx,Preference::Images)).child(self.preference(cx,Preference::Sensitive)).child(self.preference(cx,Preference::Clipboard))).child(meta("No images hides pages and covers without removing files. Books tagged for graphic content stay covered until you choose to show them. When privacy is on, the inactive window hides its contents and Windows is asked to hide task previews.",self.theme())).child(meta("Link detection checks the clipboard when you return to Koma. No link opens until you choose Open.",self.theme())).child(self.lock_settings(cx)).into_any_element()
    }
    fn about(&self, cx: &Context<Self>) -> AnyElement {
        let t = self.theme();
        let summary = format!(
            "{}\nLibrary: {} · Transfers: {} · Active: {}\nWindow: {:.0} × {:.0} · Motion: {}",
            crate::version_line(),
            self.lib.entries.len(),
            self.lib.transfers.len(),
            self.active_downloads(),
            self.viewport.0,
            self.viewport.1,
            if self.motion { "on" } else { "off" }
        );
        let platform_label = if cfg!(target_os = "macos") {
            if cfg!(target_arch = "aarch64") {
                "macOS ARM64"
            } else {
                "macOS"
            }
        } else {
            "Windows x64"
        };
        column().gap_3().child(mark(self.lib.dark,152.,false)).child(heading(format!("Version {}",env!("CARGO_PKG_VERSION")),18.)).child(meta(format!("{platform_label}  ·  {}  ·  {}",env!("KOMA_GIT_SHA"),env!("KOMA_TARGET")),t)).child(meta(format!("Data folder · {}",root().display()),t)).child(title("Reading shortcuts")).child(meta("Ctrl+K  Commands     Ctrl+F  Search     Ctrl+B  Navigation     F11  Full screen",t)).child(meta("← →  Turn pages     Home / End  First / last     S  Spread     R  Direction     F  Fit     Esc  Back",t))
            .child(title("Credits")).child(meta("Koma by Althenia. Native interface built with GPUI. Geist and Geist Pixel by Vercel. See the included license notices for credits and terms.",t)).child(row().flex_wrap().child(self.button(cx,"copy-version",Secondary,"Copy diagnostics",move|s,_,c|{s.status=if copy_text(&summary,c){"Copied version, counts and window settings only."}else{CLIPBOARD_BUSY}.into();})).child(self.button(cx,"credits",Quiet,"Licenses",|s,_,c|{
                let found = std::env::current_exe().ok().and_then(|p| {
                    let dir = p.parent()?;
                    let direct = dir.join("docs").join("LICENSES.md");
                    if direct.is_file() {
                        return Some(direct);
                    }
                    let bundled = dir.parent()?.join("Resources").join("docs").join("LICENSES.md");
                    bundled.is_file().then_some(bundled)
                });
                if let Some(path) = found { c.open_with_system(&path); } else { s.status="License notices are in docs in the Koma package.".into(); }
            }))).into_any_element()
    }
    pub(super) fn render_settings(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme();
        let section = self.settings.section;
        let mut tabs = if self.available >= 790. {
            column().w(px(168.)).flex_shrink_0().gap_1()
        } else {
            row().w_full().flex_wrap().gap_1().flex_shrink_0()
        };
        for (item, label) in Section::ALL {
            tabs = tabs.child(self.button(
                cx,
                format!("settings-{item:?}"),
                if section == item { Selected } else { Quiet },
                label,
                move |s, _, _| {
                    s.settings.section = item;
                    s.settings.confirm = None;
                    s.settings.recover = false;
                },
            ));
        }
        let pane = match section {
            Section::Appearance => self.appearance(cx),
            Section::Reading => self.reader_defaults(cx),
            Section::Storage => self.storage_preferences(cx),
            Section::Downloads => self.download_preferences(cx),
            Section::Accounts => self.sources_settings(cx),
            Section::Privacy => self.privacy_settings(cx),
            Section::Backups => self.record_settings(cx),
            Section::Connection => self.connection_settings(cx),
            Section::Maintenance => self.maintenance_settings(cx),
            Section::About => self.about(cx),
        };
        let body = column()
            .gap_4()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .child(
                heading(
                    self.tr(Section::ALL.iter().find(|(k, _)| *k == section).unwrap().1),
                    18.,
                )
                .text_color(rgb(t.info)),
            )
            .child(pane);
        div()
            .id(format!("preferences-{section:?}"))
            .size_full()
            .overflow_y_scroll()
            .child(
                div()
                    .w_full()
                    .flex()
                    .when(self.available < 790., |d| d.flex_col())
                    .items_start()
                    .gap(px(20.))
                    .child(tabs)
                    .child(body),
            )
            .into_any_element()
    }
}
