use super::*;
use koma_desktop::page_turn::{Bounce, Turn};

mod bindings;
mod canvas;
mod controls;
mod detail;
mod enhance;
mod export;
mod pages;
mod preferences;
#[cfg(windows)]
mod share;
mod tools;

pub(super) use detail::DetailMemo;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Panel {
    #[default]
    Closed,
    Tools,
    Options,
    Pages,
    Keys,
    Sharper,
    Inspect,
    Enhance,
}

#[derive(Clone, Copy)]
struct Drag {
    origin: Point<Pixels>,
    last: Point<Pixels>,
    moved: bool,
    double: bool,
    zoom: Option<f32>,
    ignore: bool,
    /// The drag pulls a page over: which way across the screen, and how wide the leaf is.
    turning: Option<(f32, f32)>,
    cancelled: bool,
}

pub(super) struct Reader {
    sr: enhance::Upscaler,
    panel: Panel,
    controls: bool,
    hide: Option<Task<()>>,
    automatic: bool,
    tick: Option<Task<()>>,
    seek: Option<usize>,
    seek_focus: FocusHandle,
    hover: Option<usize>,
    moved: Option<Instant>,
    drag: Option<Drag>,
    preview: usize,
    selected: usize,
    menu_at: Point<Pixels>,
    pages_scroll: UniformListScrollHandle,
    keys_open: bool,
    tools_epoch: u64,
    capture: Option<ReaderCommand>,
    side_press: Option<usize>,
    tap: Option<Task<()>>,
    scrolled: Option<Instant>,
    turned: Option<Instant>,
    flip: Option<Turn>,
    // A bookmark can open at either side of a spread. Reversing the next turn
    // returns to that exact page, even after the animation has settled.
    previous_turn: Option<(usize, usize, ReadingMode)>,
    bounce: Bounce,
    clock: Option<Instant>,
    footer: bool,
    #[cfg(windows)]
    share: Option<share::PageShare>,
    detail: String,
    detail_scroll: ScrollHandle,
    confirm: Option<&'static str>,
    refreshing: bool,
    exporting: bool,
    pub(super) notice: String,
    zoom: f32,
    pan: (f32, f32),
    offset: f32,
    wheel: f32,
    webtoon: bool,
    awake: bool,
}

impl Reader {
    pub(super) fn new(cx: &mut App) -> Self {
        Self {
            sr: Default::default(),
            panel: Panel::Closed,
            controls: true,
            hide: None,
            automatic: false,
            tick: None,
            seek: None,
            seek_focus: cx.focus_handle(),
            hover: None,
            moved: None,
            drag: None,
            preview: 1,
            selected: 1,
            menu_at: Point::default(),
            pages_scroll: UniformListScrollHandle::new(),
            keys_open: false,
            tools_epoch: 0,
            capture: None,
            side_press: None,
            tap: None,
            scrolled: None,
            turned: None,
            flip: None,
            previous_turn: None,
            bounce: Bounce::default(),
            clock: None,
            footer: true,
            #[cfg(windows)]
            share: None,
            detail: String::new(),
            detail_scroll: ScrollHandle::new(),
            confirm: None,
            refreshing: false,
            exporting: false,
            notice: String::new(),
            zoom: 1.,
            pan: (0., 0.),
            offset: 0.,
            wheel: 0.,
            webtoon: false,
            awake: false,
        }
    }
    fn reset_position(&mut self) {
        self.pan = (0., 0.);
        self.offset = 0.;
        self.wheel = 0.;
        self.tap = None;
        self.tick = None;
    }
    pub(super) fn toggle_controls(&mut self, visible: bool) {
        self.controls = visible;
        self.footer = visible;
        self.hide = None;
    }
    fn play(&mut self, on: bool) {
        self.tap = None;
        self.automatic = on;
        self.tick = None;
    }
    fn keep_awake(&mut self, enabled: bool) {
        if self.awake == enabled {
            return;
        }
        #[cfg(windows)]
        {
            #[link(name = "kernel32")]
            unsafe extern "system" {
                fn SetThreadExecutionState(flags: u32) -> u32;
            }
            if unsafe { SetThreadExecutionState(if enabled { 0x80000002 } else { 0x80000000 }) }
                == 0
            {
                self.notice = "Windows could not change the display sleep setting.".into();
                return;
            }
        }
        self.awake = enabled;
    }
}

impl Desk {
    fn reader_visible(&self) -> bool {
        self.page > 0
            && self
                .active
                .as_ref()
                .is_some_and(|g| self.image_policy(g, self.page) == ImageAccess::Open)
    }
    pub(super) fn suspend_reader(&mut self) {
        self.reader.hide = None;
        self.reader.play(false);
        self.reader.keep_awake(false);
        self.reader.drag = None;
        self.reader.tap = None;
        self.reader.side_press = None;
        self.reader.capture = None;
        self.reader.seek = None;
        self.reader.hover = None;
    }
    pub(super) fn leave_reader(&mut self, cx: &mut App) {
        self.clear_enhanced(cx);
        self.keep_pages("", &[], cx);
        self.reset_reader();
    }
    fn reset_reader(&mut self) {
        self.reader.previous_turn = None;
        self.reader.sr.pages.cancel();
        self.suspend_reader();
        self.reader.scrolled = None;
        self.reader.turned = None;
        self.reader.flip = None;
        self.reader.bounce = Bounce::default();
        self.reader.clock = None;
        #[cfg(windows)]
        {
            self.reader.share = None;
        }
        self.reader.toggle_controls(true);
        self.reader.panel = Panel::Closed;
        self.reader.tools_epoch = self.reader.tools_epoch.wrapping_add(1);
        self.reader.keys_open = false;
        self.reader.confirm = None;
        self.reader.notice.clear();
    }

    pub(super) fn show(&mut self, g: Gallery, p: usize) {
        if g.pages == 0 {
            return;
        }
        if self.page == 0 || self.active.as_ref().is_none_or(|item| item.url != g.url) {
            self.reset_reader();
            self.reader.zoom = 1.;
            if self.active.as_ref().is_none_or(|item| item.url != g.url) {
                self.revealed = None;
            }
            self.reader.webtoon = self.lib.reader.webtoon(&g);
            if self.page == 0 {
                self.reader.play(self.lib.reader.turn_by_itself);
            }
        } else {
            let adjacent = [1, -1]
                .into_iter()
                .any(|d| self.screen_after(&g, self.page, d) == p);
            self.begin_turn(&g, p.clamp(1, g.pages));
            self.reader.previous_turn = (adjacent && self.page != p && self.mode().spread())
                .then_some((self.page, p, self.mode()));
        }
        self.reader.sr.pages.cancel();
        self.reader.notice.clear();
        self.page = p.clamp(1, g.pages);
        self.reader.reset_position();
        if self.image_policy(&g, self.page) == ImageAccess::Open {
            self.lib.read(&g, self.page);
        }
        self.active = Some(g);
        self.invalidate();
        self.save();
    }

    fn goto_page(&mut self, p: usize) {
        if let Some(g) = self.active.as_ref().filter(|g| g.pages > 0)
            && p.clamp(1, g.pages) != self.page
        {
            self.show(g.clone(), p);
        }
    }
    /// Opens the screen that holds `p` as paging from the first page would pair it.
    fn jump_to(&mut self, p: usize) {
        if let Some(g) = self.active.clone() {
            let wide = |n| self.wide_page(&g, n);
            let first = self
                .mode()
                .align(p, g.pages, self.lib.reader.first_alone, wide);
            self.goto_page(first);
        }
    }
    /// Whether a page is already two pages wide, so it stands alone across a spread.
    fn wide_page(&self, g: &Gallery, p: usize) -> bool {
        self.image_size(g, p).is_some_and(|(w, h)| w > h)
    }
    /// The pages on the screen that starts at `p`, left to right.
    fn screen(&self, g: &Gallery, p: usize) -> Vec<usize> {
        let wide = |n| self.wide_page(g, n);
        self.mode()
            .pages(p, g.pages, self.lib.reader.first_alone, wide)
    }
    /// The first page after turning `d` screens to the right, or left when negative.
    fn screen_toward(&self, g: &Gallery, p: usize, d: isize) -> usize {
        if let Some((from, to, mode)) = self.reader.previous_turn
            && mode == self.mode()
            && p == to
            && from <= g.pages
            && (if mode.rtl() { -d } else { d }) == if from < to { -1 } else { 1 }
        {
            return from;
        }
        let wide = |n| self.wide_page(g, n);
        self.mode()
            .turn(p, g.pages, d, self.lib.reader.first_alone, wide)
    }
    /// The first page after turning `d` screens on in reading order, or back when negative.
    fn screen_after(&self, g: &Gallery, p: usize, d: isize) -> usize {
        self.screen_toward(g, p, if self.mode().rtl() { -d } else { d })
    }
    fn turn_animation(&self) -> PageAnimation {
        if self.mode().continuous() {
            PageAnimation::Off
        } else {
            self.lib.reader.turn_animation(self.motion)
        }
    }
    /// Starts the movement from the current screen to the one at `p`. A neighbouring screen
    /// flips; a jump appears at once. A turn already under way never piles up: turning back
    /// reverses the same sheet, and turning on lets it land first.
    fn begin_turn(&mut self, g: &Gallery, p: usize) {
        let old = self.page;
        if p == old {
            return;
        }
        match self.turn_animation() {
            PageAnimation::Off => self.reader.flip = None,
            PageAnimation::Fade => {
                self.reader.flip = None;
                self.reader.turned = Some(Instant::now());
            }
            PageAnimation::Flip => {
                if let Some(flip) = self.reader.flip.as_mut()
                    && !flip.held
                    && (flip.earlier == p || flip.later == p)
                {
                    if flip.page() != p {
                        flip.reverse();
                    }
                    return;
                }
                self.reader.flip = if p == self.screen_after(g, old, 1) {
                    Some(Turn::forward(old, p))
                } else if p == self.screen_after(g, old, -1) {
                    Some(Turn::backward(p, old))
                } else {
                    None
                };
                self.reader.clock = None;
            }
        }
    }
    /// Moves a flip and a bounce on by the time since the last frame. Returns whether either
    /// still moves.
    fn advance_turn(&mut self) -> bool {
        let now = Instant::now();
        let seconds = self
            .reader
            .clock
            .map_or(0., |at| now.duration_since(at).as_secs_f32().min(0.05));
        let mut moving = self.reader.bounce.step(seconds);
        if let Some(flip) = self.reader.flip.as_mut() {
            if flip.held {
                self.reader.clock = None;
                return moving;
            }
            if flip.step(seconds) {
                moving = true;
            } else {
                self.reader.flip = None;
            }
        }
        self.reader.clock = moving.then_some(now);
        moving
    }
    /// Lets go of a page pulled by a drag. Past half it turns; otherwise it springs back.
    fn finish_drag_turn(&mut self, drag: Drag) {
        let Some(mut flip) = self.reader.flip.filter(|f| f.held) else {
            return;
        };
        if drag.cancelled {
            flip.cancel();
        } else {
            flip.release();
        }
        let page = flip.page();
        self.reader.flip = (self.turn_animation() == PageAnimation::Flip).then_some(flip);
        self.reader.clock = None;
        if page != self.page
            && let Some(g) = self.active.clone()
        {
            self.show(g, page);
        }
    }
    /// Esc during a drag puts the page back. Returns whether a drag was turning a page.
    pub(super) fn cancel_drag_turn(&mut self) -> bool {
        let Some(drag) = self.reader.drag.as_mut().filter(|d| d.turning.is_some()) else {
            return false;
        };
        if !drag.cancelled {
            drag.cancelled = true;
            if let Some(flip) = self.reader.flip.as_mut().filter(|f| f.held) {
                flip.cancel();
            }
            self.reader.clock = None;
        }
        true
    }

    fn portrait(&self) -> bool {
        self.lib.reader.shape.portrait(self.viewport)
    }
    fn mode(&self) -> ReadingMode {
        if self.page > 0 && self.reader.webtoon {
            ReadingMode::Vertical
        } else {
            self.lib.reading_mode(self.portrait())
        }
    }
    fn set_mode(&mut self, m: ReadingMode) {
        self.reader.previous_turn = None;
        self.reader.webtoon = false;
        self.reader.flip = None;
        self.lib.select_mode(m, self.portrait());
        self.reader.zoom = 1.;
        self.reader.reset_position();
        self.save();
    }
    fn toggle_spread(&mut self) {
        let m = self.mode();
        self.set_mode(ReadingMode::paged(!m.spread(), m.rtl(), self.lib.fit));
    }
    fn toggle_fit(&mut self) {
        let m = self.mode();
        self.lib.fit = m.fit(self.lib.fit).toggle();
        self.set_mode(ReadingMode::paged(m.spread(), m.rtl(), self.lib.fit));
    }
    pub(super) fn turn(&mut self, d: isize) {
        self.reader.hide = None;
        self.reader.moved = Some(Instant::now());
        let Some(g) = self.active.clone() else {
            return;
        };
        let m = self.mode();
        let forward = if m.rtl() { -d } else { d };
        if self.lib.reader.turn_by != TurnBy::Image && self.screen_turn(forward) {
            return;
        }
        let page = self.screen_toward(&g, self.page, d);
        if page != self.page {
            self.goto_page(page);
            if forward < 0 && self.lib.reader.turn_by != TurnBy::Image {
                self.previous_screen_end();
            }
        } else if self.turn_animation() != PageAnimation::Off {
            self.reader.bounce.kick(forward > 0);
        }
    }
    fn logical_turn(&mut self, d: isize) {
        self.turn(if self.mode().rtl() { -d } else { d })
    }
    fn change_book(&mut self, delta: isize, w: &mut Window, cx: &mut Context<Self>) {
        let Some(next) = self
            .active
            .as_ref()
            .and_then(|g| self.lib.adjacent_book(g, delta))
            .cloned()
        else {
            return;
        };
        let p = self.lib.progress.get(&next.url).copied().unwrap_or(1);
        self.leave_reader(cx);
        self.open_reader(next, p, w, cx);
    }
    /// Opens the enhance sheet beside the page.
    pub(in crate::ui) fn open_enhance_panel(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.open_panel(Panel::Enhance, w, cx);
    }
    /// The pages on the screen that starts at `p`.
    pub(in crate::ui) fn screen_pages(&self, g: &Gallery, p: usize) -> Vec<usize> {
        self.screen(g, p)
    }
    pub(super) fn close_reader_panel(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.reader.capture.take().is_some() {
            self.reader.side_press = None;
            self.reader.notice.clear();
            cx.notify();
            return true;
        }
        if self.reader.panel == Panel::Closed {
            return false;
        }
        self.reader.side_press = None;
        #[cfg(windows)]
        {
            self.reader.share = None;
        }
        self.reader.panel = Panel::Closed;
        self.reader.hide = None;
        self.reader.notice.clear();
        w.focus(&self.focus, cx);
        cx.notify();
        true
    }
    fn open_panel(&mut self, panel: Panel, w: &mut Window, cx: &mut Context<Self>) {
        self.reader.tap = None;
        self.reader.drag = None;
        self.reader.side_press = None;
        #[cfg(windows)]
        if self.reader.panel == Panel::Tools {
            self.reader.share = None;
        }
        if panel == Panel::Tools {
            self.reader.tools_epoch = self.reader.tools_epoch.wrapping_add(1);
            self.reader.selected = self.page;
        }
        self.reader.hide = None;
        self.reader.hover = None;
        self.reader.panel = panel;
        if panel == Panel::Options {
            self.reader.tick = None;
        } else {
            self.reader.play(false);
        }
        self.reader.notice.clear();
        if panel == Panel::Pages {
            self.reveal_page();
        }
        w.focus(&self.focus, cx);
    }
    fn retry_visible(&mut self) {
        if let Some(g) = self.active.clone() {
            for p in self.visible_pages(&g) {
                if self.image_failed(&g, p) {
                    self.retry_image(&g, p);
                }
            }
        }
    }
    pub(super) fn reader_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.reader_visible() || self.layer.is_some() {
            return false;
        }
        let Some(total) = self
            .active
            .as_ref()
            .map(|g| g.pages)
            .filter(|_| self.page > 0)
        else {
            return false;
        };
        let key = e.keystroke.key.as_str();
        if e.keystroke.modifiers.alt || self.reader.panel != Panel::Closed {
            return false;
        }
        if e.keystroke.modifiers.control || e.keystroke.modifiers.platform {
            self.reader.selected = self.page;
            match key {
                "c" => self.copy_picture(cx),
                "s" => self.save_picture(cx),
                _ => return false,
            }
            cx.notify();
            return true;
        }
        if self.reader.seek_focus.is_focused(w) && matches!(key, "left" | "right" | "up" | "down") {
            return false;
        }
        self.reader.tap = None;
        match key {
            "left" => self.turn(-1),
            "right" => self.turn(1),
            "up" | "pageup" => self.logical_turn(-1),
            "down" | "pagedown" => self.logical_turn(1),
            "space" if self.focus.is_focused(w) => {
                self.logical_turn(if e.keystroke.modifiers.shift { -1 } else { 1 })
            }
            "home" => self.goto_page(1),
            "end" => self.jump_to(total),
            "f10" if e.keystroke.modifiers.shift => self.open_page_menu(None, w, cx),
            _ => {
                let Some(command) = self.lib.reader.command(key) else {
                    return false;
                };
                self.run_reader_command(command, w, cx);
            }
        }
        cx.notify();
        true
    }
    fn schedule_reader(&mut self, w: &Window, cx: &mut Context<Self>) {
        if !w.is_window_active() {
            self.suspend_reader();
            return;
        }
        self.reader.keep_awake(self.lib.reader.keep_awake);
        if self.reader.panel != Panel::Closed
            || self.layer.is_some()
            || self.palette
            || self.reader.seek.is_some()
        {
            return;
        }
        if (self.reader.controls || self.reader.footer)
            && self.lib.reader.immersive
            && self.reader.hide.is_none()
        {
            let timer = cx.background_executor().timer(Duration::from_secs(3));
            self.reader.hide = Some(cx.spawn_in(w, async move |view, cx| {
                timer.await;
                let _ = view.update_in(cx, |s, w, cx| {
                    s.reader.hide = None;
                    if s.reader
                        .moved
                        .is_some_and(|at| at.elapsed() < Duration::from_secs(3))
                    {
                        s.reader.moved = None;
                        cx.notify();
                        return;
                    }
                    if s.reader_visible()
                        && !s.palette
                        && s.reader.panel == Panel::Closed
                        && s.layer.is_none()
                        && s.reader.seek.is_none()
                        && s.focus.is_focused(w)
                        && s.lib.reader.immersive
                    {
                        s.reader.toggle_controls(false);
                        cx.notify();
                    }
                });
            }));
        }
        if self.reader.automatic && self.reader.tick.is_none() {
            let Some(g) = self.active.as_ref() else {
                return;
            };
            for p in self.screen(g, self.page) {
                if (!self.restored_pending(g, p) && self.image_failed(g, p))
                    || self.page_too_large(g, p)
                {
                    self.reader.play(false);
                    self.reader.toggle_controls(true);
                    return;
                }
                if self.displayed_image(g, p).is_none() {
                    return;
                }
            }
            let scroll = self.lib.reader.auto_scroll;
            let seconds = self.lib.reader.seconds.clamp(1, 60) as f32;
            let interval = if scroll { 1. / 30. } else { seconds };
            let timer = cx
                .background_executor()
                .timer(Duration::from_secs_f32(interval));
            self.reader.tick = Some(cx.spawn_in(w, async move |view, cx| {
                timer.await;
                let _ = view.update_in(cx, |s, w, cx| {
                    s.reader.tick = None;
                    if !w.is_window_active()
                        || s.palette
                        || !s.reader_visible()
                        || s.reader.panel != Panel::Closed
                        || !s.reader.automatic
                    {
                        s.reader.play(false);
                        cx.notify();
                        return;
                    }
                    let before = (s.page, s.reader.pan, s.reader.offset, s.reader.wheel);
                    if scroll {
                        s.scroll_pages(s.scroll_extent() * interval / seconds);
                    } else if let Some(g) = s.active.clone() {
                        let p = s.screen_after(&g, s.page, 1);
                        s.goto_page(p);
                    }
                    if before == (s.page, s.reader.pan, s.reader.offset, s.reader.wheel)
                        || (s.page == before.0
                            && s.active.as_ref().is_some_and(|g| s.page == g.pages)
                            && before.1 == s.reader.pan
                            && before.2 == s.reader.offset)
                    {
                        let advance = s.lib.reader.auto_next
                            && s.active.as_ref().is_some_and(|g| {
                                s.page == g.pages && s.lib.adjacent_book(g, 1).is_some()
                            });
                        if advance {
                            s.change_book(1, w, cx);
                            s.reader.play(true);
                        } else {
                            s.reader.play(false);
                            s.reader.toggle_controls(true);
                        }
                    }
                    cx.notify();
                });
            }));
        }
    }
}
