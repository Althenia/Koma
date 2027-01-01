use super::canvas::{DRAWER, FOOTER, HEADER, PANEL};
use super::*;
use koma_desktop::options::neighbor;
use koma_desktop::restore::pipeline::{Batch, BatchState};
use std::{cell::Cell, rc::Rc};

const FILLED_BOOKMARK: &[u8] = b"<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 24 24'><path fill='currentColor' stroke='currentColor' stroke-width='2' stroke-linejoin='round' d='M6 3h12v18l-6-4-6 4Z'/></svg>";
const VIEW_ICON: &[u8] = b"<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 24 24'><path fill='none' stroke='currentColor' stroke-width='2' stroke-linecap='round' d='M4 7h10M18 7h2M4 17h2M10 17h10M14 5v4M6 15v4'/></svg>";

fn bookmark_icon(filled: bool, size: f32, ink: u32) -> Svg {
    let icon = Icon::Bookmark.draw(size, ink);
    if filled {
        icon.data(FILLED_BOOKMARK)
    } else {
        icon
    }
}

fn view_icon(size: f32, ink: u32) -> Svg {
    svg()
        .data(VIEW_ICON)
        .size(px(size))
        .flex_shrink_0()
        .text_color(rgb(ink))
}

pub(super) fn arrows(rtl: bool) -> (&'static str, &'static str) {
    if rtl { ("←", "→") } else { ("→", "←") }
}

pub(super) fn chip(t: Theme) -> Div {
    div()
        .flex()
        .flex_none()
        .whitespace_nowrap()
        .items_center()
        .justify_center()
        .h(px(34.))
        .min_w(px(34.))
        .px(px(12.))
        .rounded(px(4.))
        .bg(rgb(t.hover))
}

fn at(page: usize, total: usize) -> f32 {
    page.saturating_sub(1) as f32 / total.saturating_sub(1).max(1) as f32
}

fn shade(t: Theme) -> Div {
    div()
        .w_full()
        .bg(rgba(t.ground << 8 | 0xf0))
        .text_color(rgb(t.ink))
        .occlude()
}

const FLOWS: [PageFlow; 3] = [PageFlow::One, PageFlow::Two, PageFlow::Scroll];
pub(super) const DIRECTIONS: [(Direction, &str, &str); 3] = [
    (Direction::RightToLeft, "reader-rtl", "Right to left"),
    (Direction::LeftToRight, "reader-ltr", "Left to right"),
    (Direction::Down, "reader-down", "Down"),
];
const FITS: [ReaderFit; 2] = [ReaderFit::Contain, ReaderFit::Width];
const TURN_IDS: [&str; 3] = ["page-turn-flip", "page-turn-fade", "page-turn-off"];
pub(super) const INTERVALS: [u32; 9] = [1, 2, 3, 5, 8, 10, 15, 30, 60];

pub(super) type Field = fn(&mut ReaderOptions) -> &mut u8;
pub(super) type Flag = fn(&mut ReaderOptions) -> &mut bool;

impl Desk {
    pub(super) fn folio(&self, g: &Gallery, page: usize) -> String {
        let mut pages = self.screen(g, page);
        pages.sort_unstable();
        pages
            .iter()
            .map(usize::to_string)
            .collect::<Vec<_>>()
            .join(", ")
    }
    pub(super) fn folio_range(&self, g: &Gallery, page: usize) -> String {
        let mut pages = self.screen(g, page);
        pages.sort_unstable();
        pages
            .iter()
            .map(usize::to_string)
            .collect::<Vec<_>>()
            .join("–")
    }
    pub(super) fn is_bookmarked(&self, g: &Gallery, page: usize) -> bool {
        self.lib
            .bookmarks
            .get(&g.url)
            .is_some_and(|pages| pages.contains(&page))
    }
    fn compare_target(&self, g: &Gallery, active_batch: Option<&Batch>) -> usize {
        if self.restore.engine.has_page(&g.url, self.page) {
            return self.page;
        }
        if let Some(page) = active_batch.and_then(|b| b.compare_page.or(b.review_page)) {
            return page;
        }
        (1..=g.pages)
            .find(|&p| self.restore.engine.has_page(&g.url, p))
            .unwrap_or(self.page)
    }
    fn reader_action_button(&self, g: &Gallery, cx: &Context<Self>) -> AnyElement {
        let t = self.theme();
        let show_label = self.viewport.0 >= 1200.;
        let local = restore::on_device(self, g);
        let active_batch = self.restore.engine.latest_batch(&g.url);
        let pending = active_batch.is_some_and(|b| {
            matches!(
                b.state,
                BatchState::Running | BatchState::Queued | BatchState::Paused
            )
        });
        let done = self.restore.engine.has_results(&g.url);
        let queued = self.lib.transfers.iter().any(|j| j.gallery.url == g.url);
        let (icon, label, mode) = if !local {
            if queued {
                (Icon::Clock, "View progress", 0u8)
            } else {
                (Icon::Download, "Download", 1u8)
            }
        } else if pending {
            (Icon::Clock, "View progress", 2u8)
        } else if done {
            (Icon::Spark, "Compare versions", 3u8)
        } else {
            (Icon::Spark, "Decen book", 4u8)
        };
        let id = if mode == 4 {
            "reader-decensor-book"
        } else {
            "reader-action"
        };
        let book = g.clone();
        let target = self.compare_target(g, active_batch);
        self.labeled_trigger(id, label, !show_label, cx, move |s, w, cx| match mode {
            0 => {
                s.leave_reader(cx);
                s.page = 0;
                s.go(Place::Downloads.tab(), w, cx);
            }
            1 => {
                if s.lib.transfer_options.needs_picker(book.site) {
                    s.leave_reader(cx);
                    s.page = 0;
                    s.start_download(book.clone(), w, cx);
                } else {
                    let original = book.site == Site::Nh || s.lib.transfer_options.original;
                    let group = s.lib.transfer_options.preferred_group().to_owned();
                    s.download_as(book.clone(), original, group);
                }
            }
            2 => {
                s.leave_reader(cx);
                s.page = 0;
                s.show_processing();
                s.go(Place::Ai.tab(), w, cx);
            }
            3 => s.open_compare(target, cx),
            _ => s.decensor_in_reader(w, cx),
        })
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .h(px(44.))
        .min_w(px(44.))
        .px(px(if show_label { 12. } else { 0. }))
        .gap(px(8.))
        .rounded(px(9.))
        .whitespace_nowrap()
        .text_color(rgb(t.accent))
        .font_weight(FontWeight::SEMIBOLD)
        .hover(move |h| h.bg(rgb(t.hover)))
        .child(icon.draw(18., t.accent))
        .when(show_label, |d| d.child(self.tr(label)))
        .into_any_element()
    }
    pub(in crate::ui) fn reader_choice(
        &self,
        cx: &Context<Self>,
        id: &'static str,
        label: &'static str,
        items: Vec<MenuItem>,
    ) -> AnyElement {
        let open = self.layer_open(id);
        let trigger = self.drop_word(cx, id, label, open, move |s, w, cx| {
            s.toggle_layer(id, w, cx)
        });
        let list = open.then(|| {
            let menu = self.menu(cx, format!("{id}-menu"), items);
            deferred(
                anchored()
                    .snap_to_window_with_margin(px(8.))
                    .child(self.popover(Some(220.), menu)),
            )
        });
        column()
            .flex_shrink_0()
            .child(trigger)
            .children(list)
            .into_any_element()
    }
    fn set_flow(&mut self, flow: PageFlow) {
        let fit = self.mode().fit(self.lib.fit);
        self.set_mode(self.mode().with_flow(flow, self.lib.rtl, fit));
    }
    pub(super) fn set_direction(&mut self, direction: Direction) {
        let fit = self.mode().fit(self.lib.fit);
        self.set_mode(self.mode().with_direction(direction, fit));
    }
    fn set_fit(&mut self, fit: ReaderFit) {
        let m = self.mode();
        self.lib.fit = fit;
        self.set_mode(ReadingMode::paged(m.spread(), m.rtl(), fit));
    }
    pub(super) fn reader_header(&self, g: &Gallery, cx: &Context<Self>) -> AnyElement {
        let t = self.theme();
        let m = self.mode();
        let narrow = self.narrow();
        let wide = self.viewport.0 >= 760.;
        let show_title = self.viewport.0 >= 520.;
        let show_view_label = self.viewport.0 >= 1200.;
        let page = self.page;
        let fit_control = (!narrow && !m.continuous()).then(|| {
            let fit = m.fit(self.lib.fit);
            let label = |fit| {
                if fit == ReaderFit::Width {
                    "Fit width"
                } else {
                    "Fit height"
                }
            };
            self.reader_choice(
                cx,
                "reader-fit",
                label(fit),
                FITS.map(|value| {
                    MenuItem::new(label(value), label(value), move |s, _, _| s.set_fit(value))
                        .on(value == fit)
                })
                .into(),
            )
        });
        let auto_control = (!narrow).then(|| {
            row()
                .w(px(114.))
                .flex_none()
                .justify_center()
                .child(self.button(
                    cx,
                    "reader-auto",
                    ButtonKind::Quiet,
                    if self.reader.automatic {
                        "Stop turning"
                    } else {
                        "Turn by itself"
                    },
                    |s, _, _| s.reader.play(!s.reader.automatic),
                ))
        });
        let bookmarked = self.is_bookmarked(g, page);
        let mark_book = g.clone();
        let mark_label = if bookmarked {
            format!("{} {page}", self.tr("Remove bookmark"))
        } else {
            format!("{} {page}", self.tr("Bookmark page"))
        };
        let bookmark = self
            .labeled_trigger("reader-bookmark", mark_label, true, cx, move |s, _, _| {
                s.toggle_bookmark(&mark_book, page);
            })
            .aria_toggled(if bookmarked {
                Toggled::True
            } else {
                Toggled::False
            })
            .flex()
            .items_center()
            .justify_center()
            .flex_shrink_0()
            .size(px(44.))
            .rounded(px(9.))
            .when(bookmarked, |d| d.bg(rgb(t.selected)))
            .hover(move |h| h.bg(rgb(t.hover)))
            .child(bookmark_icon(
                bookmarked,
                18.,
                if bookmarked { t.accent } else { t.ink },
            ));
        let view_active = self.reader.panel == Panel::Options;
        let view_btn = self
            .labeled_trigger(
                "reader-options",
                "Reading options",
                !show_view_label,
                cx,
                |s, w, cx| {
                    if s.reader.panel == Panel::Options {
                        s.close_reader_panel(w, cx);
                    } else {
                        s.open_panel(Panel::Options, w, cx);
                    }
                },
            )
            .flex()
            .items_center()
            .justify_center()
            .flex_shrink_0()
            .h(px(44.))
            .min_w(px(44.))
            .px(px(if show_view_label { 12. } else { 0. }))
            .gap(px(8.))
            .rounded(px(9.))
            .whitespace_nowrap()
            .text_color(rgb(if view_active { t.accent } else { t.ink }))
            .when(view_active, |d| d.bg(rgb(t.selected)))
            .hover(move |h| h.bg(rgb(t.hover)))
            .child(view_icon(18., if view_active { t.accent } else { t.ink }))
            .when(show_view_label, |d| d.child(self.tr("View")));
        let tools_active = self.reader.panel == Panel::Tools;
        let tools_btn = self
            .labeled_trigger("reader-tools", "More", true, cx, |s, w, cx| {
                if !s.close_reader_panel(w, cx) {
                    s.open_page_menu(None, w, cx);
                }
            })
            .flex()
            .items_center()
            .justify_center()
            .flex_shrink_0()
            .size(px(44.))
            .rounded(px(9.))
            .when(tools_active, |d| d.bg(rgb(t.selected)))
            .hover(move |h| h.bg(rgb(t.hover)))
            .child(Icon::More.draw(18., if tools_active { t.accent } else { t.ink }));
        let folio_label = format!("{} / {}", self.folio_range(g, page), g.pages);
        let folio = self
            .labeled_trigger("reader-pages", "Browse pages", false, cx, |s, w, cx| {
                s.open_panel(Panel::Pages, w, cx);
            })
            .flex()
            .items_center()
            .justify_center()
            .flex_shrink_0()
            .h(px(40.))
            .min_w(px(64.))
            .px(px(if wide { 16. } else { 10. }))
            .gap(px(8.))
            .rounded_full()
            .bg(rgb(0x23302f))
            .text_color(rgb(0xa1edd4))
            .font_weight(FontWeight::SEMIBOLD)
            .whitespace_nowrap()
            .hover(|h| h.bg(rgb(0x2d4240)))
            .when(self.viewport.0 >= 400., |d| {
                d.child(Icon::Grid.draw(15., 0xa1edd4))
            })
            .child(folio_label);
        let back = self
            .labeled_trigger("reader-back", "Back to book", !wide, cx, Self::back)
            .flex()
            .items_center()
            .justify_center()
            .flex_shrink_0()
            .h(px(44.))
            .min_w(px(44.))
            .px(px(if wide { 10. } else { 0. }))
            .gap(px(8.))
            .rounded(px(9.))
            .whitespace_nowrap()
            .text_color(rgb(t.ink))
            .hover(move |h| h.bg(rgb(t.hover)))
            .child(Icon::Back.draw(18., t.ink))
            .when(wide, |d| d.child(self.tr("Book")));
        let left = row()
            .flex_1()
            .min_w_0()
            .gap(px(if wide { 16. } else { 6. }))
            .child(back)
            .when(show_title, |d| {
                d.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .when(wide, |d| {
                            d.border_l_1().border_color(rgb(t.rule)).pl(px(16.))
                        })
                        .child(heading(g.title.clone(), if wide { 18. } else { 16. }).truncate()),
                )
            });
        let right = row()
            .flex_shrink_0()
            .justify_end()
            .gap(px(if wide { 4. } else { 0. }))
            .children(fit_control)
            .children(auto_control)
            .child(bookmark)
            .child(self.reader_action_button(g, cx))
            .child(view_btn)
            .child(tools_btn);
        div()
            .id("reader-header")
            .on_mouse_move(cx.listener(|s, _, _, _| s.reader.moved = Some(Instant::now())))
            .w_full()
            .h(px(HEADER))
            .px(px(if wide { 20. } else { 8. }))
            .bg(rgb(t.ground))
            .border_b_1()
            .border_color(rgba(0xffffff13))
            .shadow(vec![
                BoxShadow::new(px(0.), px(4.), rgba(0x00000033).into()).blur_radius(px(24.)),
            ])
            .text_color(rgb(t.ink))
            .occlude()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(if wide { 12. } else { 4. }))
            .child(left)
            .child(folio)
            .child(right)
            .into_any_element()
    }
    fn seek_bar(&self, g: &Gallery, cx: &Context<Self>) -> AnyElement {
        let t = self.theme();
        let total = g.pages;
        let page = self.reader.seek.unwrap_or(self.page);
        let rtl = self.mode().rtl();
        let fraction = at(page, total);
        let bounds = Rc::new(Cell::new((0f32, 1f32)));
        let painted = bounds.clone();
        let seek = move |x: Pixels| {
            let (left, width) = bounds.get();
            page_at((f32::from(x) - left) / width, total, rtl)
        };
        let down = seek.clone();
        let drag = seek.clone();
        let release = seek.clone();
        let hover = seek.clone();
        let preview = self
            .reader
            .seek
            .or(self.reader.hover)
            .map(|p| p.clamp(1, total.max(1)));
        div()
            .relative()
            .w_full()
            .h(px(14.))
            .flex()
            .items_center()
            .on_children_prepainted(move |rects, _, _| {
                if let Some(rect) = rects.first() {
                    painted.set((f32::from(rect.origin.x), f32::from(rect.size.width).max(1.)));
                }
            })
            .child(
                div()
                    .relative()
                    .w_full()
                    .h(px(4.))
                    .rounded_full()
                    .bg(rgb(0x495251))
                    .child(
                        div()
                            .absolute()
                            .h_full()
                            .w(relative(fraction))
                            .rounded_full()
                            .bg(rgb(t.accent))
                            .when(rtl, |el| el.right_0()),
                    )
                    .children(
                        self.lib
                            .bookmarks
                            .get(&g.url)
                            .into_iter()
                            .flatten()
                            .copied()
                            .filter(|&p| p >= 1 && p <= total)
                            .map(|p| {
                                let pos = if rtl { 1. - at(p, total) } else { at(p, total) };
                                div()
                                    .absolute()
                                    .top(px(-2.))
                                    .left(relative(pos))
                                    .ml(px(-4.))
                                    .size(px(8.))
                                    .rounded_full()
                                    .bg(rgb(t.amber))
                            }),
                    ),
            )
            .id("reader-seek")
            .accessibility_id("reader-seek")
            .role(Role::Slider)
            .aria_label("Page")
            .aria_min_numeric_value(1.)
            .aria_max_numeric_value(total as f64)
            .aria_numeric_value(page as f64)
            .aria_numeric_value_step(1.)
            .aria_orientation(Orientation::Horizontal)
            .track_focus(&self.reader.seek_focus)
            .tab_stop(true)
            .border_1()
            .border_color(transparent_black())
            .focus_visible(move |el| el.border_color(rgb(t.accent)))
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |s, e: &MouseDownEvent, _, cx| {
                    s.reader.play(false);
                    s.reader.hide = None;
                    s.reader.tap = None;
                    s.reader.seek = Some(down(e.position.x));
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(move |s, e: &MouseMoveEvent, _, cx| {
                s.reader.moved = Some(Instant::now());
                if e.dragging() && s.reader.seek.is_some() {
                    s.reader.seek = Some(drag(e.position.x));
                    cx.notify();
                } else if s.reader.hover != Some(hover(e.position.x)) {
                    s.reader.hover = Some(hover(e.position.x));
                    cx.notify();
                }
            }))
            .on_hover(cx.listener(|s, over: &bool, _, cx| {
                if !over {
                    s.reader.hover = None;
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |s, e: &MouseUpEvent, _, cx| {
                    if s.reader.seek.take().is_some() {
                        s.jump_to(seek(e.position.x));
                        cx.notify();
                    }
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(move |s, e: &MouseUpEvent, _, cx| {
                    if s.reader.seek.take().is_some() {
                        s.jump_to(release(e.position.x));
                        cx.notify();
                    }
                }),
            )
            .on_key_down(cx.listener(move |s, e: &KeyDownEvent, _, cx| {
                let d = if rtl { -1 } else { 1 };
                let delta = match e.keystroke.key.as_str() {
                    "left" => -d,
                    "right" => d,
                    "up" => 1,
                    "down" => -1,
                    _ => return,
                };
                if let Some(g) = s.active.clone() {
                    let p = s.screen_after(&g, s.page, delta);
                    s.goto_page(p);
                }
                cx.notify();
                cx.stop_propagation();
            }))
            .when_some(preview, |el, p| {
                el.child(self.seek_preview(
                    g,
                    p,
                    if rtl { 1. - at(p, total) } else { at(p, total) },
                ))
            })
            .into_any_element()
    }
    fn seek_preview(&self, g: &Gallery, page: usize, at: f32) -> Div {
        let t = self.theme();
        let mut picture = div().w(px(96.)).h(px(136.)).bg(rgb(t.selected));
        if let Some(image) = self.page_picture(g, page, 96.) {
            picture = picture.child(img(image).size_full().object_fit(ObjectFit::Contain));
        }
        div()
            .absolute()
            .bottom(px(96.))
            .left(relative(at))
            .ml(px(-104. * at))
            .w(px(104.))
            .flex()
            .flex_col()
            .items_center()
            .p(px(4.))
            .bg(rgb(t.raised))
            .child(picture)
            .child(folio_num(page.to_string(), 12.))
    }
    pub(super) fn reader_footer(&self, g: &Gallery, cx: &Context<Self>) -> AnyElement {
        let t = self.theme();
        let rtl = self.mode().rtl();
        let p = self.reader.seek.unwrap_or(self.page);
        let visible = self.screen(g, p);
        let compact = self.viewport.1 < 460.;
        let thumb_h = if compact { 46. } else { 58. };
        let thumb_w = if compact { 36. } else { 44. };
        let number = if self.narrow() && !self.mode().spread() {
            84.
        } else {
            132.
        };
        let room = self.viewport.0 - 2. * self.pad() - number - 88. - 20.;
        let count = (((room + 2.) / (thumb_w + 4.)).floor() as usize).clamp(1, 21);
        let mut strip = div()
            .flex()
            .flex_1()
            .min_w_0()
            .justify_center()
            .gap(px(4.))
            .when(rtl, |el| el.flex_row_reverse());
        for n in strip_pages(p, g.pages, count) {
            let current = visible.contains(&n);
            let marked = self.is_bookmarked(g, n);
            let mut thumb = self
                .labeled_trigger(
                    format!("strip-{n}"),
                    format!("{} {n}", self.tr("Open page")),
                    false,
                    cx,
                    move |s, _, _| s.jump_to(n),
                )
                .when(current, |d| d.aria_description(self.tr("Chosen")))
                .relative()
                .w(px(thumb_w))
                .h(px(thumb_h))
                .flex_shrink_0()
                .rounded(px(4.))
                .overflow_hidden()
                .border_color(rgb(if current { t.accent } else { t.ground }))
                .bg(rgb(t.raised))
                .when(!current, |el| el.opacity(0.6).hover(|h| h.opacity(1.)));
            thumb = match self.page_picture(g, n, thumb_w) {
                Some(image) => thumb.child(img(image).size_full().object_fit(ObjectFit::Cover)),
                None => thumb.child(folio_num(n.to_string(), 11.)),
            };
            if marked {
                thumb = thumb.child(
                    div()
                        .absolute()
                        .top(px(2.))
                        .right(px(2.))
                        .size(px(7.))
                        .rounded_full()
                        .bg(rgb(t.amber)),
                );
            }
            strip = strip.child(thumb);
        }
        let position = self
            .labeled_trigger("reader-position", "Browse pages", true, cx, |s, w, cx| {
                s.open_panel(Panel::Pages, w, cx)
            })
            .w(px(number))
            .flex_shrink_0()
            .flex()
            .items_baseline()
            .justify_center()
            .gap(px(4.))
            .h(px(44.))
            .rounded(px(9.))
            .hover(move |h| h.bg(rgb(t.hover)))
            .child(
                heading(self.folio_range(g, p), if compact { 18. } else { 20. })
                    .truncate()
                    .text_color(rgb(t.accent)),
            )
            .child(
                folio_num(format!("/ {}", g.pages), 13.)
                    .truncate()
                    .text_color(rgb(t.third)),
            );
        let turns = row()
            .flex_shrink_0()
            .gap(px(2.))
            .child(self.icon_button(
                cx,
                "reader-left",
                Icon::Left,
                if rtl {
                    "Next · Left"
                } else {
                    "Previous · Left"
                },
                |s, _, _| s.turn(-1),
            ))
            .child(position)
            .child(self.icon_button(
                cx,
                "reader-right",
                Icon::Right,
                if rtl {
                    "Previous · Right"
                } else {
                    "Next · Right"
                },
                |s, _, _| s.turn(1),
            ));
        shade(t)
            .id("reader-footer")
            .on_mouse_move(cx.listener(|s, _, _, _| s.reader.moved = Some(Instant::now())))
            .border_t_1()
            .border_color(rgba(0xffffff13))
            .flex()
            .flex_col()
            .justify_center()
            .h(px(FOOTER))
            .px(px(self.pad()))
            .py(px(8.))
            .gap(px(8.))
            .child(row().gap(px(16.)).child(turns).child(strip))
            .child(self.seek_bar(g, cx))
            .into_any_element()
    }
    pub(in crate::ui) fn side_panel(
        &self,
        cx: &Context<Self>,
        title: &'static str,
        body: Div,
    ) -> AnyElement {
        self.side_panel_with(cx, title, body, None)
    }
    /// A side panel whose `footer` stays in view below the scrolling body, for the action
    /// the panel exists for.
    pub(in crate::ui) fn side_panel_with(
        &self,
        cx: &Context<Self>,
        title: &'static str,
        body: Div,
        footer: Option<Div>,
    ) -> AnyElement {
        self.side_panel_sized(cx, title, PANEL, body, footer)
    }
    fn side_panel_sized(
        &self,
        cx: &Context<Self>,
        title: &'static str,
        width: f32,
        body: Div,
        footer: Option<Div>,
    ) -> AnyElement {
        let t = self.theme();
        column()
            .absolute()
            .top_0()
            .right_0()
            .bottom_0()
            .w(px(width.min(self.viewport.0)))
            .occlude()
            .bg(rgba(t.raised << 8 | 0xfa))
            .border_l_1()
            .border_color(rgb(t.rule))
            .shadow(vec![
                BoxShadow::new(px(-16.), px(0.), rgba(0x0608173d).into()).blur_radius(px(52.)),
            ])
            .text_color(rgb(t.ink))
            .child(
                row()
                    .w_full()
                    .flex_none()
                    .justify_between()
                    .pt(px(20.))
                    .px(px(24.))
                    .pb(px(12.))
                    .child(heading(title, 22.).flex_1().min_w_0().truncate())
                    .child(self.icon_button(
                        cx,
                        "reader-close",
                        Icon::Close,
                        "Close",
                        |s, w, cx| {
                            s.reader.capture = None;
                            s.close_reader_panel(w, cx);
                        },
                    )),
            )
            .child(
                div()
                    .id(title)
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px(px(24.))
                    .pb(px(20.))
                    .child(body),
            )
            .children(footer.map(|footer| {
                footer
                    .flex_none()
                    .px(px(24.))
                    .py(px(12.))
                    .border_t_1()
                    .border_color(rgb(t.rule))
            }))
            .into_any_element()
    }
    pub(super) fn number(
        &self,
        cx: &Context<Self>,
        id: &'static str,
        unit: &'static str,
        values: &'static [u32],
        field: Field,
    ) -> AnyElement {
        let value = u32::from(*field(&mut self.lib.reader.clone()));
        self.stepper(cx, id, format!("{value}{unit}"), move |s, delta, _, _| {
            *field(&mut s.lib.reader) = neighbor(values, value, delta) as u8;
            s.reader.reset_position();
            s.save();
        })
    }
    pub(super) fn count_row(
        &self,
        cx: &Context<Self>,
        id: &'static str,
        label: &'static str,
        unit: &'static str,
        values: &'static [u32],
        field: Field,
    ) -> AnyElement {
        setting_row(
            label,
            "",
            self.number(cx, id, unit, values, field),
            self.theme(),
        )
    }
    pub(super) fn flag_row(
        &self,
        cx: &Context<Self>,
        id: &'static str,
        label: &'static str,
        field: Flag,
    ) -> AnyElement {
        let on = *field(&mut self.lib.reader.clone());
        setting_row(
            label,
            "",
            self.switch(cx, id, label, on, move |s, _, _| {
                if id == "reader-letters"
                    && !on
                    && ["a", "d"]
                        .iter()
                        .any(|key| s.lib.reader.command(key).is_some())
                {
                    s.reader.notice = "Clear A and D in reader shortcuts first.".into();
                    s.status.clone_from(&s.reader.notice);
                    return;
                }
                *field(&mut s.lib.reader) = !on;
                if id == "reader-auto-webtoon" {
                    s.reader.webtoon = s.active.as_ref().is_some_and(|g| s.lib.reader.webtoon(g));
                }
                s.reader.reset_position();
                s.save();
            }),
            self.theme(),
        )
    }
    pub(super) fn flow_row(&self, cx: &Context<Self>) -> AnyElement {
        let flow = self.mode().flow();
        setting_row(
            "Pages",
            "",
            self.choices(
                cx,
                "reader-flow",
                &["One", "Two", "Scroll"],
                FLOWS.iter().position(|f| *f == flow).unwrap_or(0),
                |s, i, _, _| s.set_flow(FLOWS[i]),
            ),
            self.theme(),
        )
    }
    /// How a page turn moves: a page flip, a fade or at once.
    pub(super) fn page_turn_row(&self, cx: &Context<Self>) -> AnyElement {
        let chosen = self.lib.reader.page_animation;
        setting_row(
            "Page turn",
            "",
            self.pick(
                cx,
                "reader-page-turn",
                "Page turn",
                PageAnimation::ALL
                    .iter()
                    .zip(TURN_IDS)
                    .map(|(kind, id)| (id.to_string(), self.tr(kind.label()).to_string()))
                    .collect(),
                PageAnimation::ALL
                    .iter()
                    .position(|kind| *kind == chosen)
                    .unwrap_or(0),
                |s, i, _, _| {
                    s.lib.reader.page_animation = PageAnimation::ALL[i];
                    s.reader.flip = None;
                    s.reader.turned = None;
                    s.save();
                },
            ),
            self.theme(),
        )
    }
    pub(super) fn fit_row(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let m = self.mode();
        (!m.continuous()).then(|| {
            setting_row(
                "Fit",
                "",
                self.pick(
                    cx,
                    "reader-fit-choice",
                    "Fit",
                    vec![
                        ("fit-page".into(), self.tr("Whole page").to_string()),
                        ("fit-width".into(), self.tr("Fit width").to_string()),
                    ],
                    FITS.iter()
                        .position(|f| *f == m.fit(self.lib.fit))
                        .unwrap_or(0),
                    |s, i, _, _| s.set_fit(FITS[i]),
                ),
                self.theme(),
            )
        })
    }
    pub(super) fn options_panel(&self, cx: &Context<Self>) -> AnyElement {
        let t = self.theme();
        let m = self.mode();
        let direction = m.direction();
        let automatic = self.reader.automatic;
        let seconds = u32::from(self.lib.reader.seconds);
        let zoom_pct = (self.reader.zoom * 100.).round() as u32;
        let context = self
            .active
            .as_ref()
            .filter(|_| self.viewport.1 >= 510.)
            .map(|g| {
                row()
                    .w_full()
                    .pb(px(16.))
                    .mb(px(8.))
                    .gap(px(14.))
                    .border_b_1()
                    .border_color(rgb(t.rule))
                    .child(self.cover(g, 44., 62.))
                    .child(
                        column()
                            .flex_1()
                            .gap(px(4.))
                            .child(title(g.title.clone()).truncate())
                            .child(meta(
                                format!(
                                    "{} {} {} {}",
                                    self.tr("Page"),
                                    self.page,
                                    self.tr("of"),
                                    g.pages
                                ),
                                t,
                            )),
                    )
            });
        let zoom_control = row()
            .gap(px(6.))
            .child(self.button(
                cx,
                "reader-zoom-out",
                ButtonKind::Secondary,
                "−",
                |s, _, _| s.zoom(s.reader.zoom - 0.25),
            ))
            .child(
                div()
                    .min_w(px(48.))
                    .text_center()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(format!("{zoom_pct}%")),
            )
            .child(self.button(
                cx,
                "reader-zoom-in",
                ButtonKind::Secondary,
                "+",
                |s, _, _| s.zoom(s.reader.zoom + 0.25),
            ))
            .child(self.button(
                cx,
                "reader-zoom-reset",
                ButtonKind::Quiet,
                "Reset",
                |s, _, _| s.zoom(1.),
            ));
        let body = column()
            .children(context)
            .child(self.flow_row(cx))
            .children(self.fit_row(cx))
            .child(setting_row(
                "Direction",
                "",
                self.pick(
                    cx,
                    "reader-direction-choice",
                    "Direction",
                    DIRECTIONS
                        .map(|(_, id, label)| (id.to_string(), self.tr(label).to_string()))
                        .to_vec(),
                    DIRECTIONS
                        .iter()
                        .position(|d| d.0 == direction)
                        .unwrap_or(0),
                    |s, i, _, _| s.set_direction(DIRECTIONS[i].0),
                ),
                t,
            ))
            .child(self.page_turn_row(cx))
            .child(setting_row("Zoom", "", zoom_control.into_any_element(), t))
            .child(setting_row(
                "Turn by itself",
                "",
                self.stepper(
                    cx,
                    "reader-delay",
                    if automatic {
                        format!("{seconds} s")
                    } else {
                        self.tr("Off").to_string()
                    },
                    move |s, delta, _, _| {
                        if !automatic {
                            s.reader.play(delta > 0);
                        } else if delta < 0 && seconds <= INTERVALS[0] {
                            s.reader.play(false);
                        } else {
                            s.lib.reader.seconds = neighbor(&INTERVALS, seconds, delta) as u8;
                            s.save();
                        }
                    },
                ),
                t,
            ))
            .child(self.flag_row(cx, "reader-solo", "Cover stands alone", |o| {
                &mut o.first_alone
            }))
            .child(self.count_row(
                cx,
                "reader-gap",
                "Space between pages",
                "",
                &[0, 4, 8, 12, 16, 24, 32],
                |o| &mut o.space,
            ))
            .child(self.count_row(
                cx,
                "reader-light",
                "Brightness",
                "%",
                &[25, 40, 55, 70, 85, 100],
                |o| &mut o.brightness,
            ))
            .child(
                self.flag_row(cx, "reader-position-number", "Page number", |o| {
                    &mut o.show_position
                }),
            )
            .child(
                self.flag_row(cx, "reader-awake", "Keep the screen on", |o| {
                    &mut o.keep_awake
                }),
            )
            .child(self.flag_row(
                cx,
                "reader-auto-webtoon",
                "Long strips scroll by themselves",
                |o| &mut o.auto_webtoon,
            ))
            .child(self.flag_row(
                cx,
                "reader-orientation",
                "Another layout for tall windows",
                |o| &mut o.by_orientation,
            ))
            .child(
                row()
                    .flex_wrap()
                    .mt(px(20.))
                    .gap(px(12.))
                    .child(self.button(
                        cx,
                        "reader-all-settings",
                        ButtonKind::Secondary,
                        "All reading settings",
                        |s, _, cx| s.open_reading_settings(cx),
                    ))
                    .child(self.button(
                        cx,
                        "reader-bindings",
                        ButtonKind::Secondary,
                        "Keys and tap areas",
                        |s, w, cx| s.open_panel(Panel::Keys, w, cx),
                    )),
            );
        let footer = row()
            .gap(px(8.))
            .text_color(rgb(t.second))
            .child(Icon::Check.draw(15., t.accent))
            .child(
                div()
                    .text_size(px(13.))
                    .child(self.tr("Changes apply as you read")),
            );
        self.side_panel_sized(cx, "Reading options", DRAWER, body, Some(footer))
    }
    pub(super) fn open_reading_settings(&mut self, cx: &mut Context<Self>) {
        self.navigate(7, cx);
        self.settings.section = settings::Section::Reading;
        cx.notify();
    }
    pub(super) fn keys_panel(&self, cx: &Context<Self>) -> AnyElement {
        let body = column()
            .child(self.zone_rows(cx))
            .child(self.key_rows(cx))
            .child(
                self.flag_row(cx, "reader-mouse-side", "Mouse side buttons", |o| {
                    &mut o.side_buttons
                }),
            )
            .child(
                self.flag_row(cx, "reader-letters", "Turn with A and D", |o| {
                    &mut o.letter_turns
                }),
            );
        self.side_panel(cx, "Keys and tap areas", body)
    }
}
