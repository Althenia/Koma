use super::*;
use koma_desktop::theme::BODY;
use std::sync::OnceLock;

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum ButtonKind {
    Primary,
    Secondary,
    Quiet,
    Selected,
    Danger,
}

macro_rules! icons {
    ($($variant:ident => $path:literal),+ $(,)?)=>{
        #[derive(Clone,Copy,Debug)]
        pub(super) enum Icon { $($variant),+ }
        impl Icon {
            pub(super) fn draw(self, size:f32, ink:u32)->Svg {
                let bytes: &[u8]=match self { $(Self::$variant => concat!("<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 24 24'><path stroke='currentColor' stroke-width='2' stroke-linecap='round' stroke-linejoin='round' fill='none' d='",$path,"'/></svg>").as_bytes()),+ };
                svg().data(bytes).size(px(size)).flex_shrink_0().text_color(rgb(ink))
            }
        }
    }
}
icons! {
    Home=>"M3 10 12 3 21 10V21H15V14H9V21H3Z",
    Discover=>"M21 12A9 9 0 1 1 3 12 9 9 0 1 1 21 12ZM16 8 13 13 8 16 11 11Z",
    Library=>"M3 4V20M7 4V20M11 6V20M15 4 21 19M3 8H7M3 17H7",
    Download=>"M12 3V15M7 10 12 15 17 10M3 15V20H21V15",
    Clock=>"M3 11A9 9 0 1 1 5 18M3 5V11H9M12 7V12L15 14",
    Heart=>"M12 21 4 13C-2 6 7 0 12 7 17 0 26 6 20 13Z",
    Bookmark=>"M5 3H19V21L12 16 5 21Z",
    Settings=>"M9 3H15L16 6 19 7 21 10 19 12 21 15 19 18 16 18 15 21H9L8 18 5 18 3 15 5 12 3 10 5 7 8 6ZM15 12A3 3 0 1 1 9 12 3 3 0 1 1 15 12Z",
    Commands=>"M3 5H21V19H3ZM6 9H7M11 9H12M16 9H17M7 15H17",
    Back=>"M20 12H4M11 5 4 12 11 19",
    Left=>"M15 5 8 12 15 19",Right=>"M9 5 16 12 9 19",
    Up=>"M5 15 12 8 19 15",Down=>"M5 9 12 16 19 9",
    Read=>"M12 6Q7 3 2 5V19Q7 17 12 20 17 17 22 19V5Q17 3 12 6V20",
    Pause=>"M8 4V20M16 4V20",Play=>"M6 4 20 12 6 20Z",
    Close=>"M5 5 19 19M19 5 5 19",Plus=>"M4 12H20M12 4V20",Minus=>"M4 12H20",
    Refresh=>"M20 10A8 8 0 1 0 19 16M20 4V10H14",
    Trash=>"M3 6H21M9 6V3H15V6M6 6 7 21H17L18 6M10 10V17M14 10V17",
    More=>"M4 12H5M11 12H12M18 12H19",Check=>"M4 12 9 17 20 6",
    Search=>"M17 10A7 7 0 1 1 3 10 7 7 0 1 1 17 10ZM15 15 21 21",
    Grid=>"M3 3H10V10H3ZM14 3H21V10H14ZM3 14H10V21H3ZM14 14H21V21H14Z",
    List=>"M3 5H4M8 5H21M3 12H4M8 12H21M3 19H4M8 19H21",
    Gallery=>"M6 3H18V21H6ZM2 7V17M22 7V17M6 17 10 12 13 15 15 13 18 16",
    Waterfall=>"M3 3H10V15H3ZM3 19H10M14 3H21V8H14ZM14 12H21V21H14Z",
    Expand=>"M3 9V3H9M15 3H21V9M21 15V21H15M9 21H3V15",
    Eye=>"M2 12Q12 -2 22 12 12 26 2 12ZM15 12A3 3 0 1 1 9 12 3 3 0 1 1 15 12Z",
    Menu=>"M3 4H21V20H3ZM9 4V20M5 8H6M5 12H6",
    Sun=>"M17 12A5 5 0 1 1 7 12 5 5 0 1 1 17 12ZM12 2V4M12 20V22M2 12H4M20 12H22M5 5 6 6M18 18 19 19M5 19 6 18M18 6 19 5",
    Moon=>"M20 15A9 9 0 0 1 9 4 9 9 0 1 0 20 15Z",
    Link=>"M9 14 15 8M14 14 18 10A4 4 0 1 0 12 4L9 7M10 10 6 14A4 4 0 1 0 12 20L15 17",
    Info=>"M21 12A9 9 0 1 1 3 12 9 9 0 1 1 21 12ZM12 11V17M12 7V8",
    User=>"M16 7A4 4 0 1 1 8 7 4 4 0 1 1 16 7ZM4 21V19Q4 14 12 14T20 19V21",
    Globe=>"M12 2A10 10 0 1 0 12 22A10 10 0 1 0 12 2ZM2 12H22M12 2C14.5 5 16 8.3 16 12C16 15.7 14.5 19 12 22C9.5 19 8 15.7 8 12C8 8.3 9.5 5 12 2Z",
    Tag=>"M12 2H2V12L11.3 21.3A2 2 0 0 0 14.1 21.3L21.3 14.1A2 2 0 0 0 21.3 11.3ZM7 7H7.01",
    Sliders=>"M4 21V14M4 10V3M12 21V12M12 8V3M20 21V16M20 12V3M1 14H7M9 8H15M17 16H23",
    Star=>"M12 2L15.09 8.26L22 9.27L17 14.14L18.18 21.02L12 17.77L5.82 21.02L7 14.14L2 9.27L8.91 8.26Z",
}

pub(super) fn row() -> Div {
    div().flex().items_center().gap(px(8.))
}
pub(super) fn column() -> Div {
    div().flex().flex_col().min_w_0()
}
#[derive(IntoElement)]
struct Phrase(&'static str);
impl RenderOnce for Phrase {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        SharedString::from(cx.global::<AppTheme>().1.text(self.0).unwrap_or(self.0))
    }
}
fn caption(text: impl Caption) -> AnyElement {
    match text.caption() {
        Cow::Borrowed(label) => Phrase(label).into_any_element(),
        Cow::Owned(value) => SharedString::from(value).into_any_element(),
    }
}
fn local_label(label: impl Caption, cx: &App) -> SharedString {
    match label.in_language(cx.global::<AppTheme>().1) {
        Cow::Borrowed(text) => text.into(),
        Cow::Owned(text) => text.into(),
    }
}
pub(super) fn heading(text: impl Caption, size: f32) -> Div {
    div()
        .font_family(BODY)
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(px(size))
        .line_height(px(size + 8.))
        .child(caption(text))
}
pub(super) fn folio_num(text: impl Caption, size: f32) -> Div {
    div()
        .font_family(BODY)
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(px(size))
        .line_height(px(size + 4.))
        .child(caption(text))
}
pub(super) fn section_kicker(text: impl Caption, theme: Theme) -> Div {
    div()
        .font_family(BODY)
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(px(11.))
        .line_height(px(16.))
        .text_color(rgb(theme.muted))
        .child(caption(text))
}
pub(super) fn meta(text: impl Caption, theme: Theme) -> Div {
    div()
        .text_size(px(12.))
        .line_height(px(18.))
        .text_color(rgb(theme.muted))
        .child(caption(text))
}
pub(super) fn title(text: impl Caption) -> Div {
    div()
        .text_size(px(15.))
        .line_height(px(20.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(caption(text))
}
pub(super) fn cover_badge(text: impl Into<SharedString>, bg: u32, fg: u32) -> Div {
    div()
        .px(px(5.))
        .py(px(1.))
        .rounded(px(4.))
        .bg(rgb(bg))
        .text_color(rgb(fg))
        .text_size(px(10.))
        .line_height(px(14.))
        .font_weight(FontWeight::SEMIBOLD)
        .flex_shrink_0()
        .child(text.into())
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum TagTone {
    Normal,
    Active,
    Excluded,
}
pub(super) fn art(bytes: &'static [u8], cache: &'static OnceLock<Arc<Image>>) -> Arc<Image> {
    cache
        .get_or_init(|| Arc::new(Image::from_bytes(ImageFormat::Png, bytes.to_vec())))
        .clone()
}
pub(super) fn mark(dark: bool, width: f32, compact: bool) -> impl IntoElement {
    static LIGHT: OnceLock<Arc<Image>> = OnceLock::new();
    static DARK: OnceLock<Arc<Image>> = OnceLock::new();
    static SMALL: OnceLock<Arc<Image>> = OnceLock::new();
    static NIGHT: OnceLock<Arc<Image>> = OnceLock::new();
    let image = match (compact, dark) {
        (true, true) => art(include_bytes!("../../assets/brand/symbol-dark.png"), &NIGHT),
        (true, false) => art(
            include_bytes!("../../assets/brand/symbol-light.png"),
            &SMALL,
        ),
        (false, true) => art(include_bytes!("../../assets/brand/lockup-dark.png"), &DARK),
        (false, false) => art(
            include_bytes!("../../assets/brand/lockup-light.png"),
            &LIGHT,
        ),
    };
    img(image)
        .object_fit(ObjectFit::Contain)
        .w(px(width))
        .h(px(if compact { width } else { width / 4. }))
        .flex_shrink_0()
}

pub(super) fn meter(value: usize, total: usize, t: Theme) -> Div {
    let fraction = value.min(total) as f32 / total.max(1) as f32;
    div()
        .h(px(3.))
        .w_full()
        .rounded_full()
        .overflow_hidden()
        .bg(rgb(t.surface_2))
        .child(
            div()
                .h_full()
                .w(relative(fraction))
                .rounded_full()
                .bg(rgb(t.primary)),
        )
}
struct Tip(SharedString, Theme);
impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let t = self.1;
        div()
            .bg(rgb(t.surface_2))
            .text_color(rgb(t.ink))
            .border_1()
            .border_color(rgb(t.rule))
            .font(theme::reading_font(BODY))
            .text_size(px(13.))
            .px(px(10.))
            .py(px(6.))
            .rounded(px(6.))
            .max_w(px(410.))
            .child(self.0.clone())
    }
}

impl Desk {
    pub(super) fn trigger(
        &self,
        id: impl Into<SharedString>,
        label: impl Caption,
        cx: &Context<Self>,
        f: impl Fn(&mut Desk, &mut Window, &mut Context<Desk>) + 'static,
    ) -> Stateful<Div> {
        self.labeled_trigger(id, label, true, cx, f)
    }
    pub(super) fn labeled_trigger(
        &self,
        id: impl Into<SharedString>,
        label: impl Caption,
        show_tooltip: bool,
        cx: &Context<Self>,
        f: impl Fn(&mut Desk, &mut Window, &mut Context<Desk>) + 'static,
    ) -> Stateful<Div> {
        let t = self.theme();
        let id = id.into();
        let label = local_label(label, cx);
        div()
            .id(id.clone())
            .accessibility_id(id)
            .role(Role::Button)
            .aria_label(label.clone())
            .focusable()
            .tab_stop(true)
            .cursor_pointer()
            .border_2()
            .border_color(transparent_black())
            .focus_visible(move |s| s.border_color(rgb(t.focus)))
            .when(show_tooltip, |button| {
                button.tooltip(move |_, cx| cx.new(|_| Tip(label.clone(), t)).into())
            })
            .on_click(cx.listener(move |desk, _, w, c| {
                c.stop_propagation();
                f(desk, w, c);
                c.notify();
            }))
    }
    pub(super) fn button(
        &self,
        cx: &Context<Self>,
        id: impl Into<SharedString>,
        kind: ButtonKind,
        label: impl Caption,
        f: impl Fn(&mut Desk, &mut Window, &mut Context<Desk>) + 'static,
    ) -> AnyElement {
        let t = self.theme();
        let label = local_label(label, cx);
        let (text, bg, hover, border) = match kind {
            ButtonKind::Primary => (t.on_primary, Some(t.primary), t.primary_hover, None),
            ButtonKind::Secondary => (t.ink, Some(t.surface_1), t.surface_2, Some(t.rule)),
            ButtonKind::Selected => (t.ink, Some(t.selection), t.surface_2, Some(t.focus)),
            ButtonKind::Danger => (
                t.danger,
                Some(t.danger_subtle),
                t.danger_subtle,
                Some(t.danger),
            ),
            ButtonKind::Quiet => (t.ink, None, t.surface_2, None),
        };
        self.trigger(id, label.clone(), cx, f)
            .flex()
            .justify_center()
            .items_center()
            .h(px(32.))
            .min_w(px(32.))
            .px(px(12.))
            .rounded(px(6.))
            .when_some(bg, |d, b| d.bg(rgb(b)))
            .when_some(border, |d, b| {
                d.border_1()
                    .border_color(rgb(b))
                    .focus_visible(move |s| s.border_2().border_color(rgb(t.focus)))
            })
            .when(kind == ButtonKind::Primary, |d| {
                d.font_weight(FontWeight::SEMIBOLD)
            })
            .when(kind == ButtonKind::Selected, |d| {
                d.aria_selected(true).font_weight(FontWeight::SEMIBOLD)
            })
            .hover(move |h| h.bg(rgb(hover)).text_color(rgb(text)))
            .active(move |h| h.bg(rgb(hover)).border_color(rgb(t.focus)))
            .min_w_0()
            .text_color(rgb(text))
            .child(div().truncate().child(label))
            .into_any_element()
    }
    pub(super) fn icon_button(
        &self,
        cx: &Context<Self>,
        id: impl Into<SharedString>,
        icon: Icon,
        label: impl Caption,
        f: impl Fn(&mut Desk, &mut Window, &mut Context<Desk>) + 'static,
    ) -> AnyElement {
        let t = self.theme();
        self.trigger(id, label, cx, f)
            .flex()
            .size(px(32.))
            .flex_shrink_0()
            .justify_center()
            .items_center()
            .rounded(px(6.))
            .hover(move |h| h.bg(rgb(t.surface_2)).text_color(rgb(t.ink)))
            .active(move |h| h.bg(rgb(t.selection)).text_color(rgb(t.primary)))
            .child(icon.draw(16., t.ink))
            .into_any_element()
    }
    pub(super) fn capsule_trigger(
        &self,
        cx: &Context<Self>,
        id: impl Into<SharedString>,
        label: impl Caption,
        active: bool,
        open: bool,
        f: impl Fn(&mut Desk, &mut Window, &mut Context<Desk>) + 'static,
    ) -> AnyElement {
        let t = self.theme();
        let label = local_label(label, cx);
        let highlighted = active || open;
        let bg = if highlighted {
            t.selection
        } else {
            t.surface_1
        };
        let border = if highlighted { t.focus } else { t.rule };
        let chevron = if open { Icon::Up } else { Icon::Down };
        let icon_color = if highlighted { t.primary } else { t.muted };
        self.trigger(id, label.clone(), cx, f)
            .flex()
            .items_center()
            .gap(px(6.))
            .h(px(32.))
            .px(px(10.))
            .rounded(px(6.))
            .bg(rgb(bg))
            .border_1()
            .border_color(rgb(border))
            .focus_visible(move |s| s.border_2().border_color(rgb(t.focus)))
            .text_size(px(13.))
            .text_color(rgb(t.ink))
            .when(highlighted, |d| {
                d.aria_selected(true).font_weight(FontWeight::SEMIBOLD)
            })
            .hover(move |h| h.bg(rgb(t.surface_2)))
            .active(move |h| h.bg(rgb(t.selection)).border_color(rgb(t.focus)))
            .child(div().min_w_0().truncate().child(label))
            .child(chevron.draw(13., icon_color))
            .into_any_element()
    }
    pub(super) fn tag_chip(
        &self,
        cx: &Context<Self>,
        id: impl Into<SharedString>,
        tag: &Tag,
        label: impl Into<SharedString>,
        tone: TagTone,
        f: impl Fn(&mut Desk, &mut Window, &mut Context<Desk>) + 'static,
    ) -> AnyElement {
        let t = self.theme();
        let label: SharedString = label.into();
        let tip = tag
            .hint_text()
            .map(|hint| format!("{label} · {hint}"))
            .unwrap_or_else(|| label.to_string());
        let active = tone != TagTone::Normal;
        let (fg, bg, border) = if tone == TagTone::Excluded {
            (t.danger, t.danger_subtle, t.danger)
        } else {
            t.tag_colors(&tag.kind)
        };
        let border = if active { t.focus } else { border };
        self.trigger(id, tip, cx, f)
            .flex()
            .items_center()
            .gap(px(5.))
            .px(px(7.))
            .py(px(2.))
            .rounded(px(5.))
            .bg(rgb(bg))
            .border_1()
            .border_color(rgb(border))
            .focus_visible(move |s| s.border_2().border_color(rgb(t.focus)))
            .text_color(rgb(fg))
            .text_size(px(11.))
            .line_height(px(15.))
            .font_weight(if active {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::MEDIUM
            })
            .max_w(px(168.))
            .when(active, |d| d.aria_selected(true))
            .hover(move |h| h.bg(rgb(t.surface_2)).border_color(rgb(fg)))
            .active(move |h| h.bg(rgb(t.selection)).border_color(rgb(t.focus)))
            .child(
                div()
                    .size(px(6.))
                    .rounded_full()
                    .flex_shrink_0()
                    .bg(rgb(fg)),
            )
            .child(div().min_w_0().truncate().child(label))
            .into_any_element()
    }
}
