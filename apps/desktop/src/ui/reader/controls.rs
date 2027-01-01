use super::canvas::{FOOTER, HEADER, PANEL};
use super::*;
use koma_desktop::options::neighbor;
use std::{cell::Cell, rc::Rc};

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
        let mut words = row().flex_shrink_0().gap(px(26.)).text_color(rgb(t.second));
        let flow = if narrow {
            "Options"
        } else {
            match m.flow() {
                PageFlow::One => "One page",
                PageFlow::Two => "Two pages",
                PageFlow::Scroll => "Scroll",
            }
        };
        words = words.child(
            self.drop_word(cx, "reader-options", flow, false, |s, w, cx| {
                s.open_panel(Panel::Options, w, cx)
            }),
        );
        if !narrow {
            let direction = DIRECTIONS
                .iter()
                .find(|d| d.0 == m.direction())
                .map_or("Down", |d| d.2);
            words = words.child(
                self.reader_choice(
                    cx,
                    "reader-direction",
                    direction,
                    DIRECTIONS
                        .iter()
                        .map(|&(value, id, label)| {
                            MenuItem::new(id, label, move |s, _, _| s.set_direction(value))
                                .on(value == m.direction())
                        })
                        .collect(),
                ),
            );
            if !m.continuous() {
                let fit = m.fit(self.lib.fit);
                let label = |fit| {
                    if fit == ReaderFit::Width {
                        "Fit width"
                    } else {
                        "Fit height"
                    }
                };
                words = words.child(
                    self.reader_choice(
                        cx,
                        "reader-fit",
                        label(fit),
                        FITS.map(|value| {
                            MenuItem::new(label(value), label(value), move |s, _, _| {
                                s.set_fit(value)
                            })
                            .on(value == fit)
                        })
                        .into(),
                    ),
                );
            }
            words = words.child(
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
                    )),
            );
        }
        if restore::on_device(self, g) {
            words = words.child(self.button(
                cx,
                "reader-decensor-book",
                ButtonKind::Quiet,
                "Decensor book",
                Self::decensor_in_reader,
            ));
        }
        words = words.child(self.drop_word(
            cx,
            "reader-tools",
            "This page",
            self.reader.panel == Panel::Tools,
            |s, w, cx| {
                if !s.close_reader_panel(w, cx) {
                    s.open_page_menu(None, w, cx);
                }
            },
        ));
        shade(t)
            .id("reader-header")
            .on_mouse_move(cx.listener(|s, _, _, _| s.reader.moved = Some(Instant::now())))
            .flex()
            .items_center()
            .h(px(HEADER))
            .px(px(self.pad()))
            .gap(px(24.))
            .child(self.action(
                cx,
                "reader-back",
                ButtonKind::Quiet,
                Icon::Back,
                "Back",
                Self::back,
            ))
            .child(heading(g.title.clone(), 18.).flex_1().min_w_0().truncate())
            .child(words)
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
                    .h(px(3.))
                    .bg(rgb(t.selected))
                    .child(
                        div()
                            .absolute()
                            .h_full()
                            .w(relative(fraction))
                            .bg(rgb(t.accent))
                            .when(rtl, |el| el.right_0()),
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
        let number = if self.narrow() && !self.mode().spread() {
            90.
        } else {
            150.
        };
        let room = self.viewport.0 - 2. * self.pad() - number - 72. - 20.;
        let count = (((room + 2.) / 52.).floor() as usize).clamp(1, 21);
        let mut strip = div()
            .flex()
            .flex_1()
            .min_w_0()
            .justify_center()
            .gap(px(2.))
            .when(rtl, |el| el.flex_row_reverse());
        for n in strip_pages(p, g.pages, count) {
            let current = visible.contains(&n);
            let mut thumb = self
                .labeled_trigger(
                    format!("strip-{n}"),
                    format!("{} {n}", self.tr("Open page")),
                    false,
                    cx,
                    move |s, _, _| s.jump_to(n),
                )
                .when(current, |d| d.aria_description(self.tr("Chosen")))
                .w(px(50.))
                .h(px(72.))
                .flex_shrink_0()
                .border_color(rgb(if current { t.accent } else { t.ground }))
                .bg(rgb(t.raised))
                .when(!current, |el| el.opacity(0.55).hover(|h| h.opacity(1.)));
            thumb = match self.page_picture(g, n, 50.) {
                Some(image) => thumb.child(img(image).size_full().object_fit(ObjectFit::Cover)),
                None => thumb.child(folio_num(n.to_string(), 12.)),
            };
            strip = strip.child(thumb);
        }
        let position = self
            .labeled_trigger("reader-position", "All pages", true, cx, |s, w, cx| {
                s.open_panel(Panel::Pages, w, cx)
            })
            .w(px(number))
            .flex_shrink_0()
            .child(
                heading(self.folio(g, p), 22.)
                    .truncate()
                    .text_color(rgb(t.accent)),
            )
            .child(
                folio_num(format!("{} {}", self.tr("of"), g.pages), 14.)
                    .truncate()
                    .text_color(rgb(t.third)),
            );
        let turns = row()
            .flex_shrink_0()
            .gap(px(4.))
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
            .flex()
            .flex_col()
            .h(px(FOOTER))
            .px(px(self.pad()))
            .py(px(14.))
            .gap(px(8.))
            .child(row().gap(px(20.)).child(turns).child(strip))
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
        let t = self.theme();
        column()
            .absolute()
            .top_0()
            .right_0()
            .bottom_0()
            .w(px(PANEL.min(self.viewport.0)))
            .occlude()
            .bg(rgba(t.raised << 8 | 0xfa))
            .text_color(rgb(t.ink))
            .child(
                row()
                    .w_full()
                    .flex_none()
                    .justify_between()
                    .pt(px(20.))
                    .px(px(28.))
                    .pb(px(8.))
                    .child(heading(title, 24.).flex_1().min_w_0().truncate())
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
                    .px(px(28.))
                    .pb(px(20.))
                    .child(body),
            )
            .children(footer.map(|footer| {
                footer
                    .flex_none()
                    .px(px(28.))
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
        let direction = self.mode().direction();
        let automatic = self.reader.automatic;
        let seconds = u32::from(self.lib.reader.seconds);
        let body = column()
            .child(self.flow_row(cx))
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
            .children(self.fit_row(cx))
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
            .child(self.page_turn_row(cx))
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
                    .gap(px(26.))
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
        self.side_panel(cx, "Reading options", body)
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
