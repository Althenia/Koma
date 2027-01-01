use super::*;
use ButtonKind::*;
use koma_desktop::frame::{self, KEYS, NARROW, SNUG, TIGHT, dropped, key_of, menu_order, progress};

pub(super) const FILTERS: &str = "filters";
pub(super) const SAVED: &str = "saved";
pub(super) const IMPORT: usize = 9;

pub(super) struct Dropping {
    folders: usize,
    files: usize,
    names: String,
}

impl Dropping {
    fn new(paths: &[PathBuf]) -> Self {
        let folders = paths.iter().filter(|path| path.is_dir()).count();
        let names: Vec<_> = paths
            .iter()
            .filter_map(|path| path.file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .collect();
        Self {
            folders,
            files: paths.len() - folders,
            names: names.join(", "),
        }
    }
}

#[derive(Clone)]
enum Command {
    Visit(usize),
    Refresh,
    ReadOn(Gallery, usize),
    Paste,
    Search(String),
    Site(discover::SiteAct),
    Saved,
    Theme,
    PauseAll,
    Lock,
    Fullscreen,
    Focus,
    Setup,
    Layout(Layout),
    Open,
    Back,
}

impl Desk {
    pub(in crate::ui) fn place(&self) -> Place {
        Place::of(self.tab)
    }
    pub(in crate::ui) fn narrow(&self) -> bool {
        self.viewport.0 < NARROW
    }
    pub(in crate::ui) fn pad(&self) -> f32 {
        if self.narrow() { 24. } else { 32. }
    }
    pub(in crate::ui) fn layer_open(&self, id: &str) -> bool {
        self.layer.as_ref().is_some_and(|open| &**open == id)
    }
    pub(in crate::ui) fn toggle_layer(
        &mut self,
        id: impl Into<SharedString>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = id.into();
        if self.pressed_layer.take().as_ref() == Some(&id) {
            return;
        }
        if self.layer.as_ref() == Some(&id) {
            self.close_layer(w, cx);
            return;
        }
        if self.layer.is_none() {
            self.layer_focus = w.focused(cx);
        }
        self.hint_open = false;
        self.layer = Some(id);
        cx.notify();
    }
    pub(in crate::ui) fn close_layer(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.layer.take().is_none() {
            return false;
        }
        self.layer_focus
            .take()
            .unwrap_or_else(|| self.focus.clone())
            .focus(w, cx);
        cx.notify();
        true
    }
    fn close(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.prepare_close(w, cx) {
            w.remove_window();
        }
    }
    fn go_back(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.active.is_some() {
            if self.page == 0 || !self.close_reader_panel(w, cx) {
                self.back(w, cx);
            }
        } else if self.page_back(w, cx) {
            self.focus.focus(w, cx);
        } else if let Some(tab) = self.history_tabs.pop() {
            self.go(tab, w, cx);
            self.history_tabs.pop();
        } else if self.lib.confirm_exit
            && !self
                .exit_prompt
                .is_some_and(|at| at.elapsed() < Duration::from_secs(2))
        {
            let now = Instant::now();
            self.exit_prompt = Some(now);
            let timer = cx.background_executor().timer(Duration::from_secs(2));
            cx.spawn(async move |view, c| {
                timer.await;
                let _ = view.update(c, |s, c| {
                    if s.exit_prompt == Some(now) {
                        s.exit_prompt = None;
                        c.notify();
                    }
                });
            })
            .detach();
        } else {
            self.close(w, cx);
        }
    }
    fn saved_searches(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.place().site().is_none() || self.page > 0 {
            self.go(Place::ExHentai.tab(), w, cx);
        }
        if !self.layer_open(SAVED) {
            self.toggle_layer(SAVED, w, cx);
        }
    }
    pub(super) fn begin_press(
        &mut self,
        e: &MouseDownEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pressed_layer = None;
        if self.layer.is_some() && !self.layer_open(FILTERS) {
            self.pressed_layer = self.layer.take();
            self.layer_focus = None;
            cx.notify();
        }
        let edge = self.lib.reader.edge_width.min(64) as f32;
        self.swipe_start = (self.lib.edge_swipe
            && edge > 0.
            && !self.palette
            && !self.lock.locked()
            && self.page == 0
            && (e.position.x < px(edge) || e.position.x > px(self.viewport.0 - edge)))
        .then_some(e.position);
    }
    pub(super) fn finish_press(
        &mut self,
        e: &MouseUpEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.bar_pressed = false;
        let Some(start) = self.swipe_start.take().filter(|_| !cx.has_active_drag()) else {
            return;
        };
        let x = f32::from(e.position.x - start.x);
        let y = f32::from(e.position.y - start.y);
        if self.lock.locked()
            || self.page != 0
            || self.palette
            || x.abs() < 64.
            || x.abs() < 2. * y.abs()
        {
            return;
        }
        let from_left = start.x < px(self.viewport.0 / 2.);
        if from_left && x > 0. && self.active.is_some() {
            self.back(w, cx);
        } else if !from_left && x < 0. {
            self.saved_searches(w, cx);
        } else {
            return;
        }
        cx.stop_propagation();
        cx.notify();
    }
    pub(super) fn go(&mut self, tab: usize, w: &mut Window, cx: &mut Context<Self>) {
        self.navigate(tab, cx);
        self.focus.focus(w, cx);
    }
    pub(super) fn setup(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.go(Place::Settings.tab(), w, cx);
        self.settings.section = settings::Section::Accounts;
    }
    fn focus_search(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.place(), Place::Home | Place::Ai) || self.tab == IMPORT {
            self.navigate(Place::Library.tab(), cx);
        }
        if self.page > 0 {
            self.leave_reader(cx);
            self.page = 0;
        }
        self.layer = None;
        self.input.focus_handle(cx).focus(w, cx);
        self.hint_open = true;
    }
    pub(super) fn menu_places(&self) -> Vec<Place> {
        menu_order(&self.lib.tab_order)
    }
    fn place_word(&self, place: Place, cx: &Context<Self>) -> AnyElement {
        let t = self.theme();
        let tab = place.tab();
        let on = self.place() == place;
        let icon = match place {
            Place::Home => Icon::Home,
            Place::ExHentai => Icon::Globe,
            Place::Nhentai => Icon::Compass,
            Place::Library => Icon::Library,
            Place::Ai => Icon::Spark,
            Place::Downloads => Icon::Download,
            Place::Settings => Icon::Settings,
        };
        let compact = self.viewport.0 < 820.;
        let icons = compact || self.viewport.0 >= 1120.;
        self.labeled_trigger(
            format!("nav-{tab}"),
            place.label(),
            compact,
            cx,
            move |s, w, c| s.go(tab, w, c),
        )
        .relative()
        .flex()
        .items_center()
        .justify_center()
        .h_full()
        .flex_shrink_0()
        .gap(px(7.))
        .min_w(px(40.))
        .px(px(2.))
        .when(on, |d| d.aria_description(self.tr("Chosen")))
        .when_some(key_of(tab), |d, key| {
            d.aria_keyshortcuts(aria_chord(&key.to_string()))
        })
        .text_color(rgb(if on { t.accent } else { t.second }))
        .font_weight(FontWeight::SEMIBOLD)
        .hover(move |d| d.text_color(rgb(t.ink)))
        .when(icons, |d| {
            d.child(icon.draw(18., if on { t.accent } else { t.second }))
        })
        .when(!compact, |d| {
            d.child(div().whitespace_nowrap().child(self.tr(place.label())))
        })
        .when(on, |d| {
            d.child(
                div()
                    .absolute()
                    .bottom_0()
                    .left_0()
                    .right_0()
                    .h(px(2.))
                    .rounded_full()
                    .bg(rgb(t.accent)),
            )
        })
        .into_any_element()
    }
    fn work(&self) -> Option<(String, String)> {
        if let Some((done, total)) = self.import_running() {
            let text = self
                .tr("Importing {done} of {total}")
                .replace("{done}", &done.to_string())
                .replace("{total}", &total.to_string());
            return Some((text, format!("{done}/{total}")));
        }
        let running = progress(
            self.lib
                .transfers
                .iter()
                .filter(|job| job.state == TransferState::Active)
                .map(|job| (job.done, job.gallery.pages)),
        );
        let archives = self.sources.unfinished();
        if let Some((count, percent)) = running {
            let text = self
                .tr("{n} downloading, {percent}%")
                .replace("{n}", &(count + archives).to_string())
                .replace("{percent}", &percent.to_string());
            return Some((text, format!("{percent}%")));
        }
        if archives > 0 {
            let text = self
                .tr("{n} downloading")
                .replace("{n}", &archives.to_string());
            return Some((text, archives.to_string()));
        }
        let waiting = self
            .lib
            .transfers
            .iter()
            .filter(|job| job.state == TransferState::Queued)
            .count();
        (waiting > 0).then(|| {
            let text = self.tr("{n} waiting").replace("{n}", &waiting.to_string());
            (text, waiting.to_string())
        })
    }
    pub(super) fn bar(
        &self,
        w: &Window,
        content: Vec<AnyElement>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let gap = if self.viewport.0 >= SNUG {
            32.
        } else if self.viewport.0 >= 820. {
            16.
        } else {
            8.
        };
        let lights = cfg!(target_os = "macos") && !w.is_fullscreen();
        div()
            .id("top-bar")
            .role(Role::Banner)
            .flex()
            .items_center()
            .w_full()
            .h(px(frame::BAR))
            .flex_shrink_0()
            .bg(rgb(self.theme().ground))
            .border_b_1()
            .border_color(rgb(self.theme().rule))
            .pl(px(if lights { 24. } else { self.pad() }))
            .pr(px(if self.viewport.0 < TIGHT {
                12.
            } else {
                self.pad()
            }))
            .gap(px(gap))
            .when(cfg!(target_os = "macos"), |d| {
                d.on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|s, e: &MouseDownEvent, w, _| {
                        s.bar_pressed = e.click_count == 1;
                        if e.click_count == 2 {
                            w.titlebar_double_click();
                        }
                    }),
                )
                .on_mouse_move(cx.listener(|s, e: &MouseMoveEvent, w, _| {
                    if e.dragging() && std::mem::take(&mut s.bar_pressed) {
                        w.start_window_move();
                    }
                }))
            })
            .when(lights, |d| d.child(div().w(px(56.)).flex_shrink_0()))
            .child(
                row()
                    .gap(px(4.))
                    .flex_shrink_0()
                    .child(mark(self.lib.dark, 30.))
                    .when(self.viewport.0 >= 1000., |d| {
                        d.child(
                            svg()
                                .data(
                                    include_bytes!("../../assets/brand/wordmark-mono.svg")
                                        .as_slice(),
                                )
                                .w(px(72.))
                                .h(px(21.))
                                .text_color(rgb(self.theme().ink)),
                        )
                    }),
            )
            .children(content)
            .into_any_element()
    }
    fn top_bar(&self, w: &Window, cx: &Context<Self>) -> AnyElement {
        let t = self.theme();
        let width = self.viewport.0;
        let compact = width < 820.;
        let gap = if width >= SNUG {
            22.
        } else if compact {
            4.
        } else {
            12.
        };
        let settings = self.place() == Place::Settings;
        let nav = div()
            .id("places")
            .role(Role::Navigation)
            .aria_label(self.tr("Main navigation"))
            .flex()
            .flex_1()
            .h_full()
            .min_w_0()
            .items_center()
            .gap(px(gap))
            .overflow_x_scroll()
            .children(
                self.menu_places()
                    .into_iter()
                    .map(|place| self.place_word(place, cx)),
            );
        let work = self.work().map(|(long, short)| {
            self.trigger("work", long, cx, |s, w, c| {
                s.go(Place::Downloads.tab(), w, c)
            })
            .flex()
            .items_center()
            .justify_center()
            .h(px(44.))
            .min_w(px(36.))
            .gap(px(6.))
            .hover(move |d| d.text_color(rgb(t.ink)))
            .child(Icon::Download.draw(16., t.second))
            .when(width >= SNUG, |d| d.child(short))
        });
        let end = row()
            .flex_shrink_0()
            .gap(px(if width >= SNUG { 10. } else { 2. }))
            .text_color(rgb(t.second))
            .children(work)
            .when_some(self.update_notice(), |d, label| {
                d.child(
                    self.trigger("nav-update", label, cx, Self::open_updates)
                        .flex()
                        .items_center()
                        .justify_center()
                        .h(px(44.))
                        .min_w(px(36.))
                        .gap(px(6.))
                        .text_color(rgb(t.accent))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(Icon::Update.draw(18., t.accent))
                        .when(width >= SNUG, |d| {
                            d.child(div().max_w(px(96.)).truncate().child(self.tr(label)))
                        }),
                )
            })
            .when(width >= NARROW, |d| {
                d.child(self.icon_button(
                    cx,
                    "commands",
                    Icon::Search,
                    "Commands",
                    Self::open_palette,
                ))
            })
            .child(self.icon_button(
                cx,
                "toggle-theme",
                if self.lib.dark { Icon::Sun } else { Icon::Moon },
                if self.lib.dark {
                    "Switch to the light theme"
                } else {
                    "Switch to the dark theme"
                },
                |s, _, cx| s.switch_theme(cx),
            ))
            .child(
                self.text_trigger(cx, "nav-7", "Settings", |s, w, c| {
                    s.go(Place::Settings.tab(), w, c)
                })
                .flex_shrink_0()
                .mx_0()
                .px(px(8.))
                .gap(px(6.))
                .h(px(44.))
                .rounded(px(9.))
                .aria_keyshortcuts(aria_chord("9"))
                .font_weight(FontWeight::SEMIBOLD)
                .when(settings, |d| {
                    d.aria_description(self.tr("Chosen"))
                        .text_color(rgb(t.accent))
                        .bg(rgb(t.hover))
                })
                .hover(move |d| d.bg(rgb(t.hover)))
                .child(Icon::Settings.draw(18., if settings { t.accent } else { t.ink }))
                .child(div().whitespace_nowrap().child(self.tr("Settings"))),
            );
        self.bar(w, vec![nav.into_any_element(), end.into_any_element()], cx)
    }
    fn switch_theme(&mut self, cx: &mut App) {
        self.lib.manual_theme = true;
        self.lib.dark = !self.lib.dark;
        self.apply_preferences(cx);
        self.save();
    }
    fn notice(
        &self,
        id: &'static str,
        text: impl Caption,
        color: u32,
        actions: Vec<AnyElement>,
    ) -> Div {
        let t = self.theme();
        let text = text.caption().into_owned();
        div()
            .flex()
            .items_center()
            .min_h(px(46.))
            .py(px(6.))
            .mx(px(self.pad()))
            .flex_shrink_0()
            .gap_x(px(22.))
            .gap_y(px(6.))
            .border_t_1()
            .border_b_1()
            .border_color(rgb(t.rule))
            .child(
                div()
                    .id(id)
                    .accessibility_id(id)
                    .role(Role::Status)
                    .aria_label(text.clone())
                    .flex_1()
                    .min_w_0()
                    .text_color(rgb(color))
                    .child(text),
            )
            .children(actions)
    }
    fn notices(&self, cx: &Context<Self>) -> Vec<Div> {
        let t = self.theme();
        let mut notices = vec![];
        if self.protected {
            notices.push(self.notice(
                "notice-protected",
                self.tr(
                    "Library unreadable or newer than Koma. Saving is off. Your file is intact.",
                ),
                t.coral,
                vec![
                    self.button(cx, "recover-profile", Secondary, "Recovery", |s, w, c| {
                        s.go(Place::Settings.tab(), w, c);
                        s.settings.section = settings::Section::Storage;
                    }),
                ],
            ));
        } else if self.save_error {
            notices.push(self.notice(
                "notice-save-error",
                self.tr("Changes could not be saved. Check the data folder and free space."),
                t.coral,
                vec![
                    self.button(cx, "retry-save", Secondary, "Retry save", |s, _, _| {
                        s.save_error = false;
                        s.save();
                        s.writer.hurry();
                    }),
                ],
            ));
        }
        if !self.status.is_empty() {
            let text = koma_desktop::locale::Locale::from_code(&self.lib.locale)
                .say(&self.status)
                .into_owned();
            notices.push(self.notice(
                "notice-status",
                text,
                t.ink,
                vec![self.icon_button(
                    cx,
                    "dismiss-notice",
                    Icon::Close,
                    "Dismiss message",
                    |s, _, _| s.status.clear(),
                )],
            ));
        }
        if self.clipboard_link.is_some() {
            notices.push(self.notice(
                "notice-clipboard",
                self.tr("Gallery link on clipboard"),
                t.ink,
                vec![
                    self.button(cx, "open-clipboard", Secondary, "Open", |s, _, _| {
                        if let Some(link) = s.clipboard_link.take() {
                            s.open_link(link);
                        }
                    }),
                    self.icon_button(
                        cx,
                        "ignore-clipboard",
                        Icon::Close,
                        "Dismiss link",
                        |s, _, _| s.clipboard_link = None,
                    ),
                ],
            ));
        }
        if self.exit_prompt.is_some() {
            notices.push(self.notice(
                "notice-exit",
                self.tr("Press Back again to close Koma."),
                t.ink,
                vec![
                    self.button(cx, "close-koma", Secondary, "Close Koma", Self::close),
                    self.button(cx, "keep-open", Quiet, "Cancel", |s, _, _| {
                        s.exit_prompt = None
                    }),
                ],
            ));
        }
        notices
    }
    pub(super) fn render_frame(&mut self, w: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let bar = div()
            .id("top-bar-holder")
            .track_focus(&self.bar_focus)
            .w_full()
            .flex_shrink_0()
            .when(self.bar_away, |d| d.h(px(0.)).overflow_hidden())
            .child(self.top_bar(w, cx));
        let notices = self.notices(cx);
        self.before_page();
        let body = match (self.place(), self.tab) {
            (Place::Home, _) => self.render_home(w, cx),
            (_, IMPORT) => self.render_import(w, cx),
            (Place::Library, _) => self.render_library(w, cx),
            (Place::Downloads, _) => self.render_downloads(w, cx),
            (Place::Ai, _) => self.render_ai(w, cx),
            (Place::Settings, _) => self.render_settings(w, cx),
            (Place::ExHentai, _) => self.render_site(Site::Ex, w, cx),
            (Place::Nhentai, _) => self.render_site(Site::Nh, w, cx),
        };
        self.after_page(w, cx);
        // Only a navigation changes the clock. Repaints and job progress never replay it.
        let progress = self
            .page_entered
            .filter(|_| self.motion)
            .map_or(1., |start| (start.elapsed().as_secs_f32() / 0.175).min(1.));
        if progress < 1. {
            self.animation_frame(w, cx);
        } else {
            self.page_entered = None;
        }
        let distance = (1. - progress).powi(3);
        column()
            .size_full()
            .child(bar)
            .children(notices)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_hidden()
                    .child(
                        div()
                            .relative()
                            .size_full()
                            .top(px(8. * distance))
                            .opacity(1. - distance)
                            .child(body),
                    ),
            )
            .children(self.folder_tray(cx))
            .children(self.book_menu_layer(cx))
            .children(self.folder_pick_layer(cx))
            .children(self.folder_form_layer(cx))
            .into_any_element()
    }
    pub(super) fn drag_files(
        &mut self,
        e: &DragMoveEvent<ExternalPaths>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.dropping.is_none() && !self.lock.locked() {
            self.dropping = Some(Dropping::new(e.drag(cx).paths()));
            cx.notify();
        }
    }
    pub(super) fn drop_files(
        &mut self,
        paths: &ExternalPaths,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.dropping = None;
        if self.lock.locked() || paths.paths().is_empty() {
            return;
        }
        self.palette = false;
        self.layer = None;
        self.import_paths(paths.paths().to_vec(), w, cx);
        cx.notify();
    }
    pub(super) fn drop_frame(&self) -> Option<AnyElement> {
        let drop = self.dropping.as_ref()?;
        if self.layer.is_some() {
            return None;
        }
        let t = self.theme();
        let count = (drop.folders + drop.files).to_string();
        let text = self
            .tr(dropped(drop.folders, drop.files))
            .replace("{n}", &count);
        Some(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .p(px(24.))
                .bg(rgba(t.ground << 8 | 0xcc))
                .child(
                    column()
                        .size_full()
                        .justify_end()
                        .border(px(3.))
                        .border_color(rgb(t.accent))
                        .p(px(44.))
                        .child(pixel(text, 52., 60.))
                        .child(
                            div()
                                .mt(px(10.))
                                .text_size(px(18.))
                                .line_height(px(26.))
                                .truncate()
                                .child(drop.names.clone()),
                        ),
                )
                .into_any_element(),
        )
    }
    fn open_palette(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.layer = None;
        self.hint_open = false;
        self.prior_focus = w.focused(cx);
        self.commands.update(cx, |field, c| field.set("", w, c));
        self.commands.focus_handle(cx).focus(w, cx);
        self.command_index = 0;
        self.palette = true;
        self.layer_start = Instant::now();
    }
    fn close_palette(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.palette = false;
        self.layer_start = Instant::now();
        self.prior_focus
            .take()
            .unwrap_or_else(|| self.focus.clone())
            .focus(w, cx);
    }
    fn unfinished_book(&self) -> Option<(Gallery, usize)> {
        self.lib.history.iter().find_map(|url| {
            let page = *self.lib.progress.get(url)?;
            let book = self.lib.entries.iter().find(|book| book.url == *url)?;
            (page < book.pages && !self.lib.blocking.gallery(book)).then(|| (book.clone(), page))
        })
    }
    fn commands(&self, cx: &App) -> Vec<(Command, String, String)> {
        let text = self.commands.read(cx).content.trim().to_owned();
        if koma_desktop::instance::open_address(&text).is_ok() {
            return vec![(
                Command::Open,
                self.tr("Open this book link").to_owned(),
                "Enter".to_owned(),
            )];
        }
        let visit = |tab: usize| {
            let label = match tab {
                4 => self.tr("History").to_owned(),
                5 => self.tr("Favorites").to_owned(),
                6 => self.tr("Read later").to_owned(),
                IMPORT => self.tr("Import folders").to_owned(),
                10 => self.tr("Folders").to_owned(),
                _ => self
                    .tr("Go to {place}")
                    .replace("{place}", self.tr(Place::of(tab).label())),
            };
            let key = if tab == IMPORT {
                "Ctrl+O".to_owned()
            } else {
                key_of(tab).map_or_else(String::new, |key| format!("Ctrl+{key}"))
            };
            (Command::Visit(tab), label, key)
        };
        let simple = |command: Command, label: &'static str, key: &str| {
            (command, self.tr(label).to_owned(), key.to_owned())
        };
        let theme = if self.lib.dark {
            "Switch to the light theme"
        } else {
            "Switch to the dark theme"
        };
        let mut list = vec![visit(1), visit(8), visit(2)];
        if self.tab == 0 && self.page == 0 {
            list.push(simple(Command::Refresh, "Refresh Home", "Ctrl+R"));
        }
        list.extend(
            self.site_commands(&text)
                .into_iter()
                .map(|(act, label, key)| (Command::Site(act), label, key)),
        );
        list.extend(self.unfinished_book().map(|(book, page)| {
            let label = self.tr("Read on: {title}").replace("{title}", &book.title);
            (Command::ReadOn(book, page), label, String::new())
        }));
        list.push(simple(
            Command::Paste,
            "Open the copied book link",
            "Ctrl+L",
        ));
        list.extend(self.lib.quick_searches.iter().map(|search| {
            let label = self.tr("Search: {name}").replace("{name}", &search.name);
            (Command::Search(search.name.clone()), label, String::new())
        }));
        list.extend([
            visit(6),
            visit(4),
            simple(Command::Theme, theme, ""),
            visit(IMPORT),
        ]);
        if !self.pausable().is_empty() {
            list.push(simple(Command::PauseAll, "Pause all downloads", ""));
        }
        if self.lock.enabled() {
            list.push(simple(Command::Lock, "Lock Koma now", "Ctrl+Shift+L"));
        }
        list.extend([
            simple(Command::Fullscreen, "Full screen", "F11"),
            visit(0),
            visit(3),
            visit(Place::Ai.tab()),
            visit(5),
            visit(10),
            visit(7),
            simple(Command::Focus, "Search this page", "Ctrl+F"),
            simple(Command::Saved, "Saved searches", "Ctrl+Shift+F"),
            simple(Command::Setup, "Sites and accounts", ""),
            simple(Command::Back, "Back", "Alt+Left"),
        ]);
        list.extend(Layout::ALL.map(|mode| simple(Command::Layout(mode), mode.label(), "")));
        let words = text.to_lowercase();
        list.retain(|(_, label, key)| {
            format!("{label} {key} {}", chord(key))
                .to_lowercase()
                .contains(&words)
        });
        list
    }
    fn pausable(&self) -> Vec<String> {
        self.lib
            .transfers
            .iter()
            .filter(|job| matches!(job.state, TransferState::Active | TransferState::Queued))
            .map(|job| job.gallery.url.clone())
            .collect()
    }
    fn lock_now(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.lock.enabled() {
            self.suspend_reader();
            self.lock_background(w, cx);
        }
    }
    fn execute(&mut self, command: Command, w: &mut Window, cx: &mut Context<Self>) {
        self.close_palette(w, cx);
        match command {
            Command::Visit(tab) => self.go(tab, w, cx),
            Command::Refresh => self.refresh_home(),
            Command::ReadOn(book, page) => {
                self.navigate(self.tab, cx);
                self.open_reader(book, page, w, cx);
            }
            Command::Search(name) => self.open_saved_search(&name, w, cx),
            Command::Site(act) => self.run_site(act, w, cx),
            Command::Saved => self.saved_searches(w, cx),
            Command::Back => self.go_back(w, cx),
            Command::Theme => self.switch_theme(cx),
            Command::PauseAll => {
                let books = self.pausable();
                self.request_transfer(&books, TransferAction::Pause);
            }
            Command::Lock => self.lock_now(w, cx),
            Command::Focus => self.focus_search(w, cx),
            Command::Fullscreen => w.toggle_fullscreen(),
            Command::Setup => self.setup(w, cx),
            Command::Layout(mode) => {
                if matches!(
                    self.place(),
                    Place::Home | Place::Downloads | Place::Ai | Place::Settings
                ) || self.tab == IMPORT
                {
                    self.go(Place::Library.tab(), w, cx);
                }
                self.set_layout(mode);
            }
            Command::Open => {
                let address = self.commands.read(cx).content.to_string();
                self.commands.update(cx, |field, c| field.set("", w, c));
                self.open_link(address);
            }
            Command::Paste => self.paste_link(cx),
        }
    }
    fn paste_link(&mut self, cx: &App) {
        if let Some(text) = cx.read_from_clipboard().and_then(|x| x.text()) {
            self.open_link(text);
        } else {
            self.status = "Copy a gallery link first.".into();
        }
    }
    pub(super) fn render_palette(&self, opacity: f32, cx: &Context<Self>) -> AnyElement {
        let t = self.theme();
        let commands = self.commands(cx);
        let top = (self.viewport.1 * 0.13).min(110.);
        let visible = ((self.viewport.1 - top - 96.) / 38.).floor().clamp(3., 16.) as usize;
        let start = self.command_index.saturating_sub(visible - 1);
        let mut list = column().py(px(8.));
        for (index, (command, label, key)) in commands.iter().enumerate().skip(start).take(visible)
        {
            let active = index == self.command_index;
            let command = command.clone();
            list = list.child(
                self.labeled_trigger(
                    format!("command-{label}"),
                    label.clone(),
                    false,
                    cx,
                    move |s, w, c| s.execute(command.clone(), w, c),
                )
                .when(active, |d| d.aria_description(self.tr("Chosen")))
                .tab_stop(false)
                .flex()
                .items_center()
                .h(px(38.))
                .px(px(16.))
                .gap(px(12.))
                .when(active, |d| d.bg(rgb(t.selected)).aria_active_descendant())
                .hover(move |d| d.bg(rgb(t.selected)))
                .child(div().flex_1().min_w_0().truncate().child(label.clone()))
                .when(!key.is_empty(), |d| d.child(key_hint(key, t))),
            );
        }
        if commands.is_empty() {
            list = list.child(
                div()
                    .px(px(18.))
                    .py(px(9.))
                    .text_color(rgb(t.second))
                    .child(self.tr("No matching command")),
            );
        }
        let panel = self
            .popover(Some(720.), list_with_field(self.commands.clone(), list, t))
            .id("command-panel")
            .role(Role::Dialog)
            .aria_label(self.tr("Commands"))
            .on_click(|_, _, c| c.stop_propagation());
        div()
            .id("command-layer")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .justify_center()
            .items_start()
            .pt(px(top))
            .bg(rgba(t.ground << 8 | 0xad))
            .opacity(opacity)
            .occlude()
            .on_click(cx.listener(|s, _, w, c| {
                if s.palette {
                    s.close_palette(w, c);
                    c.notify();
                }
            }))
            .child(panel)
            .into_any_element()
    }
    fn escape(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.page > 0 && self.cancel_drag_turn() {
            cx.notify();
            return;
        }
        if self.opening_link.is_some() {
            self.cancel_link();
            self.status.clear();
            return;
        }
        if self.close_layer(w, cx) || self.close_restoration(w, cx) {
            return;
        }
        self.exit_prompt = None;
        if self.page == 0 && self.close_download_selection() {
            return;
        }
        if self.page > 0 {
            if !self.close_reader_panel(w, cx) {
                self.back(w, cx);
            }
            return;
        }
        let searching = self.input.focus_handle(cx).is_focused(w);
        if self.active.is_some() && !searching {
            self.back(w, cx);
            return;
        }
        self.hint_open = false;
        self.hint = None;
        self.focus.focus(w, cx);
    }
    fn frame_key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let key = e.keystroke.key.as_str();
        let plain = e.keystroke.modifiers == Modifiers::default();
        if matches!(key, "enter" | "space")
            && plain
            && self.focus.is_focused(w)
            && self.can_resume_detail()
            && let Some(book) = self.active.clone()
        {
            if !e.is_held {
                self.resume_detail(book, w, cx);
            }
            return true;
        }
        let shelved = !matches!(self.place(), Place::Downloads | Place::Ai | Place::Settings)
            && self.tab != IMPORT;
        shelved && self.collection_key(e, w, cx)
    }
    pub(super) fn handle_key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let key = e.keystroke.key.as_str();
        let mods = e.keystroke.modifiers;
        let apple = cfg!(target_os = "macos");
        let primary = mods.control || (apple && mods.platform);
        let special = if apple {
            mods.control && mods.platform
        } else {
            mods.control && mods.shift
        };
        self.pressed_layer = None;
        if apple && mods.platform && key == "q" && !e.is_held {
            self.close(w, cx);
            cx.stop_propagation();
            return;
        }
        if self.lock.locked() {
            if key == "tab" {
                if mods.shift {
                    w.focus_prev(cx)
                } else {
                    w.focus_next(cx)
                }
                cx.stop_propagation();
            }
            return;
        }
        if matches!(key, "up" | "down" | "home" | "end" | "enter" | "space")
            && w.context_stack()
                .iter()
                .any(|context| context.contains("Menu"))
        {
            return;
        }
        if !self.palette && self.page > 0 && self.compare_key(e, cx) {
            cx.stop_propagation();
            return;
        }
        if !self.palette && self.capture_reader_key(e, w, cx) {
            cx.stop_propagation();
            return;
        }
        if special && key == "l" {
            if !e.is_held {
                self.lock_now(w, cx);
            }
        } else if (apple && special && key == "f") || key == "f11" {
            if !e.is_held {
                w.toggle_fullscreen();
            }
        } else if key == "k" && primary {
            if self.palette {
                self.close_palette(w, cx);
            } else {
                self.open_palette(w, cx);
            }
        } else if self.palette {
            let choices = self.commands(cx);
            let count = choices.len().max(1);
            match key {
                "escape" => self.close_palette(w, cx),
                "up" | "down" | "tab" => {
                    let prev = key == "up" || key == "tab" && mods.shift;
                    self.command_index =
                        (self.command_index + if prev { count - 1 } else { 1 }) % count;
                }
                "enter" if !self.commands.read(cx).composing() => {
                    if let Some((command, ..)) = choices.into_iter().nth(self.command_index) {
                        self.execute(command, w, cx)
                    }
                }
                _ => return,
            }
        } else if self.site_tab_key(e, w, cx) {
        } else if key == "l" && primary && !mods.shift && !e.is_held {
            self.paste_link(cx);
        } else if key == "o" && primary && !e.is_held {
            self.go(IMPORT, w, cx);
        } else if self.maintenance_key(e, cx) {
            return;
        } else if key == "left" && mods.alt && !e.is_held {
            self.go_back(w, cx);
        } else if key == "r"
            && primary
            && mods.shift
            && self.place() == Place::Settings
            && self.settings.section == settings::Section::Storage
        {
            self.reset_downloads(cx);
        } else if key == "f" && primary && mods.shift {
            self.saved_searches(w, cx);
        } else if key == "tab" {
            if mods.shift {
                w.focus_prev(cx)
            } else {
                w.focus_next(cx)
            }
        } else if primary && let [digit @ b'0'..=b'9'] = key.as_bytes() {
            let index = usize::from(*digit - b'0' + 9) % 10;
            self.go(KEYS[index], w, cx);
        } else if primary && key == "f" {
            self.focus_search(w, cx);
        } else if primary && key == "b" && self.page == 0 && self.place() != Place::Ai {
            self.toggle_layer(FILTERS, w, cx);
        } else if key == "escape" && cx.has_active_drag() && self.shelving.dragging.is_some() {
            self.shelving.dragging = None;
            cx.stop_active_drag(w);
        } else if key == "escape" {
            self.escape(w, cx);
        } else if primary
            && key == "a"
            && self.page == 0
            && !w
                .context_stack()
                .iter()
                .any(|context| context.contains("TextInput"))
            && self.select_shown_downloads()
        {
        } else if self.page > 0 && self.active.is_some() {
            if self
                .active
                .as_ref()
                .is_some_and(|g| self.image_policy(g, self.page) != ImageAccess::Open)
                || !self.reader_key(e, w, cx)
            {
                return;
            }
        } else if self.layer.as_ref().is_some_and(|open| &**open != FILTERS)
            || !self.frame_key(e, w, cx)
        {
            return;
        }
        cx.stop_propagation();
        cx.notify();
    }
}

fn list_with_field(field: Entity<input::TextInput>, list: Div, t: Theme) -> Div {
    column()
        .child(
            div()
                .flex()
                .items_center()
                .h(px(56.))
                .px(px(18.))
                .gap(px(14.))
                .text_size(px(22.))
                .line_height(px(30.))
                .border_b_2()
                .border_color(rgb(t.accent))
                .child(Icon::Search.draw(22., t.ink))
                .child(div().flex_1().min_w_0().child(field)),
        )
        .child(list)
}
