use super::*;
use koma_desktop::{
    frame::{self, cells, choose, grouped, page_numbers, range_end},
    theme::{BODY, PIXEL, mix, screentone},
};
use std::rc::Rc;

pub(super) use koma_desktop::theme::tag_color;

const APPLE: bool = cfg!(target_os = "macos");

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum ButtonKind {
    Primary,
    Secondary,
    Quiet,
    Selected,
    /// The accent colour alone, for an action that is not a choice.
    Accent,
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
    Home => r"M3 10 12 3l9 7v10h-6v-7H9v7H3z",
    Globe => r"M22 12a10 10 0 1 1-20 0 10 10 0 0 1 20 0M2 12h20M12 2q-8 10 0 20 8-10 0-20",
    Compass => r"M22 12a10 10 0 1 1-20 0 10 10 0 0 1 20 0M16 8l-2.4 5.6L8 16l2.4-5.6z",
    Library => r"M3 4h4v16H3zM10 4h3v16h-3zM16 5l4-1 2 15-4 1z",
    Spark => r"M10 3q1 9 9 10-8 1-9 9-1-8-9-9 8-1 9-10ZM19 2v6m-3-3h6",
    Settings => r"M9 4l1-2h4l1 2 3 1 2 1 2 4-2 2 2 2-2 4-2 1-3 1-1 2h-4l-1-2-3-1-2-1-2-4 2-2-2-2 2-4 2-1zM16 12a4 4 0 1 1-8 0 4 4 0 0 1 8 0",
    Sun => r"M12 2v2m0 16v2M2 12h2m16 0h2M5 5l1 1m12 12 1 1M5 19l1-1M18 6l1-1M17 12a5 5 0 1 1-10 0 5 5 0 0 1 10 0",
    Moon => r"M20 15A9 9 0 0 1 9 4a9 9 0 1 0 11 11Z",
    Update => r"M12 16V3m-5 5 5-5 5 5M4 14v6h16v-6",
    Bookmark => r"M6 3h12v18l-6-4-6 4Z",
    Grid => r"M3 3h7v7H3zM14 3h7v7h-7zM3 14h7v7H3zM14 14h7v7h-7z",
    Filter => r"M3 4h18l-7 8v6l-4 2v-8z",
    Folder => r"M3 5h7l2 2h9v13H3z",
    Lock => r"M6 10h12v11H6zM8 10V7a4 4 0 0 1 8 0v3M12 14v3",
    Download => r"M12 3v12m-5-5 5 5 5-5M3 15v5h18v-5",
    Clock => r"M20 12A8 8 0 1 1 4 12 8 8 0 1 1 20 12ZM12 7.5V12L15 14",
    Heart => r"M12 20S4 15 4 9.3A4.3 4.3 0 0 1 12 7 4.3 4.3 0 0 1 20 9.3C20 15 12 20 12 20Z",
    Back => r"M20 12H4M11 5 4 12 11 19",
    Left => r"M14.5 6 8.5 12 14.5 18",
    Right => r"M9.5 6 15.5 12 9.5 18",
    Up => r"M6 15.5 12 9.5 18 15.5",
    Down => r"M6 9.5 12 15.5 18 9.5",
    Read => r"M12 6Q7 3 2 5V19Q7 17 12 20 17 17 22 19V5Q17 3 12 6V20",
    Pause => r"M9 6V18M15 6V18",
    Play => r"M8 5.5 18 12 8 18.5Z",
    Close => r"M6 6 18 18M18 6 6 18",
    Plus => r"M12 5V19M5 12H19",
    Minus => r"M5 12H19",
    Refresh => r"M19 12A7 7 0 1 1 16.8 6.9M19 4V8H15",
    Trash => r"M3 6H21M9 6V3H15V6M6 6 7 21H17L18 6M10 10V17M14 10V17",
    More => r"M4.5 12A0.5 0.5 0 1 0 5.5 12 0.5 0.5 0 1 0 4.5 12M11.5 12A0.5 0.5 0 1 0 12.5 12 0.5 0.5 0 1 0 11.5 12M18.5 12A0.5 0.5 0 1 0 19.5 12 0.5 0.5 0 1 0 18.5 12",
    Check => r"M5 12.5 9.5 17 19 7.5",
    Search => r"M16.5 10.5A6 6 0 1 1 4.5 10.5 6 6 0 1 1 16.5 10.5ZM15 15 20.5 20.5",
    Eye => r"M2 12Q12 -2 22 12 12 26 2 12ZM15 12A3 3 0 1 1 9 12 3 3 0 1 1 15 12Z",
    Info => r"M21 12A9 9 0 1 1 3 12 9 9 0 1 1 21 12ZM12 11V17M12 7V8",
    Star => r"M12 3.5L14.6 9.1L20.6 9.8L16.1 13.9L17.3 19.9L12 16.9L6.7 19.9L7.9 13.9L3.4 9.8L9.4 9.1Z",
    Edit => r"M4 20H8L19 9 15 5 4 16ZM13.5 6.5 17.5 10.5",
    ArrowUp => r"M12 19V5M6 11 12 5 18 11",
    ArrowDown => r"M12 5V19M6 13 12 19 18 13",
    Move => r"M12 3V21M3 12H21M9 6 12 3 15 6M9 18 12 21 15 18M6 9 3 12 6 15M18 9 21 12 18 15",
    Expand => r"M4 9V4H9M20 9V4H15M4 15V20H9M20 15V20H15",
    Undo => r"M9 14 4 9 9 4M4 9H15A5 5 0 0 1 15 19H12",
    Exclude => r"M21 12A9 9 0 1 1 3 12 9 9 0 1 1 21 12ZM5.6 5.6 18.4 18.4",
}

#[derive(IntoElement)]
struct Inherited(Icon, f32);
impl RenderOnce for Inherited {
    fn render(self, w: &mut Window, _: &mut App) -> impl IntoElement {
        self.0.draw(self.1, 0).text_color(w.text_style().color)
    }
}

pub(super) fn row() -> Div {
    div().flex().items_center().gap(px(8.))
}
pub(super) fn column() -> Div {
    div().flex().flex_col().min_w_0()
}
pub(super) fn chord(keys: &str) -> SharedString {
    frame::shortcuts(keys, APPLE).into_owned().into()
}
pub(super) fn aria_chord(key: &str) -> String {
    format!("{}+{key}", if APPLE { "Meta" } else { "Control" })
}
fn phrase(key: &'static str, cx: &App) -> SharedString {
    let text = cx.global::<AppTheme>().1.text(key).unwrap_or(key);
    match frame::shortcuts(text, APPLE) {
        Cow::Borrowed(text) => text.into(),
        Cow::Owned(text) => text.into(),
    }
}
#[derive(IntoElement)]
struct Phrase(&'static str);
impl RenderOnce for Phrase {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        phrase(self.0, cx)
    }
}
#[derive(IntoElement)]
struct Said(Message);
impl RenderOnce for Said {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        SharedString::from(self.0.in_language(cx.global::<AppTheme>().1).into_owned())
    }
}
fn spoken(text: Cow<'static, str>) -> AnyElement {
    match text {
        Cow::Borrowed(label) => Phrase(label).into_any_element(),
        Cow::Owned(value) => SharedString::from(value).into_any_element(),
    }
}
fn caption(text: impl Caption) -> AnyElement {
    spoken(text.caption())
}
pub(super) fn local_label(label: impl Caption, cx: &App) -> SharedString {
    match label.caption() {
        Cow::Borrowed(key) => phrase(key, cx),
        Cow::Owned(text) => text.into(),
    }
}
#[derive(IntoElement)]
struct Heading(Cow<'static, str>);
impl RenderOnce for Heading {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let text = local_label_of(self.0, cx);
        let font = theme::heading_font(&text);
        if font.family == PIXEL {
            text.into_any_element()
        } else {
            div().font(font).child(text).into_any_element()
        }
    }
}
pub(super) fn pixel(text: impl Caption, size: f32, line: f32) -> Div {
    div()
        .font(theme::reading_font(PIXEL))
        .text_size(px(size))
        .line_height(px(line))
        .child(Heading(text.caption()))
}
pub(super) fn heading(text: impl Caption, size: f32) -> Div {
    let space = if (24. ..=30.).contains(&size) { 8. } else { 6. };
    div()
        .font(theme::reading_font(theme::DISPLAY))
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(px(size))
        .line_height(px(size + space))
        .child(caption(text))
}
pub(super) fn folio_num(text: impl Caption, size: f32) -> Div {
    pixel(text, size.max(12.), size.max(12.) + 6.)
}
fn small(theme: Theme) -> Div {
    div()
        .text_size(px(13.))
        .line_height(px(19.))
        .text_color(rgb(theme.second))
}
pub(super) fn meta(text: impl Caption, theme: Theme) -> Div {
    small(theme).child(caption(text))
}
pub(super) fn told(message: impl Into<String>, theme: Theme) -> Div {
    small(theme).child(Said(Message(message.into())))
}
pub(super) fn title(text: impl Caption) -> Div {
    div()
        .text_size(px(15.))
        .line_height(px(20.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(caption(text))
}
pub(super) fn key_hint(keys: &str, t: Theme) -> Div {
    div()
        .flex_shrink_0()
        .whitespace_nowrap()
        .text_size(px(12.))
        .line_height(px(18.))
        .text_color(rgb(t.third))
        .child(chord(keys))
}
pub(super) fn mark(dark: bool, size: f32) -> Svg {
    svg()
        .data(b"<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 26 26'><path d='M2 2h9v22H2zM13 2h11v9H13zM13 13h5v11h-5zM20 13h4v11h-4z'/></svg>")
        .size(px(size))
        .flex_shrink_0()
        .text_color(rgb(if dark { 0x67d7a4 } else { 0x077c60 }))
}
pub(super) fn meter(value: usize, total: usize, t: Theme) -> Div {
    let fraction = value.min(total) as f32 / total.max(1) as f32;
    div()
        .h(px(3.))
        .flex_none()
        .w_full()
        .overflow_hidden()
        .bg(rgb(t.selected))
        .child(div().h_full().w(relative(fraction)).bg(rgb(t.accent)))
}
pub(super) fn progress_cells(done: usize, total: usize, color: u32, t: Theme) -> Div {
    cell_strip(done, total, color, Some(px(12.)), t)
}
pub(super) fn page_strip(done: usize, total: usize, color: u32, t: Theme) -> Div {
    cell_strip(done, total, color, None, t)
}
fn strip_cells(width: f32, done: usize, total: usize) -> (usize, usize) {
    let (_, shown) = cells(0, total);
    let count = shown.min(((width + 2.) / 4.).floor() as usize);
    if count == 0 || done == 0 {
        return (0, count);
    }
    let filled = (done.min(total) as u128 * count as u128 / total as u128) as usize;
    (filled.max(1), count)
}
fn cell_strip(done: usize, total: usize, color: u32, widest: Option<Pixels>, t: Theme) -> Div {
    // The gaps alone can be wider than a narrow queue column. Bucket the
    // cells using the measured width, not the window or the size of the job.
    div().w_full().min_w_0().flex_none().h(px(14.)).child(
        canvas(
            |_, _, _| (),
            move |area, _, window, _| {
                let (filled, count) = strip_cells(f32::from(area.size.width), done, total);
                let width = f32::from(area.size.width);
                if count == 0 {
                    return;
                }
                let pitch = ((width + 2.) / count as f32)
                    .min(widest.map_or(f32::INFINITY, |w| f32::from(w) + 2.));
                for i in 0..count {
                    let x = area.origin.x + px(i as f32 * pitch);
                    let bounds = Bounds::new(
                        point(x, area.origin.y),
                        size(px(pitch - 2.), area.size.height),
                    );
                    let ink = if i < filled { color } else { t.selected };
                    window.paint_quad(fill(bounds, rgb(ink)));
                }
            },
        )
        .size_full(),
    )
}
pub(super) fn stars(filled: usize, size: f32, t: Theme) -> Div {
    const FULL: &[u8] = b"<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 24 24'><path stroke='currentColor' stroke-width='2' stroke-linejoin='round' d='M12 3.5l2.6 5.6 6 .7-4.5 4.1 1.2 6L12 16.9l-5.3 3 1.2-6L3.4 9.8l6-.7z'/></svg>";
    div()
        .flex()
        .flex_shrink_0()
        .gap(px(3.))
        .children((0..5).map(|index| {
            let star = Icon::Star.draw(size, t.amber);
            if index < filled {
                star.data(FULL)
            } else {
                star
            }
        }))
}
pub(super) fn tone(t: Theme, fade: (f32, f32)) -> Div {
    div().relative().overflow_hidden().bg(rgb(t.raised)).child(
        canvas(
            |_, _, _| (),
            move |area, _, w, _| {
                let (width, height) = (f32::from(area.size.width), f32::from(area.size.height));
                for (x, y, faded) in screentone(width, height, fade) {
                    let dot = Bounds::new(
                        point(area.origin.x + px(x - 3.25), area.origin.y + px(y - 3.25)),
                        size(px(6.5), px(6.5)),
                    );
                    w.paint_quad(
                        fill(dot, rgb(mix(t.selected, t.raised, faded))).corner_radii(px(3.25)),
                    );
                }
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full(),
    )
}
pub(super) fn word_row(label: impl Caption, words: Vec<AnyElement>, t: Theme) -> Div {
    div()
        .flex()
        .w_full()
        .min_h(px(32.))
        .gap(px(18.))
        .child(
            div()
                .min_w(px(74.))
                .flex_shrink_0()
                .line_height(px(32.))
                .text_color(rgb(t.third))
                .child(caption(label)),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .flex_1()
                .min_w_0()
                .items_center()
                .gap_x(px(18.))
                .text_color(rgb(t.ink))
                .children(words),
        )
}
pub(super) fn facets(left: Vec<Div>, right: Vec<Div>, narrow: bool) -> Div {
    let side = |share: f32, rows: Vec<Div>| {
        column()
            .when(narrow, |d| d.w_full())
            .when(!narrow, |d| d.flex_basis(px(0.)).flex_grow(share))
            .children(rows)
    };
    div()
        .flex()
        .when(narrow, |d| d.flex_col())
        .w_full()
        .flex_shrink_0()
        .gap_x(px(40.))
        .pt(px(12.))
        .pb(px(10.))
        .child(side(1.42, left))
        .child(side(1., right))
}
pub(super) fn count_bar(text: impl Caption, right: Vec<AnyElement>, t: Theme) -> Div {
    count_bar_beside(text, None, right, t)
}
pub(super) fn count_bar_beside(
    text: impl Caption,
    beside: Option<AnyElement>,
    right: Vec<AnyElement>,
    t: Theme,
) -> Div {
    div()
        .flex()
        .items_center()
        .w_full()
        .min_h(px(46.))
        .flex_shrink_0()
        .gap(px(24.))
        .text_color(rgb(t.second))
        .child(
            heading(text, 18.)
                .when(beside.is_some(), |d| d.flex_1())
                .min_w_0()
                .truncate()
                .text_color(rgb(t.ink)),
        )
        .children(beside.map(|button| div().flex_shrink_0().ml(px(-12.)).child(button)))
        .child(
            div()
                .flex()
                .items_center()
                .flex_shrink_0()
                .ml_auto()
                .gap(px(24.))
                .children(right),
        )
}
pub(super) fn section_title(label: impl Caption, t: Theme) -> Div {
    heading(label, 18.).mt(px(22.)).text_color(rgb(t.ink))
}
pub(super) fn setting_row(
    label: impl Caption,
    hint: impl Caption,
    control: AnyElement,
    t: Theme,
) -> AnyElement {
    let hint = hint.caption();
    div()
        .w_full()
        .min_h(px(66.))
        .flex()
        .flex_wrap()
        .items_center()
        .gap_x(px(20.))
        .gap_y(px(8.))
        .py(px(8.))
        .border_b_1()
        .border_color(rgb(t.rule))
        .child(
            column()
                .flex_1()
                .min_w(px(160.))
                .child(title(label))
                .when(!hint.is_empty(), |d| {
                    d.child(div().text_color(rgb(t.second)).child(spoken(hint)))
                }),
        )
        .child(
            div()
                .flex()
                .items_center()
                .min_w_0()
                .max_w_full()
                .gap(px(18.))
                .child(control),
        )
        .into_any_element()
}
/// A changing path or progress hint must not reflow the settings below it.
/// Keep the complete text available on hover when the row runs out of room.
pub(super) fn status_row(
    id: impl Into<SharedString>,
    label: impl Caption,
    hint: String,
    control: AnyElement,
    t: Theme,
) -> AnyElement {
    let label = label.caption();
    let detail: SharedString = match &label {
        Cow::Owned(path) => format!("{path} · {hint}").into(),
        Cow::Borrowed(_) => hint.clone().into(),
    };
    row()
        .w_full()
        .min_h(px(66.))
        .gap(px(20.))
        .py(px(8.))
        .border_b_1()
        .border_color(rgb(t.rule))
        .child(
            column()
                .id(id.into())
                .flex_1()
                .tooltip(move |_, cx| cx.new(|_| Tip(detail.clone(), t)).into())
                .child(
                    div()
                        .text_size(px(15.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .truncate()
                        .child(spoken(label)),
                )
                .child(div().text_color(rgb(t.second)).truncate().child(hint)),
        )
        .child(control)
        .into_any_element()
}
pub(super) fn check_box(on: bool, t: Theme) -> Div {
    div()
        .size(px(18.))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(3.))
        .border(px(1.5))
        .border_color(rgb(if on { t.accent } else { t.edge }))
        .when(on, |d| {
            d.bg(rgb(t.accent))
                .child(Icon::Check.draw(13., t.on_accent))
        })
}
fn segment(on: bool, t: Theme) -> Div {
    div()
        .flex()
        .items_center()
        .h(px(34.))
        .px(px(14.))
        .gap(px(8.))
        .rounded(px(4.))
        .text_color(rgb(if on { t.ink } else { t.second }))
        .when(on, |d| {
            d.bg(rgb(t.control_on())).font_weight(FontWeight::SEMIBOLD)
        })
}
fn control(t: Theme) -> Div {
    div()
        .flex()
        .items_center()
        .h(px(34.))
        .max_w_full()
        .flex_shrink_0()
        .rounded(px(4.))
        .bg(rgb(t.control()))
}

struct Tip(SharedString, Theme);
impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let t = self.1;
        div()
            .bg(rgb(t.selected))
            .text_color(rgb(t.ink))
            .font(theme::reading_font(BODY))
            .text_size(px(13.))
            .line_height(px(19.))
            .px(px(10.))
            .py(px(6.))
            .rounded(px(4.))
            .max_w(px(410.))
            .child(self.0.clone())
    }
}

type Act = Rc<dyn Fn(&mut Desk, &mut Window, &mut Context<Desk>)>;

pub(super) struct MenuItem {
    id: SharedString,
    label: Cow<'static, str>,
    key: &'static str,
    on: Option<bool>,
    danger: bool,
    act: Option<Act>,
}
impl MenuItem {
    pub(super) fn new(
        id: impl Into<SharedString>,
        label: impl Caption,
        f: impl Fn(&mut Desk, &mut Window, &mut Context<Desk>) + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.caption(),
            key: "",
            on: None,
            danger: false,
            act: Some(Rc::new(f)),
        }
    }
    pub(super) fn rule() -> Self {
        Self {
            id: SharedString::default(),
            label: Cow::Borrowed(""),
            key: "",
            on: None,
            danger: false,
            act: None,
        }
    }
    pub(super) fn key(mut self, key: &'static str) -> Self {
        self.key = key;
        self
    }
    pub(super) fn on(mut self, on: bool) -> Self {
        self.on = Some(on);
        self
    }
    pub(super) fn danger(mut self) -> Self {
        self.danger = true;
        self
    }
}

struct MenuState {
    focus: FocusHandle,
    scroll: ScrollHandle,
    index: Option<usize>,
}

#[derive(IntoElement)]
struct Menu {
    id: SharedString,
    desk: WeakEntity<Desk>,
    items: Vec<MenuItem>,
    theme: Theme,
}

fn run_item(desk: &WeakEntity<Desk>, act: &Act, w: &mut Window, cx: &mut App) {
    let _ = desk.update(cx, |desk, c| {
        desk.close_layer(w, c);
        act(desk, w, c);
        c.notify();
    });
}

impl RenderOnce for Menu {
    fn render(self, w: &mut Window, cx: &mut App) -> impl IntoElement {
        let t = self.theme;
        let state = w.use_keyed_state(self.id.clone(), cx, |w, cx| {
            let focus = cx.focus_handle();
            let handle = focus.clone();
            w.defer(cx, move |w, cx| handle.focus(w, cx));
            MenuState {
                focus,
                scroll: ScrollHandle::new(),
                index: None,
            }
        });
        let (focus, scroll, chosen) = {
            let state = state.read(cx);
            (state.focus.clone(), state.scroll.clone(), state.index)
        };
        let places: Vec<usize> = (0..self.items.len())
            .filter(|place| self.items[*place].act.is_some())
            .collect();
        let acts: Vec<Act> = self.items.iter().filter_map(|i| i.act.clone()).collect();
        let keyed = state.clone();
        let desk = self.desk.clone();
        let mut panel = div()
            .id(self.id)
            .role(Role::Menu)
            .key_context("Menu")
            .track_focus(&focus)
            .flex()
            .flex_col()
            .w_full()
            .max_h(w.viewport_size().height - px(48.))
            .overflow_y_scroll()
            .track_scroll(&scroll)
            .py(px(8.))
            .on_key_down(move |e: &KeyDownEvent, w, cx| {
                let key = e.keystroke.key.as_str();
                match key {
                    "up" | "down" | "home" | "end" => keyed.update(cx, |state, c| {
                        state.index = choose(state.index, acts.len(), key);
                        if let Some(place) = state.index.and_then(|index| places.get(index)) {
                            state.scroll.scroll_to_item(*place);
                        }
                        c.notify();
                    }),
                    "enter" | "space" if !e.is_held => {
                        if let Some(act) = keyed.read(cx).index.and_then(|index| acts.get(index)) {
                            run_item(&desk, act, w, cx);
                        }
                    }
                    _ => return,
                }
                cx.stop_propagation();
            });
        let mut index = 0;
        for item in self.items {
            let Some(act) = item.act else {
                panel = panel.child(div().h(px(1.)).my(px(6.)).flex_shrink_0().bg(rgb(t.rule)));
                continue;
            };
            let here = index;
            index += 1;
            let active = chosen == Some(here);
            let label = local_label_of(item.label, cx);
            let hovered = state.clone();
            let desk = self.desk.clone();
            panel = panel.child(
                div()
                    .id(item.id.clone())
                    .accessibility_id(item.id)
                    .aria_label(label.clone())
                    .map(|d| match item.on {
                        Some(on) => d.role(Role::MenuItemCheckBox).aria_toggled(if on {
                            Toggled::True
                        } else {
                            Toggled::False
                        }),
                        None => d.role(Role::MenuItem),
                    })
                    .flex()
                    .flex_shrink_0()
                    .items_center()
                    .h(px(38.))
                    .px(px(18.))
                    .gap(px(12.))
                    .cursor_pointer()
                    .text_color(rgb(if item.danger {
                        t.coral
                    } else if item.on == Some(true) {
                        t.accent
                    } else {
                        t.ink
                    }))
                    .when(active, |d| d.bg(rgb(t.selected)).aria_active_descendant())
                    .on_hover(move |over, _, cx| {
                        if *over {
                            hovered.update(cx, |state, c| {
                                state.index = Some(here);
                                c.notify();
                            });
                        }
                    })
                    .on_click({
                        let (desk, act) = (desk.clone(), act.clone());
                        move |_, w, cx| {
                            cx.stop_propagation();
                            run_item(&desk, &act, w, cx);
                        }
                    })
                    // See labeled_trigger: a screen reader's click runs the item itself.
                    .on_a11y_action(AccessibleAction::Click, move |_, w, cx| {
                        run_item(&desk, &act, w, cx);
                    })
                    .child(div().flex_1().min_w_0().truncate().child(label))
                    .when(!item.key.is_empty(), |d| d.child(key_hint(item.key, t))),
            );
        }
        panel
    }
}
fn local_label_of(label: Cow<'static, str>, cx: &App) -> SharedString {
    match label {
        Cow::Borrowed(key) => phrase(key, cx),
        Cow::Owned(text) => text.into(),
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Turn {
    First,
    Previous,
    Next,
    Last,
    Page(u32),
    Jump,
}

#[derive(Clone, Default)]
pub(super) struct Pager {
    pub(super) previous: bool,
    pub(super) next: bool,
    pub(super) first: bool,
    pub(super) last: bool,
    pub(super) numbers: Option<(u32, u32)>,
    pub(super) position: String,
    pub(super) note: Option<String>,
    pub(super) dates: bool,
    pub(super) jumps: bool,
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
        let f = Rc::new(f);
        let spoken = f.clone();
        let desk = cx.weak_entity();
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
            .focus_visible(move |s| s.border_color(rgb(t.accent)))
            .when(show_tooltip, |button| {
                button.tooltip(move |_, cx| cx.new(|_| Tip(label.clone(), t)).into())
            })
            .on_click(cx.listener(move |desk, _, w, c| {
                c.stop_propagation();
                f(desk, w, c);
                c.notify();
            }))
            // A screen reader asks for a click by control. Without this, GPUI clicks the
            // control's centre, which misses a control scrolled out of view, so nothing happens.
            .on_a11y_action(AccessibleAction::Click, move |_, w, cx| {
                let _ = desk.update(cx, |desk, c| {
                    spoken(desk, w, c);
                    c.notify();
                });
            })
    }
    pub(super) fn text_trigger(
        &self,
        cx: &Context<Self>,
        id: impl Into<SharedString>,
        label: impl Caption,
        f: impl Fn(&mut Desk, &mut Window, &mut Context<Desk>) + 'static,
    ) -> Stateful<Div> {
        self.labeled_trigger(id, label, false, cx, f)
            .flex()
            .items_center()
            // Its margins reach past a parent that fits its content, so a limit
            // of the parent's width would cut the label. It shrinks instead.
            .min_w_0()
            .mx(px(-6.))
            .px(px(4.))
            .rounded(px(4.))
    }
    pub(super) fn button(
        &self,
        cx: &Context<Self>,
        id: impl Into<SharedString>,
        kind: ButtonKind,
        label: impl Caption,
        f: impl Fn(&mut Desk, &mut Window, &mut Context<Desk>) + 'static,
    ) -> AnyElement {
        self.button_with(cx, id, kind, None, label, f)
    }
    pub(super) fn action(
        &self,
        cx: &Context<Self>,
        id: impl Into<SharedString>,
        kind: ButtonKind,
        icon: Icon,
        label: impl Caption,
        f: impl Fn(&mut Desk, &mut Window, &mut Context<Desk>) + 'static,
    ) -> AnyElement {
        self.button_with(cx, id, kind, Some(icon), label, f)
    }
    fn button_with(
        &self,
        cx: &Context<Self>,
        id: impl Into<SharedString>,
        kind: ButtonKind,
        icon: Option<Icon>,
        label: impl Caption,
        f: impl Fn(&mut Desk, &mut Window, &mut Context<Desk>) + 'static,
    ) -> AnyElement {
        let t = self.theme();
        let label = local_label(label, cx);
        let ink = match kind {
            ButtonKind::Primary => t.on_accent,
            ButtonKind::Secondary | ButtonKind::Quiet => t.ink,
            ButtonKind::Selected | ButtonKind::Accent => t.accent,
            ButtonKind::Danger => t.coral,
        };
        self.text_trigger(cx, id, label.clone(), f)
            .h(px(40.))
            .rounded(px(9.))
            .text_color(rgb(ink))
            .when(kind != ButtonKind::Quiet, |d| {
                d.font_weight(FontWeight::SEMIBOLD)
            })
            .when(kind == ButtonKind::Selected, |d| {
                d.aria_description(self.tr("Chosen"))
            })
            .map(|d| {
                if kind == ButtonKind::Primary {
                    let hover = mix(t.accent, t.ink, 0.16);
                    d.mx_0()
                        .px(px(18.))
                        .gap(px(10.))
                        .bg(rgb(t.accent))
                        .focus_visible(move |s| s.border_color(rgb(t.ink)))
                        .hover(move |h| h.bg(rgb(hover)))
                } else {
                    d.gap(px(8.))
                        .when(kind == ButtonKind::Secondary, |d| {
                            d.mx_0().px(px(12.)).bg(rgb(t.hover))
                        })
                        .when(kind == ButtonKind::Selected, |d| d.bg(rgb(t.hover)))
                        .hover(move |h| {
                            h.bg(rgb(
                                if matches!(kind, ButtonKind::Secondary | ButtonKind::Selected) {
                                    t.selected
                                } else {
                                    t.hover
                                },
                            ))
                        })
                }
            })
            .children(icon.map(|icon| {
                icon.draw(
                    if kind == ButtonKind::Primary {
                        16.
                    } else {
                        18.
                    },
                    ink,
                )
            }))
            .child(div().min_w_0().truncate().child(label))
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
            .rounded(px(4.))
            .hover(move |h| h.bg(rgb(t.hover)))
            .active(move |h| h.bg(rgb(t.selected)))
            .child(icon.draw(18., t.ink))
            .into_any_element()
    }
    pub(super) fn section_link(
        &self,
        cx: &Context<Self>,
        id: &'static str,
        label: &'static str,
        count: usize,
        on: bool,
        select: impl Fn(&mut Desk) + 'static,
    ) -> AnyElement {
        let t = self.theme();
        let ink = if on { t.accent } else { t.second };
        self.text_trigger(
            cx,
            id,
            format!("{} {count}", self.tr(label)),
            move |s, _, _| select(s),
        )
        .role(Role::Tab)
        .aria_selected(on)
        .relative()
        .flex_none()
        .h(px(44.))
        .gap(px(7.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(ink))
        .hover(move |d| d.text_color(rgb(t.ink)))
        .child(self.tr(label))
        .when(count > 0, |d| {
            d.child(
                div()
                    .text_size(px(12.))
                    .rounded_full()
                    .bg(rgb(t.hover))
                    .px(px(7.))
                    .child(count.to_string()),
            )
        })
        .when(on, |d| {
            d.aria_description(self.tr("Chosen")).child(
                div()
                    .absolute()
                    .bottom_0()
                    .left(px(4.))
                    .right(px(4.))
                    .rounded_full()
                    .h(px(2.))
                    .bg(rgb(ink)),
            )
        })
        .into_any_element()
    }

    pub(super) fn word(
        &self,
        cx: &Context<Self>,
        id: impl Into<SharedString>,
        label: impl Caption,
        count: Option<usize>,
        on: bool,
        f: impl Fn(&mut Desk, &mut Window, &mut Context<Desk>) + 'static,
    ) -> AnyElement {
        let t = self.theme();
        let label = local_label(label, cx);
        let count = count.map(grouped);
        let said = count
            .as_ref()
            .map_or_else(|| label.to_string(), |n| format!("{label}, {n}"));
        self.text_trigger(cx, id, said, f)
            .role(Role::CheckBox)
            .aria_toggled(if on { Toggled::True } else { Toggled::False })
            .h(px(32.))
            .gap(px(6.))
            .text_color(rgb(if on { t.accent } else { t.second }))
            .when(on, |d| {
                d.font_weight(FontWeight::SEMIBOLD)
                    .child(Icon::Check.draw(14., t.accent))
            })
            .when(!on, |d| d.hover(move |h| h.text_color(rgb(t.ink))))
            .child(div().min_w_0().truncate().child(label))
            .children(count.map(|n| {
                div()
                    .flex_none()
                    .whitespace_nowrap()
                    .min_w(px(20.))
                    .text_color(rgb(t.third))
                    .child(n)
            }))
            .into_any_element()
    }
    pub(super) fn drop_word(
        &self,
        cx: &Context<Self>,
        id: impl Into<SharedString>,
        label: impl Caption,
        open: bool,
        f: impl Fn(&mut Desk, &mut Window, &mut Context<Desk>) + 'static,
    ) -> AnyElement {
        let t = self.theme();
        let label = local_label(label, cx);
        self.text_trigger(cx, id, label.clone(), f)
            .aria_expanded(open)
            .h(px(32.))
            .gap(px(6.))
            .when(open, |d| {
                d.text_color(rgb(t.accent))
                    .font_weight(FontWeight::SEMIBOLD)
            })
            .when(!open, |d| d.hover(move |h| h.bg(rgb(t.hover))))
            .child(div().min_w_0().truncate().child(label))
            .child(Inherited(if open { Icon::Up } else { Icon::Down }, 14.))
            .into_any_element()
    }
    pub(super) fn dropdown(
        &self,
        cx: &Context<Self>,
        id: impl Into<SharedString>,
        label: impl Caption,
        open: bool,
        f: impl Fn(&mut Desk, &mut Window, &mut Context<Desk>) + 'static,
    ) -> AnyElement {
        let t = self.theme();
        let label = local_label(label, cx);
        let ink = if open { t.ink } else { t.second };
        self.labeled_trigger(id, label.clone(), false, cx, f)
            .aria_expanded(open)
            .flex()
            .items_center()
            .flex_shrink_0()
            .max_w_full()
            .h(px(34.))
            .px(px(12.))
            .gap(px(8.))
            .rounded(px(4.))
            .bg(rgb(if open { t.control_on() } else { t.control() }))
            .text_color(rgb(ink))
            .hover(move |h| h.bg(rgb(t.control_on())))
            .child(div().min_w_0().truncate().child(label))
            .child(Icon::Down.draw(14., ink))
            .into_any_element()
    }
    pub(super) fn menu(
        &self,
        cx: &Context<Self>,
        id: impl Into<SharedString>,
        items: Vec<MenuItem>,
    ) -> AnyElement {
        Menu {
            id: id.into(),
            desk: cx.weak_entity(),
            items,
            theme: self.theme(),
        }
        .into_any_element()
    }
    pub(super) fn popover(&self, width: Option<f32>, child: impl IntoElement) -> Div {
        let t = self.theme();
        let (drop, blur, shade) = if t.is_dark() {
            (24., 56., 0x04060bb8)
        } else {
            (18., 44., 0x1e203c3d)
        };
        div()
            .when_some(width, |d, width| d.w(px(width)))
            .max_w(px(self.viewport.0 - 2. * self.pad()))
            .occlude()
            .bg(rgb(t.raised))
            .text_color(rgb(t.ink))
            .shadow(vec![
                BoxShadow::new(px(0.), px(drop), rgba(shade).into()).blur_radius(px(blur)),
            ])
            .on_any_mouse_down(|_, _, cx| cx.stop_propagation())
            .child(child)
    }
    pub(super) fn switch(
        &self,
        cx: &Context<Self>,
        id: impl Into<SharedString>,
        label: impl Caption,
        on: bool,
        f: impl Fn(&mut Desk, &mut Window, &mut Context<Desk>) + 'static,
    ) -> AnyElement {
        let t = self.theme();
        let (track, knob) = if on {
            (t.accent, t.on_accent)
        } else {
            (t.switch_off(), t.knob_off())
        };
        self.labeled_trigger(id, label, false, cx, f)
            .role(Role::Switch)
            .aria_toggled(if on { Toggled::True } else { Toggled::False })
            .flex_shrink_0()
            .m(px(-4.))
            .p(px(2.))
            .rounded_full()
            .child(
                div()
                    .flex()
                    .items_center()
                    .w(px(40.))
                    .h(px(22.))
                    .p(px(3.))
                    .rounded_full()
                    .bg(rgb(track))
                    .when(on, |d| d.justify_end())
                    .child(div().size(px(16.)).rounded_full().bg(rgb(knob))),
            )
            .into_any_element()
    }
    pub(super) fn check(
        &self,
        cx: &Context<Self>,
        id: impl Into<SharedString>,
        label: impl Caption,
        on: bool,
        f: impl Fn(&mut Desk, &mut Window, &mut Context<Desk>) + 'static,
    ) -> AnyElement {
        let label = local_label(label, cx);
        self.text_trigger(cx, id, label.clone(), f)
            .role(Role::CheckBox)
            .aria_toggled(if on { Toggled::True } else { Toggled::False })
            .h(px(36.))
            .gap(px(12.))
            .child(check_box(on, self.theme()))
            .child(div().min_w_0().truncate().child(label))
            .into_any_element()
    }
    pub(super) fn tick(
        &self,
        cx: &Context<Self>,
        id: impl Into<SharedString>,
        label: impl Caption,
        on: bool,
        f: impl Fn(&mut Desk, &mut Window, &mut Context<Desk>) + 'static,
    ) -> AnyElement {
        let t = self.theme();
        self.labeled_trigger(id, label, false, cx, f)
            .role(Role::CheckBox)
            .aria_toggled(if on { Toggled::True } else { Toggled::False })
            .flex_shrink_0()
            .m(px(-2.))
            .rounded(px(4.))
            .bg(rgb(t.ground))
            .child(check_box(on, t))
            .into_any_element()
    }
    pub(super) fn segmented(
        &self,
        cx: &Context<Self>,
        id: impl Into<SharedString>,
        labels: &[SharedString],
        chosen: usize,
        f: impl Fn(&mut Desk, usize, &mut Window, &mut Context<Desk>) + 'static,
    ) -> AnyElement {
        let t = self.theme();
        let id: SharedString = id.into();
        let f = Rc::new(f);
        let mut group = control(t).id(id.clone()).role(Role::RadioGroup);
        for (index, label) in labels.iter().enumerate() {
            let on = index == chosen;
            let f = f.clone();
            group = group.child(
                self.labeled_trigger(
                    format!("{id}-{index}"),
                    label.clone(),
                    false,
                    cx,
                    move |desk, w, c| f(desk, index, w, c),
                )
                .role(Role::RadioButton)
                .aria_toggled(if on { Toggled::True } else { Toggled::False })
                .flex()
                .items_center()
                .min_w_0()
                .h(px(34.))
                .px(px(12.))
                .rounded(px(4.))
                .text_color(rgb(if on { t.ink } else { t.second }))
                .when(on, |d| {
                    d.bg(rgb(t.control_on())).font_weight(FontWeight::SEMIBOLD)
                })
                .when(!on, |d| d.hover(move |h| h.text_color(rgb(t.ink))))
                .child(div().min_w_0().truncate().child(label.clone())),
            );
        }
        group.into_any_element()
    }
    pub(super) fn stepper(
        &self,
        cx: &Context<Self>,
        id: impl Into<SharedString>,
        value: impl Caption,
        f: impl Fn(&mut Desk, i32, &mut Window, &mut Context<Desk>) + 'static,
    ) -> AnyElement {
        self.sized_stepper(cx, id, value, 68., f)
    }
    pub(super) fn sized_stepper(
        &self,
        cx: &Context<Self>,
        id: impl Into<SharedString>,
        value: impl Caption,
        width: f32,
        f: impl Fn(&mut Desk, i32, &mut Window, &mut Context<Desk>) + 'static,
    ) -> AnyElement {
        let t = self.theme();
        let id: SharedString = id.into();
        let value = local_label(value, cx);
        let f = Rc::new(f);
        let step = |suffix: &str, icon: Icon, verb: &'static str, delta: i32| {
            let f = f.clone();
            self.labeled_trigger(
                format!("{id}-{suffix}"),
                format!("{}, {value}", self.tr(verb)),
                false,
                cx,
                move |desk, w, c| f(desk, delta, w, c),
            )
            .w(px(42.))
            .h(px(34.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(4.))
            .hover(move |h| h.bg(rgb(t.control_on())))
            .child(icon.draw(14., t.second))
        };
        control(t)
            .child(step("less", Icon::Minus, "Decrease", -1))
            .child(
                segment(true, t)
                    .px(px(6.))
                    .min_w_0()
                    .w(px(width))
                    .justify_center()
                    .child(div().min_w_0().truncate().child(value.clone())),
            )
            .child(step("more", Icon::Plus, "Increase", 1))
            .into_any_element()
    }
    pub(super) fn token(
        &self,
        cx: &Context<Self>,
        id: impl Into<SharedString>,
        tag: &Tag,
        excluded: bool,
        flip: impl Fn(&mut Desk, &mut Window, &mut Context<Desk>) + 'static,
        remove: impl Fn(&mut Desk, &mut Window, &mut Context<Desk>) + 'static,
    ) -> AnyElement {
        let t = self.theme();
        let id: SharedString = id.into();
        let label = self.tag_label(tag);
        let color = tag_color(&tag.kind, t);
        let (sign, turned, spoken) = if excluded {
            (
                Icon::Minus,
                "Search with {tag}",
                "Remove {tag}, which is excluded",
            )
        } else {
            (Icon::Plus, "Search without {tag}", "Remove {tag}")
        };
        let turned = self.tr(turned).replace("{tag}", &label);
        div()
            .flex()
            .items_center()
            .flex_shrink_0()
            .max_w(px(260.))
            .gap(px(7.))
            .text_size(px(16.))
            .line_height(px(24.))
            .text_color(rgb(color))
            .child(
                self.trigger(format!("invert-{id}"), turned, cx, flip)
                    .flex()
                    .items_center()
                    .flex_shrink_0()
                    .h(px(32.))
                    .mx(px(-6.))
                    .px(px(4.))
                    .rounded(px(4.))
                    .hover(move |h| h.bg(rgb(t.hover)))
                    .child(sign.draw(14., color)),
            )
            .child(
                self.text_trigger(cx, id, self.tr(spoken).replace("{tag}", &label), remove)
                    .flex_shrink(1.)
                    .min_w_0()
                    .h(px(32.))
                    .gap(px(7.))
                    .hover(move |h| h.bg(rgb(t.hover)))
                    .child(div().min_w_0().truncate().child(label))
                    .child(Icon::Close.draw(13., t.third)),
            )
            .into_any_element()
    }
    pub(super) fn query_line(
        &self,
        cx: &Context<Self>,
        tokens: Vec<AnyElement>,
        field: Entity<input::TextInput>,
        end: Vec<AnyElement>,
    ) -> Div {
        let t = self.theme();
        let typing = self.focused.as_ref() == Some(&field.focus_handle(cx));
        let (height, size, icon) = match (self.active.is_some(), self.narrow()) {
            (true, true) => (46., 18., 20.),
            (true, false) => (48., 18., 20.),
            _ => (56., 22., 22.),
        };
        div()
            .flex()
            .items_center()
            .w_full()
            .h(px(height))
            .flex_shrink_0()
            .gap(px(14.))
            .text_size(px(size))
            .line_height(px(size + 8.))
            .map(|d| {
                if typing {
                    d.border_b_2().border_color(rgb(t.accent))
                } else {
                    d.border_b_1().border_color(rgb(t.edge))
                }
            })
            .child(Icon::Search.draw(icon, t.ink))
            .when(!tokens.is_empty(), |d| {
                d.child(
                    div()
                        .id("query-tokens")
                        .flex()
                        .items_center()
                        .min_w_0()
                        .gap(px(14.))
                        .px(px(6.))
                        .mx(px(-6.))
                        .overflow_x_scroll()
                        .children(tokens),
                )
            })
            .child(div().flex_1().min_w(px(120.)).child(field))
            .when(!end.is_empty(), |d| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .min_w_0()
                        .gap(px(if self.narrow() { 14. } else { 22. }))
                        .text_size(px(14.))
                        .line_height(px(20.))
                        .text_color(rgb(t.second))
                        .children(end),
                )
            })
    }
    pub(super) fn message(
        &self,
        _: &Context<Self>,
        title: impl Caption,
        text: impl Caption,
        extra: Option<AnyElement>,
        actions: Vec<AnyElement>,
    ) -> AnyElement {
        let t = self.theme();
        // The words and actions sit at the top of the place, never below a filler that
        // can grow past the window: a failed site must say so where it can be read.
        div()
            .flex()
            .flex_col()
            .items_center()
            .w_full()
            .pt(px(if self.narrow() { 48. } else { 88. }))
            .pb(px(48.))
            .px(px(24.))
            .child(pixel(title, 28., 34.).max_w(px(640.)).text_center())
            .child(
                div()
                    .mt(px(12.))
                    .max_w(px(560.))
                    .text_size(px(15.))
                    .line_height(px(22.))
                    .text_center()
                    .text_color(rgb(t.second))
                    .child(caption(text)),
            )
            .children(extra)
            .when(!actions.is_empty(), |d| {
                d.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .justify_center()
                        .items_center()
                        .mt(px(24.))
                        .gap(px(10.))
                        .children(actions),
                )
            })
            .into_any_element()
    }
    pub(super) fn pager(
        &self,
        cx: &Context<Self>,
        id: impl Into<SharedString>,
        pager: Pager,
        f: impl Fn(&mut Desk, Turn, &mut Window, &mut Context<Desk>) + 'static,
    ) -> AnyElement {
        let t = self.theme();
        let id: SharedString = id.into();
        let f = Rc::new(f);
        let turn = |to: Turn| {
            let f = f.clone();
            move |desk: &mut Desk, w: &mut Window, c: &mut Context<Desk>| f(desk, to, w, c)
        };
        let step = |suffix: &str, label: &'static str, enabled: bool, to: Turn| {
            let ahead = to == Turn::Next;
            let ink = if ahead { t.ink } else { t.second };
            let face = segment(ahead, t)
                .px(px(12.))
                .children((!ahead).then(|| Icon::Left.draw(14., ink)))
                .child(self.tr(label))
                .children(ahead.then(|| Icon::Right.draw(14., ink)));
            if enabled {
                self.labeled_trigger(format!("{id}-{suffix}"), label, false, cx, turn(to))
                    .flex()
                    .items_center()
                    .h(px(34.))
                    .rounded(px(4.))
                    .when(ahead, |d| d.bg(rgb(t.control_on())))
                    .hover(move |h| h.bg(rgb(t.control_on())))
                    .child(face)
                    .into_any_element()
            } else {
                div()
                    .border_2()
                    .border_color(transparent_black())
                    .opacity(0.45)
                    .child(face)
                    .into_any_element()
            }
        };
        let edge = |suffix: &str, label: &'static str, to: Turn| {
            self.text_trigger(cx, format!("{id}-{suffix}"), label, turn(to))
                .h(px(34.))
                .text_color(rgb(t.second))
                .hover(move |h| h.text_color(rgb(t.ink)))
                .child(self.tr(label))
        };
        let edges = pager.numbers.is_none() && self.viewport.0 >= 860.;
        let split = range_end(&pager.position);
        let numbers = pager
            .numbers
            .filter(|_| !self.narrow())
            .map(|(page, last)| {
                div().flex().flex_shrink_0().gap(px(4.)).children(
                    page_numbers(page, last).into_iter().map(|number| {
                        let cell = |d: Div| {
                            d.min_w(px(32.))
                                .h(px(30.))
                                .px(px(6.))
                                .flex()
                                .items_center()
                                .justify_center()
                        };
                        let Some(number) = number else {
                            return cell(div())
                                .text_color(rgb(t.second))
                                .child("…")
                                .into_any_element();
                        };
                        let on = number == page;
                        self.labeled_trigger(
                            format!("{id}-page-{number}"),
                            self.tr("Page {n}").replace("{n}", &number.to_string()),
                            false,
                            cx,
                            turn(Turn::Page(number)),
                        )
                        .when(on, |d| d.aria_description(self.tr("Chosen")))
                        .rounded(px(4.))
                        .text_color(rgb(if on { t.on_accent } else { t.second }))
                        .when(on, |d| {
                            d.bg(rgb(t.accent)).font_weight(FontWeight::SEMIBOLD)
                        })
                        .when(!on, |d| d.hover(move |h| h.bg(rgb(t.hover))))
                        .child(cell(div()).child(grouped(number as usize)))
                        .into_any_element()
                    }),
                )
            });
        let jump = pager.numbers.map(|(page, last)| {
            let f = f.clone();
            let words = self.tr("Go to page");
            let label = if pager.jumps {
                let key = format!("{id}-date");
                let open = self.layer_open(&key);
                self.text_trigger(cx, key, "Go to page", turn(Turn::Jump))
                    .aria_expanded(open)
                    .h(px(34.))
                    .when(open, |d| d.text_color(rgb(t.accent)))
                    .hover(move |h| h.bg(rgb(t.hover)))
                    .child(words)
                    .into_any_element()
            } else {
                words.into_any_element()
            };
            div()
                .flex()
                .items_center()
                .gap(px(14.))
                .text_color(rgb(t.second))
                .child(label)
                .child(self.stepper(
                    cx,
                    format!("{id}-jump"),
                    grouped(page as usize),
                    move |desk, delta, w, c| {
                        let to = page.saturating_add_signed(delta).clamp(1, last.max(1));
                        if to != page {
                            f(desk, Turn::Page(to), w, c);
                        }
                    },
                ))
        });
        let date = pager.dates.then(|| {
            let id = format!("{id}-date");
            let open = self.layer_open(&id);
            self.dropdown(cx, id, "Go to a date", open, turn(Turn::Jump))
        });
        div()
            .id(id.clone())
            .role(Role::Navigation)
            .aria_label(self.tr("Pages"))
            .flex()
            .items_center()
            .w_full()
            .h(px(60.))
            .flex_shrink_0()
            .gap(px(22.))
            .px(px(self.pad()))
            .bg(rgb(t.ground))
            .border_t_1()
            .border_color(rgb(t.rule))
            .whitespace_nowrap()
            .when(edges && pager.first, |d| {
                d.child(edge("first", "First page", Turn::First))
            })
            .child(
                control(t)
                    .child(step("previous", "Previous", pager.previous, Turn::Previous))
                    .child(step("next", "Next", pager.next, Turn::Next)),
            )
            .children(numbers)
            .when(edges && pager.last, |d| {
                d.child(edge("last", "Last page", Turn::Last))
            })
            .child(
                div()
                    .flex()
                    .min_w_0()
                    .overflow_hidden()
                    .child(
                        div()
                            .flex_shrink_0()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(pager.position[..split].to_owned()),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_color(rgb(t.second))
                            .child(pager.position[split..].replacen(' ', "\u{a0}", 1)),
                    ),
            )
            .children(pager.note.filter(|_| !self.narrow()).map(|note| {
                div()
                    .min_w_0()
                    .truncate()
                    .text_color(rgb(t.second))
                    .child(note)
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .flex_shrink_0()
                    .ml_auto()
                    .gap(px(14.))
                    .children(jump)
                    .children(date),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::strip_cells;

    #[test]
    fn progress_cells_fit_the_measured_slot_without_moving_as_work_advances() {
        assert_eq!(strip_cells(0., 1, 12), (0, 0));
        assert_eq!(strip_cells(64., 0, 0), (0, 0));
        assert_eq!(strip_cells(64., 0, 12), (0, 12));
        assert_eq!(strip_cells(64., 1, 2000), (1, 16));
        assert_eq!(strip_cells(64., 1000, 2000), (8, 16));
        assert_eq!(strip_cells(64., 1999, 2000), (15, 16));
        assert_eq!(strip_cells(64., 2000, 2000), (16, 16));
        assert_eq!(strip_cells(477., 2000, 2000), (119, 119));
        assert_eq!(strip_cells(478., 2000, 2000), (120, 120));
        assert_eq!(strip_cells(560., usize::MAX, usize::MAX), (120, 120));
    }
}
