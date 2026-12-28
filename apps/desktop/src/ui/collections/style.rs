use super::*;

impl Desk {
    pub(super) fn shelf_layout(&self) -> Layout {
        if self.search_tools == discover::Tools::View
            && let Some(mode) = self.shelves[self.tab].preview
        {
            return mode;
        }
        self.lib.view_mode(self.tab)
    }

    pub(super) fn style_picker(&self, cx: &Context<Self>) -> Div {
        let t = self.theme();
        let mode = self.shelf_layout();
        let mut previews = row().flex_wrap();
        for layout in Layout::ALL {
            let active = mode == layout;
            previews = previews.child(
                self.trigger(
                    format!("preview-{layout:?}"),
                    layout.label(),
                    cx,
                    move |s, _, _| {
                        s.shelves[s.tab].preview = Some(layout);
                    },
                )
                .flex()
                .flex_col()
                .gap_1()
                .items_center()
                .px(px(10.))
                .py(px(8.))
                .rounded(px(6.))
                .bg(rgb(if active { t.selection } else { t.surface_1 }))
                .border_1()
                .border_color(rgb(if active { t.focus } else { t.rule }))
                .focus_visible(move |s| s.border_2().border_color(rgb(t.focus)))
                .aria_selected(active)
                .hover(move |h| h.bg(rgb(t.surface_2)))
                .child(shell::layout_icon(layout).draw(22., if active { t.primary } else { t.ink }))
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(rgb(t.ink))
                        .child(self.tr(layout.label())),
                ),
            );
        }
        let apply = row()
            .flex_wrap()
            .child(self.button(
                cx,
                "style-page",
                Primary,
                "Use on this page",
                move |s, _, _| s.set_layout(mode),
            ))
            .child(self.button(
                cx,
                "style-default",
                Secondary,
                "Set default",
                move |s, _, _| {
                    s.lib.layout = mode;
                    s.lib.layouts.remove(&s.tab);
                    s.search_tools = discover::Tools::Closed;
                    s.save();
                },
            ))
            .child(self.button(
                cx,
                "style-inherit",
                Quiet,
                format!("Automatic · {}", self.lib.layout.label()),
                |s, _, _| {
                    s.lib.layouts.remove(&s.tab);
                    s.search_tools = discover::Tools::Closed;
                    s.save();
                },
            ))
            .child(
                self.button(cx, "style-reset", Quiet, "Reset all styles", |s, _, _| {
                    s.lib.layouts.clear();
                    s.lib.layout = Layout::default();
                    s.lib.density = Density::default();
                    s.lib.shelf_options.waterfall_columns = 0;
                    s.search_tools = discover::Tools::Closed;
                    s.save();
                }),
            );
        let options = &self.lib.shelf_options;
        let n = options.waterfall_columns;
        let columns = row()
            .flex_wrap()
            .child(meta(
                if n == 0 {
                    "Waterfall · Automatic".into()
                } else {
                    format!("Waterfall · {n} columns")
                },
                self.theme(),
            ))
            .when(n > 0, |d| {
                d.child(self.icon_button(
                    cx,
                    "waterfall-less",
                    Icon::Minus,
                    "Fewer columns",
                    |s, _, _| {
                        s.lib.shelf_options.waterfall_columns =
                            s.lib.shelf_options.waterfall_columns.saturating_sub(1);
                        s.save();
                    },
                ))
            })
            .when(n < 12, |d| {
                d.child(self.icon_button(
                    cx,
                    "waterfall-more",
                    Icon::Plus,
                    "More columns",
                    |s, _, _| {
                        s.lib.shelf_options.waterfall_columns += 1;
                        s.save();
                    },
                ))
            })
            .when(n > 0, |d| {
                d.child(
                    self.button(cx, "waterfall-auto", Quiet, "Automatic", |s, _, _| {
                        s.lib.shelf_options.waterfall_columns = 0;
                        s.save();
                    }),
                )
            });
        let switches = row()
            .flex_wrap()
            .child(self.button(
                cx,
                "toggle-top",
                if options.return_top {
                    Selected
                } else {
                    Secondary
                },
                "Show return to top",
                |s, _, _| {
                    s.lib.shelf_options.return_top = !s.lib.shelf_options.return_top;
                    s.save();
                },
            ))
            .child(self.button(
                cx,
                "toggle-prefetch",
                if options.prefetch {
                    Selected
                } else {
                    Secondary
                },
                "Prefetch nearby covers",
                |s, _, _| {
                    s.lib.shelf_options.prefetch = !s.lib.shelf_options.prefetch;
                    s.save();
                },
            ));
        let mut navigation = row()
            .flex_wrap()
            .child(meta("Bottom navigation", self.theme()));
        for (mode, label) in [
            (ShelfBar::Off, "Off"),
            (ShelfBar::Always, "Always show"),
            (ShelfBar::HideDown, "Hide scrolling down"),
            (ShelfBar::HideUp, "Hide scrolling up"),
        ] {
            navigation = navigation.child(self.button(
                cx,
                format!("shelf-bar-{mode:?}"),
                if options.bar == mode { Selected } else { Quiet },
                label,
                move |s, _, _| {
                    s.lib.shelf_options.bar = mode;
                    for shelf in &mut s.shelves {
                        shelf.direction = None;
                    }
                    s.save();
                },
            ));
        }
        let mut split = row().flex_wrap().child(self.button(
            cx,
            "aspect",
            if options.follow_aspect {
                Selected
            } else {
                Secondary
            },
            "Follow window shape",
            |s, _, _| {
                s.lib.shelf_options.follow_aspect = !s.lib.shelf_options.follow_aspect;
                s.save();
            },
        ));
        for (id, label, enabled, target) in [
            ("split", "Split details", options.split, None),
            (
                "split-tall",
                "Tall · Split",
                options.tall_split,
                Some(false),
            ),
            ("split-wide", "Wide · Split", options.wide_split, Some(true)),
        ] {
            if target.is_some() == options.follow_aspect {
                split = split.child(self.button(
                    cx,
                    id,
                    if enabled { Selected } else { Secondary },
                    label,
                    move |s, _, _| {
                        let options = &mut s.lib.shelf_options;
                        match target {
                            None => options.split = !enabled,
                            Some(true) => options.wide_split = !enabled,
                            Some(false) => options.tall_split = !enabled,
                        }
                        s.save();
                    },
                ));
            }
        }
        let hint = "Split shows the shelf beside details when both panes fit. Drag the divider or use ← →.";
        column()
            .gap_2()
            .child(heading("Preview", 18.))
            .child(previews)
            .child(apply)
            .child(columns)
            .child(switches)
            .child(navigation)
            .child(split)
            .child(meta(hint, self.theme()))
    }

    fn finish_resize(&mut self, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.shelves[self.tab].drag.take().is_some() {
            self.save();
            cx.notify();
        }
    }

    fn left_pane(&self) -> Option<f32> {
        self.lib
            .shelf_options
            .split_width(self.available, self.viewport.0 >= self.viewport.1)
    }

    pub(in crate::ui) fn split_collection(&self) -> bool {
        !matches!(self.tab, 3 | 7)
            && self.left_pane().is_some()
            && !(self.tab == 0 && self.lib.entries.is_empty())
    }

    pub(in crate::ui) fn render_split(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(width) = self.left_pane() else {
            return self.render_detail(w, cx);
        };
        let total = self.available;
        self.available = width;
        let shelf = self.render_collection(w, cx);
        self.available = total - width - 32.;
        let detail = self.render_detail(w, cx);
        self.available = total;
        let t = self.theme();
        let fraction = width / (total - 32.);
        let divider = div()
            .id("split-divider")
            .role(Role::Slider)
            .aria_label("Shelf width")
            .aria_numeric_value((fraction * 100.).round() as f64)
            .aria_min_numeric_value(25.)
            .aria_max_numeric_value(75.)
            .aria_orientation(Orientation::Horizontal)
            .focusable()
            .tab_stop(true)
            .flex()
            .justify_center()
            .items_center()
            .w(px(32.))
            .h_full()
            .flex_shrink_0()
            .cursor_col_resize()
            .border_2()
            .border_color(transparent_black())
            .focus_visible(move |d| d.border_color(rgb(t.focus)))
            .hover(move |d| d.bg(rgb(t.surface_2)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |s, e: &MouseDownEvent, _, c| {
                    s.shelves[s.tab].drag = Some(f32::from(e.position.x) - width);
                    c.stop_propagation();
                }),
            )
            .on_key_down(cx.listener(move |s, e: &KeyDownEvent, _, c| {
                let delta = match e.keystroke.key.as_str() {
                    "left" => -5.,
                    "right" => 5.,
                    _ => return,
                };
                s.lib.shelf_options.split_percent =
                    (fraction * 100. + delta).round().clamp(25., 75.) as u8;
                s.save();
                c.stop_propagation();
                c.notify();
            }))
            .child(div().w(px(3.)).h(px(44.)).rounded_full().bg(rgb(t.rule)));
        row()
            .size_full()
            .gap_0()
            .on_mouse_move(cx.listener(move |s, e: &MouseMoveEvent, _, c| {
                if let Some(origin) = s.shelves[s.tab].drag
                    && e.dragging()
                {
                    let ratio = (f32::from(e.position.x) - origin) / (total - 32.);
                    s.lib.shelf_options.split_percent =
                        (ratio * 100.).round().clamp(25., 75.) as u8;
                    c.notify();
                }
            }))
            .capture_any_mouse_up(cx.listener(Self::finish_resize))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::finish_resize))
            .child(
                column()
                    .w(px(width))
                    .flex_shrink_0()
                    .h_full()
                    .overflow_hidden()
                    .child(shelf),
            )
            .child(divider)
            .child(column().flex_1().h_full().overflow_hidden().child(detail))
            .into_any_element()
    }
}
