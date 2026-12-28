use super::*;
use std::{cell::Cell, rc::Rc};

type Switch = (
    &'static str,
    &'static str,
    fn(&mut ReaderOptions) -> &mut bool,
);
type Cycle = (
    &'static str,
    &'static str,
    &'static [u8],
    fn(&mut ReaderOptions) -> &mut u8,
);

fn bar(t: Theme) -> Div {
    row()
        .w_full()
        .flex_none()
        .px(px(12.))
        .h(px(48.))
        .bg(rgb(t.surface))
        .border_1()
        .border_color(rgb(t.rule))
        .rounded(px(8.))
        .text_color(rgb(t.ink))
}

pub(super) fn chosen(selected: bool) -> ButtonKind {
    if selected {
        ButtonKind::Selected
    } else {
        ButtonKind::Quiet
    }
}

impl Desk {
    pub(super) fn reader_header(&self, g: &Gallery, cx: &Context<Self>) -> AnyElement {
        let t = self.theme();
        let playing = self.reader.automatic;
        let p = self.reader.seek.unwrap_or(self.page);
        let folio = if self
            .mode()
            .pages(p, g.pages, self.lib.reader.first_alone)
            .len()
            == 2
        {
            format!("Page {p}–{} / {}", p + 1, g.pages)
        } else {
            format!("Page {p} / {}", g.pages)
        };
        bar(t)
            .child(self.icon_button(cx, "reader-back", Icon::Back, "Back · Esc", Self::back))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(g.title.clone()),
            )
            .when(self.viewport.0 >= 900., |el| {
                let mut badge = g.site.name().to_string();
                if g.effective_language().is_some() {
                    badge.push_str(&format!(" · {}", g.language_code()));
                }
                el.child(
                    div()
                        .px(px(8.))
                        .py(px(2.))
                        .rounded(px(4.))
                        .bg(rgb(t.surface_1))
                        .border_1()
                        .border_color(rgb(t.rule))
                        .text_size(px(12.))
                        .text_color(rgb(t.muted))
                        .child(badge),
                )
            })
            .when(self.viewport.0 >= 720., |el| {
                el.child(
                    div()
                        .font_family(theme::PIXEL)
                        .px(px(8.))
                        .py(px(2.))
                        .rounded(px(4.))
                        .bg(rgb(t.surface_1))
                        .border_1()
                        .border_color(rgb(t.rule))
                        .text_size(px(12.))
                        .text_color(rgb(t.ink))
                        .child(folio),
                )
            })
            .child(self.icon_button(
                cx,
                "reader-auto",
                if playing { Icon::Pause } else { Icon::Play },
                if playing {
                    "Stop automatic reading"
                } else {
                    "Start automatic reading"
                },
                |s, _, _| s.reader.play(!s.reader.automatic),
            ))
            .child(
                self.icon_button(cx, "reader-strip", Icon::Grid, "Thumbnails", |s, w, cx| {
                    s.open_panel(Panel::Strip, w, cx)
                }),
            )
            .child(self.icon_button(
                cx,
                "reader-options",
                Icon::Settings,
                "Reading options",
                |s, w, cx| s.open_panel(Panel::Options, w, cx),
            ))
            .child(self.icon_button(
                cx,
                "reader-tools",
                Icon::More,
                "Page actions · Shift+F10",
                |s, w, cx| s.open_panel(Panel::Tools, w, cx),
            ))
            .child(
                self.icon_button(cx, "reader-hide", Icon::Eye, "Hide controls", |s, w, cx| {
                    w.focus(&s.focus, cx);
                    s.reader.toggle_controls(false);
                }),
            )
            .into_any_element()
    }
    fn seek_bar(&self, g: &Gallery, cx: &Context<Self>) -> AnyElement {
        let t = self.theme();
        let total = g.pages;
        let page = self.reader.seek.unwrap_or(self.page);
        let rtl = self.mode().rtl();
        let fraction = page.saturating_sub(1) as f32 / total.saturating_sub(1).max(1) as f32;
        let bounds = Rc::new(Cell::new((0f32, 1f32)));
        let painted = bounds.clone();
        let seek = move |x: Pixels| {
            let (left, width) = bounds.get();
            page_at((f32::from(x) - left) / width, total, rtl)
        };
        let down = seek.clone();
        let drag = seek.clone();
        let release = seek.clone();
        div()
            .relative()
            .flex_1()
            .min_w(px(64.))
            .h(px(32.))
            .flex()
            .items_center()
            .px(px(8.))
            .on_children_prepainted(move |rects, _, _| {
                if let Some(rect) = rects.first() {
                    painted.set((f32::from(rect.origin.x), f32::from(rect.size.width).max(1.)));
                }
            })
            .child(
                div()
                    .relative()
                    .w_full()
                    .h(px(5.))
                    .rounded(px(3.))
                    .bg(rgb(t.surface_2))
                    .border_1()
                    .border_color(rgb(t.rule))
                    .child(
                        div()
                            .absolute()
                            .h_full()
                            .rounded(px(3.))
                            .w(relative(fraction))
                            .bg(rgb(t.primary))
                            .when(rtl, |el| el.right_0()),
                    )
                    .child(
                        div()
                            .absolute()
                            .top(px(-5.))
                            .left(relative(if rtl { 1. - fraction } else { fraction }))
                            .ml(px(-7.))
                            .size(px(14.))
                            .rounded_full()
                            .bg(rgb(t.primary))
                            .border_2()
                            .border_color(rgb(t.surface)),
                    ),
            )
            .id("reader-seek")
            .role(Role::Slider)
            .aria_label("Page")
            .aria_min_numeric_value(1.)
            .aria_max_numeric_value(total as f64)
            .aria_numeric_value(page as f64)
            .aria_numeric_value_step(1.)
            .aria_orientation(Orientation::Horizontal)
            .track_focus(&self.reader.seek_focus)
            .tab_stop(true)
            .border_2()
            .border_color(rgb(t.surface_1))
            .focus_visible(move |el| el.border_color(rgb(t.focus)))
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
                if e.dragging() && s.reader.seek.is_some() {
                    s.reader.seek = Some(drag(e.position.x));
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |s, e: &MouseUpEvent, _, cx| {
                    if s.reader.seek.take().is_some() {
                        s.goto_page(seek(e.position.x));
                        cx.notify();
                    }
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(move |s, e: &MouseUpEvent, _, cx| {
                    if s.reader.seek.take().is_some() {
                        s.goto_page(release(e.position.x));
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
                s.goto_page(s.page.saturating_add_signed(delta));
                cx.notify();
                cx.stop_propagation();
            }))
            .into_any_element()
    }
    pub(super) fn reader_footer(&self, g: &Gallery, cx: &Context<Self>) -> AnyElement {
        let m = self.mode();
        let t = self.theme();
        let p = self.reader.seek.unwrap_or(self.page);
        let label = if m.pages(p, g.pages, self.lib.reader.first_alone).len() == 2 {
            format!("{p}–{} / {}", p + 1, g.pages)
        } else {
            format!("{p} / {}", g.pages)
        };
        let fit = m.fit(self.lib.fit);
        let mut footer = bar(t)
            .child(self.icon_button(
                cx,
                "reader-left",
                Icon::Left,
                if m.rtl() {
                    "Next · Left"
                } else {
                    "Previous · Left"
                },
                |s, _, _| s.turn(-1),
            ))
            .child(self.icon_button(
                cx,
                "reader-right",
                Icon::Right,
                if m.rtl() {
                    "Previous · Right"
                } else {
                    "Next · Right"
                },
                |s, _, _| s.turn(1),
            ))
            .child(
                div()
                    .font_family(theme::PIXEL)
                    .flex_none()
                    .child(
                        self.button(cx, "reader-jump", ButtonKind::Quiet, label, |s, w, cx| {
                            s.open_panel(Panel::Jump, w, cx)
                        }),
                    ),
            )
            .child(self.seek_bar(g, cx));
        if self.viewport.0 >= 1000. {
            footer = footer
                .child(
                    self.icon_button(cx, "reader-less", Icon::Minus, "Zoom out", |s, _, _| {
                        s.zoom(s.reader.zoom / 1.2)
                    }),
                )
                .child(self.button(
                    cx,
                    "reader-zoom",
                    ButtonKind::Quiet,
                    format!("{:.0}%", self.reader.zoom * 100.),
                    |s, _, _| s.zoom(1.),
                ))
                .child(
                    self.icon_button(cx, "reader-more", Icon::Plus, "Zoom in", |s, _, _| {
                        s.zoom(s.reader.zoom * 1.2)
                    }),
                );
        }
        footer
            .child(self.button(
                cx,
                "reader-spread",
                chosen(m.spread()),
                if m.spread() {
                    "Spread"
                } else if m.continuous() {
                    "Scroll"
                } else {
                    "Single"
                },
                |s, _, _| s.toggle_spread(),
            ))
            .child(self.button(
                cx,
                "reader-rtl",
                chosen(m.rtl()),
                if m.rtl() {
                    "RTL"
                } else if m == ReadingMode::Vertical {
                    "Down"
                } else {
                    "LTR"
                },
                |s, _, _| s.set_mode(s.mode().reverse()),
            ))
            .child(self.button(
                cx,
                "reader-fit",
                ButtonKind::Secondary,
                if fit == ReaderFit::Width {
                    "Fit width"
                } else {
                    "Fit page"
                },
                |s, _, _| s.toggle_fit(),
            ))
            .into_any_element()
    }
    fn jump_controls(&self, g: &Gallery, cx: &Context<Self>) -> Div {
        let t = self.theme();
        let total = g.pages.max(1);
        let current = self.page.clamp(1, total);
        let mut steppers = row().flex_wrap().items_center().gap(px(6.));
        for (id, label, n) in [
            ("first", "First", 1),
            ("minus-ten", "−10", current.saturating_sub(10).max(1)),
            ("minus-one", "−1", current.saturating_sub(1).max(1)),
        ] {
            steppers = steppers.child(self.button(
                cx,
                format!("reader-{id}"),
                ButtonKind::Secondary,
                label,
                move |s, w, cx| {
                    s.close_reader_panel(w, cx);
                    s.goto_page(n);
                },
            ));
        }
        steppers = steppers.child(
            div()
                .font_family(theme::PIXEL)
                .text_size(px(13.))
                .px(px(10.))
                .py(px(5.))
                .rounded(px(6.))
                .bg(rgb(t.surface_2))
                .border_1()
                .border_color(rgb(t.primary))
                .text_color(rgb(t.ink))
                .child(format!("Page {current} / {total}")),
        );
        for (id, label, n) in [
            ("plus-one", "+1", current.saturating_add(1).min(total)),
            ("plus-ten", "+10", current.saturating_add(10).min(total)),
            ("last", "Last", total),
        ] {
            steppers = steppers.child(self.button(
                cx,
                format!("reader-{id}"),
                ButtonKind::Secondary,
                label,
                move |s, w, cx| {
                    s.close_reader_panel(w, cx);
                    s.goto_page(n);
                },
            ));
        }
        let mut percents = row().flex_wrap().gap(px(6.)).child(meta("Chapters", t));
        for pct in [25usize, 50, 75] {
            let n = ((total * pct) / 100).clamp(1, total);
            percents = percents.child(self.button(
                cx,
                format!("jump-pct-{pct}"),
                chosen(n == current),
                format!("{pct}% · p.{n}"),
                move |s, w, cx| {
                    s.close_reader_panel(w, cx);
                    s.goto_page(n);
                },
            ));
        }
        let mut stops = page_stops(current, total);
        if self.mode().rtl() {
            stops.reverse();
        }
        let mut numbered = row().flex_wrap().gap(px(6.));
        for n in stops {
            numbered = numbered.child(self.button(
                cx,
                format!("jump-stop-{n}"),
                chosen(n == current),
                n.to_string(),
                move |s, w, cx| {
                    s.close_reader_panel(w, cx);
                    s.goto_page(n);
                },
            ));
        }
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(steppers)
            .child(percents)
            .child(numbered)
    }
    pub(super) fn reader_panel(&self, g: &Gallery, cx: &Context<Self>) -> AnyElement {
        let t = self.theme();
        let panel = self.reader.panel;
        let (title, content) = match panel {
            Panel::Jump => (
                format!("Go to page · 1–{}", g.pages),
                self.jump_controls(g, cx).into_any_element(),
            ),
            Panel::Strip => ("Pages".into(), self.filmstrip(g, cx)),
            Panel::Guide => return self.guide(cx),
            Panel::Bindings => ("Reader shortcuts".into(), self.binding_controls(cx)),
            Panel::Inspect => return self.inspect_page(g, cx),
            Panel::Tools => (
                format!("Page {}", self.reader.selected),
                self.page_tools(g, cx),
            ),
            Panel::Options => ("Reading options".into(), self.reader_defaults(cx)),
            Panel::Closed => return div().into_any_element(),
        };
        let mut overlay = div()
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .child(div().absolute().inset_0().on_mouse_down(
                MouseButton::Left,
                cx.listener(|s, _, w, cx| {
                    s.close_reader_panel(w, cx);
                }),
            ));
        if self.reader.capture.is_some() {
            overlay = self.side_input(overlay, cx);
        }
        let menu = if self.reader.capture.is_some() {
            self.side_input(div(), cx)
        } else {
            div()
        };
        overlay
            .child(
                menu.id(format!(
                    "reader-menu-{}-{}",
                    panel as u8,
                    self.reader.capture.is_some()
                ))
                .occlude()
                .w(px((self.viewport.0 - 32.).clamp(240., 584.)))
                .max_h(px((self.viewport.1 - 32.).max(160.)))
                .overflow_y_scroll()
                .bg(rgb(t.surface_1))
                .text_color(rgb(t.ink))
                .border_1()
                .border_color(rgb(t.rule))
                .rounded(px(8.))
                .p(px(16.))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(12.))
                        .child(row().justify_between().child(heading(title, 18.)).child(
                            self.icon_button(
                                cx,
                                "reader-close",
                                Icon::Close,
                                "Close · Esc",
                                |s, w, cx| {
                                    s.close_reader_panel(w, cx);
                                },
                            ),
                        ))
                        .when(!self.reader.notice.is_empty(), |el| {
                            el.child(meta(self.reader.notice.clone(), t))
                        })
                        .child(content),
                ),
            )
            .into_any_element()
    }
    pub(in crate::ui) fn reader_defaults(&self, cx: &Context<Self>) -> AnyElement {
        let t = self.theme();
        let o = &self.lib.reader;
        let m = self.mode();
        let mut modes = row().flex_wrap();
        for mode in ReadingMode::ALL {
            modes = modes.child(self.button(
                cx,
                format!("read-mode-{mode:?}"),
                chosen(m == mode),
                mode.label(),
                move |s, _, _| s.set_mode(mode),
            ));
        }
        let mut group = div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(meta(
                if self.portrait() {
                    "Page layout · Portrait"
                } else {
                    "Page layout · Landscape"
                },
                t,
            ))
            .child(modes);
        let mut shape = row().flex_wrap().child(meta("Use layout for", t));
        for (kind, label) in [
            (ReaderShape::Window, "Window shape"),
            (ReaderShape::Portrait, "Portrait"),
            (ReaderShape::Landscape, "Landscape"),
        ] {
            shape = shape.child(self.button(
                cx,
                format!("shape-{kind:?}"),
                chosen(o.shape == kind),
                label,
                move |s, _, _| {
                    s.lib.reader.shape = kind;
                    s.reader.reset_position();
                    s.save();
                },
            ));
        }
        group = group.child(shape);
        if self.page > 0 {
            group = group.child(self.button(
                cx,
                "reader-bindings",
                ButtonKind::Secondary,
                "Keyboard and mouse shortcuts",
                |s, w, cx| s.open_panel(Panel::Bindings, w, cx),
            ));
        }
        let mut toggles = row().flex_wrap();
        let switches: [Switch; 18] = [
            ("per-shape-width", "Separate widths", |o| {
                &mut o.separate_widths
            }),
            ("turn-fade", "Animate turns", |o| &mut o.page_animation),
            ("double-zoom", "Double-click zoom", |o| &mut o.double_zoom),
            ("drag-zoom", "Double-tap and drag zoom", |o| {
                &mut o.drag_zoom
            }),
            ("enlarge", "Enlarge small images", |o| &mut o.auto_enlarge),
            ("suppress", "Ignore taps while scrolling", |o| {
                &mut o.suppress_taps
            }),
            ("bottom-menu", "Both bars at bottom", |o| &mut o.bottom_menu),
            ("invert-wheel", "Reverse wheel", |o| &mut o.invert_wheel),
            ("mouse-side", "Mouse side buttons", |o| &mut o.side_buttons),
            ("letters", "Turn with A and D", |o| &mut o.letter_turns),
            ("auto-next", "Auto-read next book", |o| &mut o.auto_next),
            ("solo", "First page alone", |o| &mut o.first_alone),
            ("auto-webtoon", "Detect webtoons", |o| &mut o.auto_webtoon),
            ("orientation", "Separate portrait layout", |o| {
                &mut o.by_orientation
            }),
            ("immersion", "Hide controls", |o| &mut o.immersive),
            ("position", "Show page number", |o| &mut o.show_position),
            ("awake", "Keep screen awake", |o| &mut o.keep_awake),
            ("auto-scroll", "Auto-scroll instead of turns", |o| {
                &mut o.auto_scroll
            }),
        ];
        let mut current_options = o.clone();
        for (id, label, field) in switches {
            let enabled = *field(&mut current_options);
            toggles = toggles.child(self.button(
                cx,
                format!("reader-{id}"),
                chosen(enabled),
                label,
                move |s, _, _| {
                    if id == "letters"
                        && !enabled
                        && ["a", "d"]
                            .iter()
                            .any(|key| s.lib.reader.command(key).is_some())
                    {
                        s.reader.notice = "Clear A and D in reader shortcuts first.".into();
                        s.status.clone_from(&s.reader.notice);
                        return;
                    }
                    *field(&mut s.lib.reader) = !enabled;
                    if id == "auto-webtoon" {
                        s.reader.webtoon =
                            s.active.as_ref().is_some_and(|g| s.lib.reader.webtoon(g));
                    }
                    s.reader.reset_position();
                    s.save();
                },
            ));
        }
        group = group.child(toggles);
        let mut turns = row().flex_wrap().child(meta("Turn by", t));
        for (kind, label) in [
            (TurnBy::Image, "Image"),
            (TurnBy::Screen, "Screen"),
            (TurnBy::Adaptive, "Adaptive"),
        ] {
            turns = turns.child(self.button(
                cx,
                format!("reader-turn-{kind:?}"),
                chosen(kind == o.turn_by),
                label,
                move |s, _, _| {
                    s.lib.reader.turn_by = kind;
                    s.save();
                },
            ));
        }
        group = group.child(turns);
        let mut settings = row().flex_wrap();
        let cycles: [Cycle; 13] = [
            (
                "edge-width",
                "Gesture edge (px)",
                &[0, 8, 16, 24, 32, 48, 64],
                |o| &mut o.edge_width,
            ),
            (
                "global-width",
                "Global width (%)",
                &[100, 90, 80, 70, 60, 50, 40],
                |o| &mut o.global_width,
            ),
            (
                "online-distance",
                "Online screens",
                &[0, 1, 2, 3, 4, 6, 8, 12, 16],
                |o| &mut o.online_screens,
            ),
            (
                "local-distance",
                "Local screens",
                &[0, 1, 2, 3, 4, 6, 8, 12, 16],
                |o| &mut o.local_screens,
            ),
            (
                "delay",
                "Interval (s)",
                &[1, 2, 3, 5, 10, 15, 30, 60],
                |o| &mut o.seconds,
            ),
            ("light", "Brightness (%)", &[100, 85, 70, 55, 40, 25], |o| {
                &mut o.brightness
            }),
            ("gap", "Gap (px)", &[0, 4, 8, 12, 16, 24, 32], |o| {
                &mut o.space
            }),
            ("tap", "Edge tap (%)", &[0, 20, 25, 33, 40, 45], |o| {
                &mut o.tap_zone
            }),
            (
                "speed",
                "Wheel (%)",
                &[25, 50, 75, 100, 125, 150, 200],
                |o| &mut o.wheel,
            ),
            (
                "portrait",
                "Portrait width (%)",
                &[100, 90, 80, 70, 60, 50, 40],
                |o| &mut o.portrait_width,
            ),
            (
                "landscape",
                "Landscape width (%)",
                &[100, 90, 80, 70, 60, 50, 40],
                |o| &mut o.landscape_width,
            ),
            ("online", "Preload online", &[0, 1, 2, 3, 4], |o| {
                &mut o.preload_online
            }),
            ("offline", "Preload offline", &[0, 1, 2, 3, 4, 6, 8], |o| {
                &mut o.preload_local
            }),
        ];
        for (id, label, values, field) in cycles {
            let value = *field(&mut current_options);
            let next = values
                .iter()
                .position(|v| *v == value)
                .map_or(values[0], |i| values[(i + 1) % values.len()]);
            let current = value.to_string();
            settings = settings.child(self.button(
                cx,
                format!("reader-{id}"),
                ButtonKind::Secondary,
                format!("{label} · {current}"),
                move |s, _, _| {
                    *field(&mut s.lib.reader) = next;
                    s.save();
                },
            ));
        }
        let limit = o.limit.max_kib;
        settings = settings.child(self.button(
            cx,
            "reader-limit",
            ButtonKind::Secondary,
            if limit == 0 {
                "Size limit · Off".to_string()
            } else {
                format!("Limit · {limit} KiB")
            },
            move |s, _, _| {
                s.lib.reader.limit.max_kib = [
                    128, 256, 512, 768, 1024, 1536, 2048, 3072, 5120, 10240, 20480, 30720,
                ]
                .into_iter()
                .find(|n| *n > limit)
                .unwrap_or_default();
                s.save();
            },
        ));
        let mut bars = column().gap(px(4.));
        for (up, text, rule) in [
            (true, "Scroll up · bottom bar", o.scroll_up),
            (false, "Scroll down · bottom bar", o.scroll_down),
        ] {
            let mut line = row().flex_wrap().child(meta(text, t));
            for (kind, label) in [
                (BarRule::Keep, "Unchanged"),
                (BarRule::Show, "Show"),
                (BarRule::Hide, "Hide"),
            ] {
                line = line.child(self.button(
                    cx,
                    format!("reader-scroll-{up}-{kind:?}"),
                    chosen(rule == kind),
                    label,
                    move |s, _, _| {
                        if up {
                            s.lib.reader.scroll_up = kind;
                        } else {
                            s.lib.reader.scroll_down = kind;
                        }
                        s.save();
                    },
                ));
            }
            bars = bars.child(line);
        }
        group
            .child(settings)
            .child(bars)
            .child(self.zone_editor(cx))
            .child(self.enhancement_controls(cx))
            .into_any_element()
    }
}
