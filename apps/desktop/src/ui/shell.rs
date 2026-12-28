use super::*;
use ButtonKind::*;

#[derive(Clone, Copy)]
enum Command {
    Visit(usize),
    Theme,
    Search,
    ToggleRail,
    Fullscreen,
    Setup,
    Layout(Layout),
    Paste,
    Open,
    Back,
    Quick,
}
impl Command {
    fn label(self, dark: bool) -> (&'static str, &'static str, Icon) {
        match self {
            Self::Visit(i) => (
                NAV[i].0,
                [
                    "Ctrl+1", "Ctrl+2", "Ctrl+3", "Ctrl+4", "Ctrl+5", "Ctrl+6", "Ctrl+7", "Ctrl+8",
                ][i],
                NAV[i].1,
            ),
            Self::Back => ("Back", "Alt+Left", Icon::Back),
            Self::Quick => ("Quick searches", "Ctrl+Shift+F", Icon::Discover),
            Self::Theme => {
                if dark {
                    ("Switch to light", "", Icon::Sun)
                } else {
                    ("Switch to dark", "", Icon::Moon)
                }
            }
            Self::Search => ("Focus search", "Ctrl+F", Icon::Search),
            Self::ToggleRail => ("Toggle navigation", "Ctrl+B", Icon::Menu),
            Self::Fullscreen => ("Toggle full screen", "F11", Icon::Expand),
            Self::Setup => ("Set up sources", "", Icon::User),
            Self::Layout(mode) => (mode.label(), "Library view", layout_icon(mode)),
            Self::Paste => ("Open gallery link from clipboard", "Ctrl+L", Icon::Link),
            Self::Open => ("Open gallery link", "Enter", Icon::Link),
        }
    }
}
pub(super) fn layout_icon(mode: Layout) -> Icon {
    match mode {
        Layout::List => Icon::List,
        Layout::Flat => Icon::More,
        Layout::Grid => Icon::Grid,
        Layout::Gallery => Icon::Gallery,
        Layout::Waterfall => Icon::Waterfall,
    }
}
impl Desk {
    pub(super) fn margin(&self) -> f32 {
        if self.viewport.0 >= theme::WIDE {
            32.
        } else if self.viewport.0 < theme::BREAKPOINT {
            16.
        } else {
            24.
        }
    }
    pub(super) fn top(&self) -> f32 {
        if self.viewport.1 < 550. { 48. } else { 68. }
    }
    fn compact(&self) -> bool {
        if self.viewport.0 < theme::BREAKPOINT {
            self.compact_override.unwrap_or(true)
        } else {
            self.lib.collapsed
        }
    }
    pub(super) fn rail_width(&self) -> f32 {
        if self.compact() {
            theme::SPINE
        } else {
            theme::RAIL
        }
    }
    fn toggle_rail(&mut self) {
        if self.viewport.0 < theme::BREAKPOINT {
            self.compact_override = Some(!self.compact());
        } else {
            self.lib.collapsed = !self.lib.collapsed;
            self.save();
        }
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
    fn quick_searches(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.tab != 1 || self.active.is_some() {
            self.go(1, w, cx);
        }
        self.hint_open = false;
        self.toggle_quick();
    }
    pub(super) fn begin_swipe(
        &mut self,
        e: &MouseDownEvent,
        _: &mut Window,
        _: &mut Context<Self>,
    ) {
        let edge = self.lib.reader.edge_width.min(64) as f32;
        self.swipe_start = (self.lib.edge_swipe
            && edge > 0.
            && !self.palette
            && !self.lock.locked()
            && self.page == 0
            && (e.position.x < px(edge) || e.position.x > px(self.viewport.0 - edge)))
        .then_some(e.position);
    }
    pub(super) fn finish_swipe(
        &mut self,
        e: &MouseUpEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(point) = self.swipe_start.take() else {
            return;
        };
        let x = f32::from(e.position.x - point.x);
        let y = f32::from(e.position.y - point.y);
        if self.lock.locked()
            || self.page != 0
            || self.palette
            || x.abs() < 64.
            || x.abs() < 2. * y.abs()
        {
            return;
        }
        if point.x < px(self.viewport.0 / 2.) && x > 0. {
            if self.active.is_some() {
                self.back(w, cx);
            } else if self.compact() {
                self.toggle_rail();
            } else {
                return;
            }
        } else if point.x > px(self.viewport.0 / 2.) && x < 0. {
            self.quick_searches(w, cx);
        } else {
            return;
        }
        cx.stop_propagation();
        cx.notify();
    }
    fn go(&mut self, i: usize, w: &mut Window, cx: &mut Context<Self>) {
        self.navigate(i);
        self.focus.focus(w, cx);
    }
    pub(super) fn setup(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.go(7, w, cx);
        self.settings.section = settings::Section::Accounts;
    }
    fn focus_search(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.active.is_some()
            || matches!(self.tab, 3 | 7)
            || (self.tab == 0 && self.lib.entries.is_empty())
        {
            self.go(1, w, cx);
        }
        if self.search_tools == discover::Tools::Categories {
            self.search_tools = discover::Tools::Closed;
        }
        self.input.focus_handle(cx).focus(w, cx);
        self.hint_open = true;
    }
    pub(super) fn ordered_tabs(&self) -> Vec<usize> {
        let mut items = Vec::with_capacity(8);
        for i in self.lib.tab_order.iter().copied().chain(0..7) {
            if i < 7 && !items.contains(&i) {
                items.push(i);
            }
        }
        items
    }
    fn nav_entry(&self, i: usize, cx: &Context<Self>) -> AnyElement {
        let t = self.theme();
        let selected = self.tab == i;
        let compact = self.compact();
        let (name, icon) = NAV[i];
        let name = self.tr(name);
        let count = match i {
            2 => self.lib.entries.len(),
            3 => {
                self.lib
                    .transfers
                    .iter()
                    .filter(|j| j.state.pending())
                    .count()
                    + self.sources.unfinished()
            }
            4 => self.lib.history.len(),
            5 => self.lib.favorites.len(),
            6 => self.lib.later.len(),
            _ => 0,
        };
        let label = if count > 0 {
            format!("{name}, {count} · Ctrl+{}", i + 1)
        } else {
            format!("{name} · Ctrl+{}", i + 1)
        };
        let edge = if selected { t.primary } else { t.surface };
        let mut button = self
            .trigger(format!("nav-{i}"), label, cx, move |s, w, c| s.go(i, w, c))
            .aria_selected(selected)
            .aria_keyshortcuts(format!("Control+{}", i + 1))
            .h(px(if self.viewport.1 < 480. { 32. } else { 38. }))
            .w_full()
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(9.))
            .px(px(if compact { 0. } else { 6. }))
            .rounded(px(6.))
            .text_color(rgb(if selected { t.ink } else { t.muted }))
            .when(compact, |d| d.justify_center())
            .when(selected, |d| {
                d.bg(rgb(t.selection)).font_weight(FontWeight::SEMIBOLD)
            })
            .hover(move |d| {
                d.bg(rgb(if selected { t.selection } else { t.surface_2 }))
                    .text_color(rgb(t.ink))
            })
            .active(move |d| d.bg(rgb(t.selection)))
            .child(
                div()
                    .w(px(3.))
                    .h(px(18.))
                    .rounded_full()
                    .flex_shrink_0()
                    .bg(rgb(edge)),
            )
            .child(icon.draw(18., if selected { t.primary } else { t.muted }));
        if !compact {
            button = button.child(div().flex_1().min_w_0().truncate().child(name));
            if count > 0 {
                button =
                    button.child(folio_num(count.to_string(), 12.).text_color(rgb(if i == 3 {
                        t.attention
                    } else {
                        t.muted
                    })));
            }
        } else if i == 3 && count > 0 {
            button = button.relative().child(
                div()
                    .absolute()
                    .top(px(3.))
                    .right(px(2.))
                    .size(px(5.))
                    .rounded_full()
                    .bg(rgb(t.attention)),
            );
        }
        button.into_any_element()
    }
    pub(super) fn navigation(&self, cx: &Context<Self>) -> AnyElement {
        let compact = self.compact();
        let t = self.theme();
        let short = self.viewport.1 < 480.;
        let mut links = column()
            .gap(px(if short { 2. } else { 3. }))
            .w_full()
            .flex_shrink_0();
        if !compact && !short && self.lib.tab_order.is_empty() {
            links = links.child(
                section_kicker("LIBRARY", t)
                    .px(px(10.))
                    .pt(px(4.))
                    .pb(px(2.)),
            );
            for i in [0, 2, 5, 6, 4] {
                links = links.child(self.nav_entry(i, cx));
            }
            links = links.child(
                section_kicker("DISCOVER", t)
                    .px(px(10.))
                    .pt(px(12.))
                    .pb(px(2.)),
            );
            for i in [1, 3] {
                links = links.child(self.nav_entry(i, cx));
            }
        } else {
            for (pos, i) in self.ordered_tabs().into_iter().enumerate() {
                if !short && (pos == 2 || pos == 4) {
                    links = links.child(div().h(px(9.)));
                }
                links = links.child(self.nav_entry(i, cx));
            }
        }
        let mut logo = row()
            .justify_center()
            .w_full()
            .flex_shrink_0()
            .h(px(self.top()));
        if compact {
            logo = logo.child(mark(self.lib.dark, 24., true));
        } else {
            logo = logo
                .justify_between()
                .pl(px(8.))
                .child(
                    column()
                        .gap(px(2.))
                        .child(mark(self.lib.dark, 88., false))
                        .when(!short, |d| {
                            d.child(
                                meta("Nocturne Folio · 0.3", t)
                                    .text_size(px(10.))
                                    .line_height(px(14.)),
                            )
                        }),
                )
                .child(self.icon_button(
                    cx,
                    "rail-toggle",
                    Icon::Menu,
                    "Collapse navigation · Ctrl+B",
                    |s, _, _| s.toggle_rail(),
                ));
        }
        let mut rail = column()
            .id("nav")
            .role(Role::Navigation)
            .aria_label("Main navigation")
            .h_full()
            .w(px(self.rail_width()))
            .flex_shrink_0()
            .bg(rgb(t.surface))
            .border_r_1()
            .border_color(rgb(t.rule))
            .px(px(if compact { 6. } else { 12. }))
            .pb(px(if short { 4. } else { 10. }))
            .overflow_y_scroll()
            .child(logo);
        if compact {
            rail = rail.child(row().justify_center().child(self.icon_button(
                cx,
                "rail-toggle",
                Icon::Menu,
                "Expand navigation · Ctrl+B",
                |s, _, _| s.toggle_rail(),
            )));
        }
        rail = rail
            .child(links)
            .child(div().flex_1().min_h(px(if short { 2. } else { 14. })));
        if !compact
            && self.viewport.1 >= 592.
            && let Some(task) = self
                .lib
                .transfers
                .iter()
                .filter(|j| j.state.pending())
                .min_by_key(|j| match j.state {
                    TransferState::Active => 0,
                    TransferState::Queued => 1,
                    _ => 2,
                })
        {
            let phase = match task.state {
                TransferState::Active => "Downloading",
                TransferState::Queued => "Queued",
                TransferState::Pausing => "Pausing",
                TransferState::Paused => "Paused",
                TransferState::Cancelling => "Canceling",
                _ => unreachable!(),
            };
            rail = rail.child(
                self.trigger("nav-progress", "Show transfers", cx, |s, w, c| {
                    s.go(3, w, c)
                })
                .flex()
                .flex_col()
                .p(px(10.))
                .mb(px(6.))
                .gap(px(4.))
                .rounded(px(8.))
                .bg(rgb(t.surface_1))
                .border_1()
                .border_color(rgb(t.rule))
                .hover(move |d| d.bg(rgb(t.surface_2)))
                .child(
                    row()
                        .justify_between()
                        .child(
                            meta(self.tr(phase), t)
                                .text_color(rgb(t.primary))
                                .font_weight(FontWeight::SEMIBOLD),
                        )
                        .child(folio_num(
                            format!("{}/{}", task.done, task.gallery.pages),
                            11.,
                        )),
                )
                .child(
                    div()
                        .text_size(px(12.))
                        .truncate()
                        .child(task.gallery.title.clone()),
                )
                .child(meter(task.done, task.gallery.pages, t)),
            );
        }
        if !compact && !short {
            rail = rail.child(div().h(px(1.)).w_full().bg(rgb(t.rule)).my(px(4.)));
        }
        rail.child(self.nav_entry(7, cx)).into_any_element()
    }
    pub(super) fn render_stage(&mut self, w: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme();
        let label = if self.active.is_some() {
            "Details"
        } else {
            NAV[self.tab].0
        };
        let header = row()
            .w_full()
            .h(px(self.top()))
            .flex_shrink_0()
            .justify_between()
            .child(heading(self.tr(label), 24.))
            .child(
                row()
                    .gap(px(6.))
                    .child(self.icon_button(
                        cx,
                        "global-search",
                        Icon::Search,
                        "Focus search · Ctrl+F",
                        |s, w, c| s.focus_search(w, c),
                    ))
                    .child(
                        self.trigger("commands", "Commands · Ctrl+K", cx, Self::open_palette)
                            .aria_keyshortcuts("Control+K")
                            .flex()
                            .gap_2()
                            .items_center()
                            .h(px(32.))
                            .rounded(px(6.))
                            .px(px(10.))
                            .bg(rgb(t.surface_1))
                            .border_1()
                            .border_color(rgb(t.rule))
                            .focus_visible(move |s| s.border_2().border_color(rgb(t.focus)))
                            .hover(move |h| h.bg(rgb(t.surface_2)))
                            .child(Icon::Commands.draw(15., t.muted))
                            .when(self.available > 520., |d| {
                                d.child(
                                    div()
                                        .text_size(px(13.))
                                        .text_color(rgb(t.ink))
                                        .child(self.tr("Commands")),
                                )
                            })
                            .child(
                                div()
                                    .px(px(5.))
                                    .py(px(1.))
                                    .rounded(px(4.))
                                    .bg(rgb(t.surface_2))
                                    .text_size(px(11.))
                                    .text_color(rgb(t.muted))
                                    .child("Ctrl+K"),
                            ),
                    ),
            );
        let mut stage = column()
            .flex_1()
            .h_full()
            .overflow_hidden()
            .px(px(self.margin()))
            .pb(px(10.))
            .child(header);
        if self.protected || self.save_error {
            stage = stage.child(
                row()
                    .flex_shrink_0()
                    .bg(rgb(t.danger_subtle))
                    .border_1()
                    .border_color(rgb(t.danger))
                    .rounded(px(6.))
                    .px(px(10.))
                    .py(px(6.))
                    .mb_2()
                    .text_color(rgb(t.danger))
                    .child(div().flex_1().child(if self.protected {
                        "Library unreadable or newer than Koma. Saving is off. Your file is intact."
                    } else {
                        "Changes could not be saved. Check the data folder and free space."
                    }))
                    .child(self.button(
                        cx,
                        "recover-profile",
                        Secondary,
                        if self.protected {
                            "Recovery"
                        } else {
                            "Retry save"
                        },
                        |s, w, c| {
                            if s.protected {
                                s.go(7, w, c);
                                s.settings.section = settings::Section::Storage;
                            } else {
                                s.save_error = false;
                                s.save();
                            }
                        },
                    )),
            );
        }
        if !self.status.is_empty() {
            stage = stage.child(
                row()
                    .px(px(10.))
                    .py(px(6.))
                    .mb_2()
                    .rounded(px(6.))
                    .bg(rgb(t.surface_1))
                    .border_1()
                    .border_color(rgb(t.rule))
                    .flex_shrink_0()
                    .child(Icon::Info.draw(16., t.info))
                    .child(div().flex_1().child(self.status.clone()))
                    .child(self.icon_button(
                        cx,
                        "dismiss-notice",
                        Icon::Close,
                        "Dismiss message",
                        |s, _, _| s.status.clear(),
                    )),
            );
        }
        if self.clipboard_link.is_some() {
            stage = stage.child(
                row()
                    .flex_shrink_0()
                    .child(meta("Gallery link on clipboard", t))
                    .child(
                        self.button(cx, "open-clipboard", Secondary, "Open", |s, _, _| {
                            if let Some(link) = s.clipboard_link.take() {
                                s.open_link(link);
                            }
                        }),
                    )
                    .child(self.icon_button(
                        cx,
                        "ignore-clipboard",
                        Icon::Close,
                        "Dismiss link",
                        |s, _, _| s.clipboard_link = None,
                    )),
            );
        }
        if self.exit_prompt.is_some() {
            stage = stage.child(
                row()
                    .flex_wrap()
                    .mb_2()
                    .child(meta("Press Back again to close Koma.", t))
                    .child(self.button(cx, "close-koma", Secondary, "Close Koma", Self::close))
                    .child(self.button(cx, "keep-open", Quiet, "Cancel", |s, _, _| {
                        s.exit_prompt = None
                    })),
            );
        }
        let body = if self.active.is_some() && self.split_collection() {
            self.render_split(w, cx)
        } else if self.active.is_some() {
            self.render_detail(w, cx)
        } else {
            match self.tab {
                3 => self.render_downloads(w, cx),
                7 => self.render_settings(cx),
                0 if self.lib.entries.is_empty() => self.first_visit(cx),
                _ => self.render_collection(w, cx),
            }
        };
        stage
            .child(
                column()
                    .relative()
                    .min_h_0()
                    .flex_1()
                    .w_full()
                    .child(body)
                    .when(self.active.is_none() && !matches!(self.tab, 3 | 7), |d| {
                        d.children(self.tool_panel(cx))
                    }),
            )
            .into_any_element()
    }
    fn open_palette(&mut self, w: &mut Window, cx: &mut Context<Self>) {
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
    fn commands(&self, cx: &App) -> Vec<Command> {
        let text = &self.commands.read(cx).content;
        if koma_desktop::instance::open_address(text).is_ok() {
            return vec![Command::Open];
        }
        let text = text.to_lowercase();
        (0..8)
            .map(Command::Visit)
            .chain([
                Command::Search,
                Command::Setup,
                Command::Theme,
                Command::ToggleRail,
                Command::Fullscreen,
                Command::Paste,
                Command::Quick,
                Command::Back,
            ])
            .chain(Layout::ALL.map(Command::Layout))
            .filter(|item| {
                let (label, key, _) = item.label(self.lib.dark);
                format!("{label} {key} {}", self.tr(label))
                    .to_lowercase()
                    .contains(text.trim())
            })
            .collect()
    }
    fn execute(&mut self, cmd: Command, w: &mut Window, cx: &mut Context<Self>) {
        self.close_palette(w, cx);
        match cmd {
            Command::Visit(i) => self.go(i, w, cx),
            Command::Back => self.go_back(w, cx),
            Command::Quick => self.quick_searches(w, cx),
            Command::Theme => {
                self.lib.manual_theme = true;
                self.lib.dark = !self.lib.dark;
                self.apply_preferences(cx);
                self.save();
            }
            Command::Search => self.focus_search(w, cx),
            Command::ToggleRail => self.toggle_rail(),
            Command::Fullscreen => w.toggle_fullscreen(),
            Command::Setup => self.setup(w, cx),
            Command::Layout(mode) => {
                self.go(2, w, cx);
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
        let visible = ((self.viewport.1 - 142.) / 36.).floor().clamp(3., 10.) as usize;
        let start = self.command_index.saturating_sub(visible - 1);
        let mut panel = column()
            .id("command-panel")
            .role(Role::Dialog)
            .aria_label("Commands")
            .p_3()
            .gap_1()
            .w(px(480f32.min(self.viewport.0 - 32.)))
            .border_1()
            .border_color(rgb(t.rule))
            .rounded(px(10.))
            .bg(rgb(t.surface_1))
            .occlude()
            .child(self.commands.clone());
        for (i, cmd) in commands
            .iter()
            .copied()
            .enumerate()
            .skip(start)
            .take(visible)
        {
            let (text, key, icon) = cmd.label(self.lib.dark);
            let id = format!("command-{text}");
            let text = self.tr(text);
            let active = i == self.command_index;
            panel = panel.child(
                self.trigger(id, text, cx, move |s, w, c| s.execute(cmd, w, c))
                    .aria_selected(active)
                    .tab_stop(false)
                    .h(px(34.))
                    .px(px(10.))
                    .rounded(px(6.))
                    .flex()
                    .gap_3()
                    .items_center()
                    .when(active, |d| {
                        d.bg(rgb(t.selection))
                            .text_color(rgb(t.ink))
                            .font_weight(FontWeight::SEMIBOLD)
                            .aria_active_descendant()
                    })
                    .hover(move |d| d.bg(rgb(t.surface_2)))
                    .child(icon.draw(16., if active { t.primary } else { t.muted }))
                    .child(div().flex_1().child(text))
                    .when(!key.is_empty(), |d| {
                        d.child(
                            div()
                                .px(px(6.))
                                .py(px(2.))
                                .rounded(px(4.))
                                .bg(rgb(t.surface_2))
                                .text_size(px(11.))
                                .text_color(rgb(t.muted))
                                .child(key),
                        )
                    }),
            );
        }
        if commands.is_empty() {
            panel = panel.child(meta("No matching command", t).py_3());
        }
        panel = panel.child(
            row()
                .pt(px(4.))
                .border_t_1()
                .border_color(rgb(t.rule))
                .justify_between()
                .child(meta("↑ ↓  Choose      Enter  Run      Esc  Close", t))
                .child(meta(
                    format!("{} · {}", self.tr("Commands"), commands.len()),
                    t,
                )),
        );
        div()
            .id("command-layer")
            .absolute()
            .inset_0()
            .flex()
            .justify_center()
            .items_start()
            .pt(px((self.viewport.1 * 0.1).min(70.)))
            .bg(rgba(0x110f0d88))
            .opacity(opacity)
            .occlude()
            .on_click(cx.listener(|s, _, w, c| {
                if s.palette {
                    s.close_palette(w, c);
                    c.notify();
                }
            }))
            .child(panel.on_click(|_, _, c| c.stop_propagation()))
            .into_any_element()
    }
    pub(super) fn handle_key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let key = e.keystroke.key.as_str();
        let mods = e.keystroke.modifiers;
        let primary = mods.control || (cfg!(target_os = "macos") && mods.platform);
        if cfg!(target_os = "macos") && mods.platform && key == "q" && !e.is_held {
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
        if !self.palette && self.shelf_overlay_key(e, w, cx) {
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if !self.palette && self.page > 0 && self.capture_reader_key(e, w, cx) {
            cx.stop_propagation();
            return;
        }
        if key == "k" && primary {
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
                    if let Some(cmd) = choices.get(self.command_index) {
                        self.execute(*cmd, w, cx)
                    }
                }
                _ => return,
            }
        } else if key == "l"
            && (mods == Modifiers::control()
                || (cfg!(target_os = "macos") && mods == Modifiers::command()))
            && !e.is_held
        {
            self.paste_link(cx);
        } else if self.maintenance_key(e, cx) {
            return;
        } else if key == "left" && mods.alt && !e.is_held {
            self.go_back(w, cx);
        } else if key == "r"
            && primary
            && mods.shift
            && self.tab == 7
            && self.active.is_none()
            && self.settings.section == settings::Section::Storage
        {
            self.reset_downloads(cx);
        } else if key == "f" && primary && mods.shift {
            self.quick_searches(w, cx);
        } else if key == "tab" {
            if mods.shift {
                w.focus_prev(cx)
            } else {
                w.focus_next(cx)
            }
        } else if primary && ("1"..="8").contains(&key) && key.len() == 1 {
            self.go((key.as_bytes()[0] - b'1') as usize, w, cx);
        } else if primary && key == "f" {
            self.focus_search(w, cx);
        } else if primary && key == "b" {
            self.toggle_rail();
        } else if key == "f11" {
            w.toggle_fullscreen();
        } else if key == "escape" {
            if self.opening_link.is_some() {
                self.cancel_link();
                self.status.clear();
                cx.notify();
                cx.stop_propagation();
                return;
            }
            self.exit_prompt = None;
            if self.page > 0 && self.close_reader_panel(w, cx) {
                cx.notify();
                cx.stop_propagation();
                return;
            }
            if self.active.is_some() {
                self.back(w, cx);
            } else if self.tab == 1 && self.search_tools == discover::Tools::Categories {
                self.set_categories(false, w, cx);
            } else {
                self.hint_open = false;
                self.hint = None;
                self.search_tools = Default::default();
                self.focus.focus(w, cx);
            }
        } else if self.page > 0 && self.active.is_some() {
            if self
                .active
                .as_ref()
                .is_some_and(|g| self.image_policy(g, self.page) != ImageAccess::Open)
            {
                return;
            }
            if !self.reader_key(e, w, cx) {
                return;
            }
        } else if let Some(g) = self.active.as_ref() {
            if key != "enter"
                || e.is_held
                || mods != Modifiers::default()
                || !self.focus.is_focused(w)
                || !self.can_resume_detail()
            {
                return;
            }
            self.resume_detail(g.clone(), w, cx);
        } else if matches!(self.tab, 3 | 7) || !self.collection_key(e, w, cx) {
            return;
        }
        cx.stop_propagation();
        cx.notify();
    }
}
