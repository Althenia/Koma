use super::*;

pub(super) const PANEL: f32 = 440.;
pub(super) const HEADER: f32 = 64.;
pub(super) const FOOTER: f32 = 128.;

#[derive(Clone, Copy)]
struct Frame {
    page: usize,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
}

impl Desk {
    pub(super) fn side_width(&self) -> f32 {
        let beside = matches!(
            self.reader.panel,
            Panel::Options | Panel::Keys | Panel::Sharper
        );
        if beside && !self.narrow() { PANEL } else { 0. }
    }
    fn bars_shown(&self) -> bool {
        matches!(self.reader.panel, Panel::Closed | Panel::Tools)
    }
    /// Bars that hide by themselves lie over the page. Bars that stay get their own room.
    fn bar_room(&self) -> (f32, f32) {
        if self.lib.reader.immersive || !self.bars_shown() {
            return (0., 0.);
        }
        let header = if self.reader.controls { HEADER } else { 0. };
        let footer = if self.reader.footer { FOOTER } else { 0. };
        if self.lib.reader.bottom_menu {
            (0., header + footer)
        } else {
            (header, footer)
        }
    }
    pub(super) fn stage_size(&self) -> (f32, f32) {
        let (above, below) = self.bar_room();
        (
            (self.viewport.0 - self.side_width()).max(1.),
            (self.viewport.1 - above - below).max(1.),
        )
    }
    fn sheet_size(&self, g: &Gallery, p: usize, pair: bool) -> (f32, f32) {
        let m = self.mode();
        let (w, h) = self.stage_size();
        let region = w * self.lib.reader.width(self.portrait());
        let width = if pair {
            ((region - self.spacing()) / 2.).max(1.)
        } else {
            region
        };
        let actual = self.image_size(g, p).filter(|_| !self.page_too_large(g, p));
        let source = actual.unwrap_or((2, 3));
        let (iw, ih) = if m.continuous() && m != ReadingMode::Vertical {
            let ih = h * self.lib.reader.width(self.portrait());
            (ih * source.0 as f32 / source.1.max(1) as f32, ih)
        } else {
            page_size(source, (width, h), m.fit(self.lib.fit))
        };
        let (iw, ih) = actual.map_or((iw, ih), |size| self.lib.reader.scaled_size(size, (iw, ih)));
        (iw * self.reader.zoom, ih * self.reader.zoom)
    }
    fn spacing(&self) -> f32 {
        self.lib.reader.space.min(32) as f32
    }
    fn extent(&self, g: &Gallery, p: usize) -> f32 {
        let (w, h) = self.sheet_size(g, p, false);
        if self.mode() == ReadingMode::Vertical {
            h
        } else {
            w
        }
    }
    fn pan_limit(&self) -> (f32, f32) {
        let Some(g) = &self.active else {
            return (0., 0.);
        };
        let (w, h) = self.stage_size();
        let m = self.mode();
        let pages = m.pages(self.page, g.pages, self.lib.reader.first_alone);
        let pair = pages.len() == 2;
        let mut width = if pair { self.spacing() } else { 0. };
        let mut height = 0f32;
        for p in pages {
            let (iw, ih) = self.sheet_size(g, p, pair);
            width += iw;
            height = height.max(ih);
        }
        (((width - w) * 0.5).max(0.), (height - h).max(0.))
    }
    pub(super) fn zoom(&mut self, factor: f32) {
        let old = self.reader.zoom;
        self.reader.zoom = factor.clamp(0.5, 4.);
        self.reader.offset *= self.reader.zoom / old;
        let (x, y) = self.pan_limit();
        self.reader.pan = (
            self.reader.pan.0.clamp(-x, x),
            self.reader.pan.1.clamp(0., y),
        );
    }
    pub(super) fn scroll_extent(&self) -> f32 {
        let (w, h) = self.stage_size();
        if matches!(
            self.mode(),
            ReadingMode::Horizontal | ReadingMode::HorizontalRtl
        ) {
            w
        } else {
            h
        }
    }
    pub(super) fn previous_screen_end(&mut self) {
        if self.mode().continuous() {
            if let Some(g) = &self.active {
                self.reader.offset = (self.extent(g, self.page) - self.scroll_extent()).max(0.);
            }
        } else {
            self.reader.pan.1 = self.pan_limit().1;
        }
    }
    pub(super) fn screen_turn(&mut self, d: isize) -> bool {
        let (w, h) = self.stage_size();
        if self.mode().continuous() {
            if self.lib.reader.turn_by == TurnBy::Adaptive
                && let Some(g) = &self.active
                && self.extent(g, self.page)
                    <= if self.mode() == ReadingMode::Vertical {
                        h
                    } else {
                        w
                    }
            {
                return false;
            }
            self.scroll_pages(self.scroll_extent() * d as f32 * 0.9);
            return true;
        }
        let limit = self.pan_limit().1;
        let target = (self.reader.pan.1 + d as f32 * h * 0.9).clamp(0., limit);
        if target == self.reader.pan.1 {
            return false;
        }
        self.reader.pan.1 = target;
        true
    }
    fn mark_scroll(&mut self, delta: f32) {
        self.reader.scrolled = Some(Instant::now());
        if let Some(visible) = self.lib.reader.bar_visibility(delta) {
            self.reader.footer = visible;
            if self.lib.reader.bottom_menu {
                self.reader.controls = visible;
            }
        }
        if self.lib.reader.suppress_taps {
            self.reader.tap = None;
        }
    }
    pub(super) fn scroll_pages(&mut self, delta: f32) {
        if delta == 0. {
            return;
        }
        self.mark_scroll(delta);
        let Some(g) = &self.active else { return };
        let total = g.pages;
        let m = self.mode();
        if !m.continuous() {
            let limit = self.pan_limit().1;
            let y = (self.reader.pan.1 + delta).clamp(0., limit);
            if self.reader.pan.1 != y {
                self.reader.pan.1 = y;
            } else {
                self.reader.wheel += delta;
                if self.reader.wheel.abs() >= 48. {
                    let prev = self.reader.wheel < 0.;
                    self.reader.wheel = 0.;
                    let step = if prev == m.rtl() { 1 } else { -1 };
                    let p = m.turn(self.page, total, step, self.lib.reader.first_alone);
                    if p != self.page {
                        self.goto_page(p);
                        if prev {
                            self.reader.pan.1 = self.pan_limit().1;
                        }
                    }
                }
            }
            return;
        }
        let gap = self.spacing();
        let viewport = self.scroll_extent();
        let mut offset = self.reader.offset + delta;
        let mut p = self.page;
        for _ in 0..16 {
            let extent = self.extent(g, p);
            if offset < 0. && p > 1 {
                p -= 1;
                offset += self.extent(g, p) + gap;
            } else if offset >= extent + gap && p < total {
                offset -= extent + gap;
                p += 1;
            } else {
                if p == total {
                    offset = offset.min((extent - viewport).max(0.));
                }
                break;
            }
        }
        self.goto_page(p);
        self.reader.offset = offset.max(0.);
    }
    pub(super) fn visible_pages(&self, g: &Gallery) -> Vec<usize> {
        self.frames(g).into_iter().map(|f| f.page).collect()
    }
    fn frames(&self, g: &Gallery) -> Vec<Frame> {
        let m = self.mode();
        let (w, h) = self.stage_size();
        let mut frames = Vec::with_capacity(3);
        let (mx, my) = self.pan_limit();
        let (dx, dy) = (
            self.reader.pan.0.clamp(-mx, mx),
            self.reader.pan.1.clamp(0., my),
        );
        if m.continuous() {
            let vertical = m == ReadingMode::Vertical;
            let mut pos = -self.reader.offset.min(self.extent(g, self.page));
            for page in self.page..=g.pages.min(self.page.saturating_add(15)) {
                let (width, height) = self.sheet_size(g, page, false);
                let x = if vertical {
                    (w - width) * 0.5 + dx
                } else if m.rtl() {
                    w - pos - width
                } else {
                    pos
                };
                let y = if vertical {
                    pos
                } else {
                    (h - height).max(0.) * 0.5 - dy
                };
                frames.push(Frame {
                    page,
                    x,
                    y,
                    width,
                    height,
                });
                pos += if vertical { height } else { width };
                pos += self.spacing();
                if pos >= if vertical { h } else { w } {
                    break;
                }
            }
        } else {
            let pages = m.pages(self.page, g.pages, self.lib.reader.first_alone);
            let pair = pages.len() == 2;
            let mut total = if pair { self.spacing() } else { 0. };
            for page in pages {
                let (width, height) = self.sheet_size(g, page, pair);
                total += width;
                frames.push(Frame {
                    page,
                    width,
                    height,
                    x: 0.,
                    y: (h - height).max(0.) * 0.5 - dy.min((height - h).max(0.)),
                });
            }
            let mut x = (w - total) * 0.5 + dx;
            for frame in &mut frames {
                frame.x = x;
                x += frame.width + self.spacing();
            }
        }
        frames
    }
    pub(super) fn page_too_large(&self, g: &Gallery, page: usize) -> bool {
        self.image_bytes(g, page)
            .is_some_and(|n| self.lib.reader.limit.exceeded(n))
    }
    fn page_layer(&self, g: &Gallery, frame: Frame, cx: &Context<Self>) -> AnyElement {
        let Frame {
            page,
            x,
            y,
            width,
            height,
        } = frame;
        let image = self.displayed_image(g, page);
        let too_large = self.page_too_large(g, page);
        let mut layer = div()
            .absolute()
            .left(px(x))
            .top(px(y))
            .w(px(width))
            .h(px(height))
            .overflow_hidden()
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |s, e: &MouseDownEvent, w, cx| {
                    if s.reader.panel == Panel::Closed {
                        s.open_page_menu(Some(e.position), w, cx);
                        s.reader.selected = page;
                        cx.notify();
                        cx.stop_propagation();
                    }
                }),
            );
        if !too_large && let Some(image) = image {
            return layer
                .child(
                    img(image)
                        .size_full()
                        .object_fit(ObjectFit::Contain)
                        .opacity(self.lib.reader.brightness.clamp(20, 100) as f32 / 100.),
                )
                .into_any_element();
        }
        let t = self.theme();
        let (w, h) = self.stage_size();
        let start_x = (-x).max(0.);
        let start_y = (-y).max(0.);
        let state = div()
            .absolute()
            .left(px(start_x))
            .top(px(start_y))
            .w(px((width - start_x).min(w - x.max(0.)).max(1.)))
            .h(px((height - start_y).min(h - y.max(0.)).max(1.)))
            .flex()
            .flex_col()
            .justify_end()
            .p(px(44.))
            .bg(rgb(t.raised))
            .text_color(rgb(t.ink))
            .child(folio_num(page.to_string(), 72.).text_color(rgb(t.edge)));
        let title = |text: &'static str| heading(text, 28.).mt(px(14.));
        let state = if too_large {
            state
                .child(title("This page is over your size limit"))
                .child(
                    div()
                        .mt(px(8.))
                        .text_color(rgb(t.second))
                        .child(format!("{} KiB", self.lib.reader.limit.max_kib)),
                )
                .child(row().mt(px(22.)).gap(px(24.)).child(self.button(
                    cx,
                    format!("reader-limit-{page}"),
                    ButtonKind::Primary,
                    "Change limit",
                    |s, _, cx| s.open_reading_settings(cx),
                )))
        } else if self.image_failed(g, page) {
            let reason = if g.site == Site::Local {
                self.tr("The file could not be read. The other pages are fine.")
                    .to_string()
            } else {
                format!(
                    "{} {}",
                    g.site.name(),
                    self.tr("did not send this page. The other pages are fine.")
                )
            };
            state
                .child(title("This page did not load"))
                .child(
                    div()
                        .mt(px(8.))
                        .text_size(px(16.))
                        .line_height(px(24.))
                        .text_color(rgb(t.second))
                        .child(reason),
                )
                .child(
                    row()
                        .mt(px(22.))
                        .gap(px(24.))
                        .flex_wrap()
                        .child(self.action(
                            cx,
                            format!("retry-page-{page}"),
                            ButtonKind::Primary,
                            Icon::Refresh,
                            "Load again",
                            move |s, _, _| {
                                if let Some(g) = s.active.clone() {
                                    s.retry_image(&g, page);
                                }
                            },
                        ))
                        .when(page < g.pages, |el| {
                            el.child(self.button(
                                cx,
                                format!("skip-page-{page}"),
                                ButtonKind::Quiet,
                                "Skip this page",
                                move |s, _, _| s.goto_page(page + 1),
                            ))
                        }),
                )
        } else {
            state.child(title("Loading page…"))
        };
        layer = layer.child(state.occlude());
        layer.into_any_element()
    }
    fn move_canvas(&mut self, e: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if !e.dragging() {
            self.reader.drag = None;
            self.reader.moved = Some(Instant::now());
            let edge = f32::from(self.lib.reader.edge_width.min(64));
            if (!self.reader.controls || !self.reader.footer)
                && self.reader.seek.is_none()
                && (self.lib.reader.immersive
                    || f32::from(e.position.y) < edge
                    || f32::from(e.position.y) > self.viewport.1 - edge)
            {
                self.reader.toggle_controls(true);
                cx.notify();
            }
            return;
        }
        let Some(mut drag) = self.reader.drag else {
            return;
        };
        let d = e.position - drag.origin;
        if !drag.moved && f32::from(d.x).abs() + f32::from(d.y).abs() < 5. {
            return;
        }
        drag.moved = true;
        let delta = e.position - drag.last;
        drag.last = e.position;
        self.reader.drag = Some(drag);
        if let Some(initial) = drag.zoom {
            self.zoom(initial * 2f32.powf(-f32::from(d.y) / 150.));
            cx.notify();
            return;
        }
        let (x, y) = self.pan_limit();
        let (dx, dy) = (f32::from(delta.x), f32::from(delta.y));
        if self.mode().continuous() {
            let shift = match self.mode() {
                ReadingMode::Vertical => -dy,
                ReadingMode::HorizontalRtl => dx,
                _ => -dx,
            };
            self.scroll_pages(shift);
        } else if y > 0. {
            self.mark_scroll(-dy);
        }
        self.reader.pan = (
            (self.reader.pan.0 + dx).clamp(-x, x),
            (self.reader.pan.1 - dy).clamp(0., y),
        );
        cx.notify();
    }
    fn apply_tap(&mut self, action: TapAction) {
        match action {
            TapAction::Left => self.turn(-1),
            TapAction::Right => self.turn(1),
            TapAction::Previous => self.logical_turn(-1),
            TapAction::Next => self.logical_turn(1),
            TapAction::Menu => self.reader.toggle_controls(!self.reader.controls),
            TapAction::None => (),
        }
    }
    fn release_canvas(&mut self, e: &MouseUpEvent, w: &mut Window, cx: &mut Context<Self>) {
        let Some(drag) = self.reader.drag.take() else {
            return;
        };
        if drag.moved || drag.ignore || self.reader.panel != Panel::Closed {
            return;
        }
        if drag.double && self.lib.reader.double_zoom {
            self.zoom(if self.reader.zoom > 1. { 1. } else { 2. });
            cx.notify();
            return;
        }
        let (width, height) = self.stage_size();
        let action = self.lib.reader.tap(
            f32::from(e.position.x) / width,
            (f32::from(e.position.y) - self.bar_room().0) / height,
        );
        if self.lib.reader.double_zoom || self.lib.reader.drag_zoom {
            #[cfg(windows)]
            let millis = {
                #[link(name = "user32")]
                unsafe extern "system" {
                    fn GetDoubleClickTime() -> u32;
                }
                u64::from(unsafe { GetDoubleClickTime() })
            };
            #[cfg(not(windows))]
            let millis = 400;
            let delay = cx
                .background_executor()
                .timer(Duration::from_millis(millis));
            self.reader.tap = Some(cx.spawn_in(w, async move |view, cx| {
                delay.await;
                let _ = view.update_in(cx, |s, w, cx| {
                    s.reader.tap = None;
                    if w.is_window_active()
                        && s.page > 0
                        && !s.palette
                        && s.reader.panel == Panel::Closed
                        && s.reader_visible()
                    {
                        s.apply_tap(action);
                        cx.notify();
                    }
                });
            }));
        } else {
            self.apply_tap(action);
            cx.notify();
        }
    }
    fn held_pages(&self, g: &Gallery) -> Vec<usize> {
        let mut pages = self
            .frames(g)
            .iter()
            .map(|frame| frame.page)
            .collect::<Vec<_>>();
        let last = pages.iter().copied().max().unwrap_or(self.page);
        let offline = g.site == Site::Local || self.offline(g);
        let ahead = last.saturating_add(self.lib.reader.preload(offline));
        pages.extend(last + 1..=ahead.min(g.pages));
        pages
    }
    pub(super) fn page_canvas(&mut self, g: &Gallery, cx: &Context<Self>) -> AnyElement {
        let (w, h) = self.stage_size();
        let frames = self.frames(g);
        let last = frames.iter().map(|f| f.page).max().unwrap_or(self.page);
        let layers = frames
            .into_iter()
            .map(|frame| self.page_layer(g, frame, cx))
            .collect::<Vec<_>>();
        let offline = g.site == Site::Local || self.offline(g);
        let mut distance = 0.;
        for n in 0..self.lib.reader.preload(offline) {
            let Some(page) = last.checked_add(n + 1).filter(|p| *p <= g.pages) else {
                break;
            };
            if !self.lib.reader.can_preload(offline, n, distance, h) {
                break;
            }
            if self.image(g, page).is_none() && !self.image_failed(g, page) {
                break;
            }
            if self.image_size(g, page).is_none() && !self.image_failed(g, page) {
                break;
            }
            distance += if self.mode().continuous() {
                self.extent(g, page)
            } else {
                self.sheet_size(g, page, false).1
            } + self.spacing();
        }
        let stage = div()
            .relative()
            .w(px(w))
            .h(px(h))
            .flex_none()
            .overflow_hidden()
            .children(layers);
        if self.reader.panel != Panel::Closed {
            return stage
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|s, _, w, cx| {
                        s.close_reader_panel(w, cx);
                    }),
                )
                .into_any_element();
        }
        stage
            .id("reader-canvas")
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|s, e: &MouseDownEvent, w, cx| {
                    w.focus(&s.focus, cx);
                    let ignore = s.layer.is_some()
                        || s.lib.reader.suppress_taps
                            && (s.reader.automatic && s.lib.reader.auto_scroll
                                || s.reader
                                    .scrolled
                                    .is_some_and(|t| t.elapsed() < Duration::from_millis(180)));
                    s.reader.tap = None;
                    s.reader.play(false);
                    s.reader.drag = Some(Drag {
                        ignore,
                        zoom: (s.lib.reader.drag_zoom
                            && (e.click_count == 2 || e.modifiers.control))
                            .then_some(s.reader.zoom),
                        double: e.click_count == 2,
                        origin: e.position,
                        last: e.position,
                        moved: false,
                    });
                }),
            )
            .on_mouse_move(cx.listener(Self::move_canvas))
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|s, _, _, _| s.reader.drag = None),
            )
            .on_mouse_up(MouseButton::Left, cx.listener(Self::release_canvas))
            .on_pinch(cx.listener(|s, e: &PinchEvent, _, cx| {
                s.reader.tap = None;
                s.reader.drag = None;
                s.reader.play(false);
                s.zoom(s.reader.zoom * (1. + e.delta));
                cx.notify();
            }))
            .on_scroll(cx.listener(|s, e: &ScrollEvent, _, cx| {
                let d = e.delta.pixel_delta(px(52.));
                let (x, y) = (f32::from(d.x), f32::from(d.y));
                if e.modifiers.control {
                    s.reader.tap = None;
                    s.reader.play(false);
                    s.zoom(s.reader.zoom * (1. + y * 0.002));
                } else {
                    let amount = if x.abs() > y.abs() {
                        if s.mode().rtl() { x } else { -x }
                    } else {
                        -y
                    };
                    s.reader.play(false);
                    let direction = if s.lib.reader.invert_wheel { -1. } else { 1. };
                    s.scroll_pages(amount * direction * s.lib.reader.wheel_scale());
                }
                cx.notify();
                cx.stop_propagation();
            }))
            .into_any_element()
    }
    pub(in crate::ui) fn render_reader(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.in_reader_colors(|s| s.reader_view(w, cx))
    }
    pub(super) fn in_reader_colors<R>(&mut self, draw: impl FnOnce(&mut Self) -> R) -> R {
        let dark = Theme::accent(true, self.lib.dark_accent);
        let chosen = std::mem::replace(&mut self.colors, dark);
        let drawn = draw(self);
        self.colors = chosen;
        drawn
    }
    fn reader_view(&mut self, w: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(g) = self.active.clone().filter(|g| g.pages > 0) else {
            return div().into_any_element();
        };
        self.prepare_enhancement(cx);
        self.schedule_reader(w, cx);
        let t = self.theme();
        let mut stage = div()
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(rgb(t.reader))
            .text_color(rgb(t.ink));
        if self.lib.reader.side_buttons || self.reader.capture.is_some() {
            stage = self.side_input(stage, cx);
        }
        let opacity = if let Some(start) = self.reader.turned
            && self.lib.reader.animate_turn(self.motion)
        {
            let progress =
                start.elapsed().as_secs_f32() * 1000. / koma_desktop::theme::ENTER_MS as f32;
            if progress < 1. {
                self.animation_frame(w, cx);
            } else {
                self.reader.turned = None;
            }
            progress.min(1.)
        } else {
            1.
        };
        let compared = (self.reader.panel == Panel::Sharper)
            .then(|| self.comparison(&g))
            .flatten();
        let pictures = compared.unwrap_or_else(|| self.page_canvas(&g, cx));
        let held = self.held_pages(&g);
        self.keep_pages(&g.url, &held, cx);
        stage = stage.child(
            div()
                .absolute()
                .top(px(self.bar_room().0))
                .left_0()
                .opacity(opacity)
                .child(pictures),
        );
        if self.bars_shown() {
            if self.reader.controls && !self.lib.reader.bottom_menu {
                stage = stage.child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .right_0()
                        .child(self.reader_header(&g, cx)),
                );
            }
            let mut bottom = column().absolute().bottom_0().left_0().right_0();
            if self.reader.controls && self.lib.reader.bottom_menu {
                bottom = bottom.child(self.reader_header(&g, cx));
            }
            if self.reader.footer {
                bottom = bottom.child(self.reader_footer(&g, cx));
            }
            stage = stage.child(bottom);
            if !self.reader.footer && self.lib.reader.show_position {
                stage = stage.child(
                    folio_num(
                        format!(
                            "{} {} {}",
                            self.folio(&g, self.page),
                            self.tr("of"),
                            g.pages
                        ),
                        16.,
                    )
                    .absolute()
                    .bottom(px(14.))
                    .right(px(20.))
                    .text_color(rgb(t.third)),
                );
            }
        }
        match self.reader.panel {
            Panel::Closed => {}
            Panel::Tools => stage = stage.child(self.page_menu(&g, cx)),
            Panel::Options => stage = stage.child(self.options_panel(cx)),
            Panel::Pages => stage = stage.child(self.all_pages(&g, cx)),
            Panel::Keys => {
                stage = stage.child(self.tap_areas(cx)).child(self.keys_panel(cx));
            }
            Panel::Sharper => stage = stage.child(self.sharper_panel(cx)),
            Panel::Inspect => stage = stage.child(self.inspect_page(&g, cx)),
        }
        if !self.reader.notice.is_empty() {
            stage = stage.child(
                div()
                    .absolute()
                    .bottom(px(144.))
                    .left_0()
                    .w(px(self.stage_size().0))
                    .flex()
                    .justify_center()
                    .child(self.button(
                        cx,
                        "reader-notice",
                        ButtonKind::Secondary,
                        self.reader.notice.clone(),
                        |s, _, _| s.reader.notice.clear(),
                    )),
            );
        }
        stage.into_any_element()
    }
}
