use super::*;

const SORT: &str = "wall-sort";
const VIEW: &str = "wall-view";
const FOLDER_SORT: &str = "folder-sort";
const DENSITIES: [Density; 3] = [Density::Small, Density::Medium, Density::Large];

impl Desk {
    pub(super) fn below(
        &self,
        word: AnyElement,
        open: bool,
        width: f32,
        panel: impl FnOnce() -> AnyElement,
    ) -> AnyElement {
        div()
            .relative()
            .child(word)
            .when(open, |d| {
                d.child(
                    deferred(
                        self.popover(Some(width), panel())
                            .absolute()
                            .top(px(38.))
                            .right_0(),
                    )
                    .with_priority(1),
                )
            })
            .into_any_element()
    }

    pub(in crate::ui) fn wall_controls(&self, cx: &Context<Self>) -> Vec<AnyElement> {
        vec![self.sort_control(cx), self.view_control(cx)]
    }

    fn sort_control(&self, cx: &Context<Self>) -> AnyElement {
        let open = self.layer_open(SORT);
        let order = self.shelf_order();
        let word = self.drop_word(cx, SORT, order.label(), open, |s, w, c| {
            s.toggle_layer(SORT, w, c)
        });
        self.below(word, open, 220., || {
            let items = SortOrder::ALL
                .map(|choice| {
                    MenuItem::new(
                        format!("sort-{choice:?}"),
                        choice.label(),
                        move |s, _, _| s.sort_shelf(choice),
                    )
                    .on(choice == order)
                })
                .into();
            self.menu(cx, "sort-choices", items)
        })
    }

    fn sort_shelf(&mut self, order: SortOrder) {
        let site = self.place().site().is_some();
        let kept = if site {
            &mut self.lib.shelf_options.site_order
        } else {
            &mut self.lib.sort
        };
        if *kept != order {
            *kept = order;
            self.shelves[self.tab].reset();
            self.save();
        }
    }

    pub(super) fn folder_sort(&self, cx: &Context<Self>) -> AnyElement {
        let open = self.layer_open(FOLDER_SORT);
        let order = self.lib.shelf_options.local_order;
        let word = self.drop_word(cx, FOLDER_SORT, order.label(), open, |s, w, c| {
            s.toggle_layer(FOLDER_SORT, w, c)
        });
        self.below(word, open, 220., || {
            let items = LocalOrder::ALL
                .map(|choice| {
                    MenuItem::new(
                        format!("folder-sort-{choice:?}"),
                        choice.label(),
                        move |s, _, _| {
                            s.lib.shelf_options.local_order = choice;
                            s.shelves[FOLDERS].reset();
                            s.save();
                        },
                    )
                    .on(choice == order)
                })
                .into();
            self.menu(cx, "folder-sort-choices", items)
        })
    }

    pub(super) fn view_control(&self, cx: &Context<Self>) -> AnyElement {
        let open = self.layer_open(VIEW);
        let mode = self.lib.view_mode(self.tab);
        let word = self.drop_word(cx, VIEW, mode.label(), open, |s, w, c| {
            s.toggle_layer(VIEW, w, c)
        });
        self.below(word, open, 400., || self.view_panel(mode, cx))
    }

    fn view_row(&self, label: &'static str, control: AnyElement) -> Div {
        let t = self.theme();
        div()
            .flex()
            .items_center()
            .min_h(px(66.))
            .gap(px(16.))
            .border_b_1()
            .border_color(rgb(t.rule))
            .child(title(label).flex_1().min_w_0())
            .child(div().flex_shrink_0().child(control))
    }

    fn view_panel(&self, mode: Layout, cx: &Context<Self>) -> AnyElement {
        let t = self.theme();
        let mut choices = column().id("view-choices").role(Role::RadioGroup);
        for layout in Layout::ALL {
            let on = layout == mode;
            choices = choices.child(
                self.labeled_trigger(
                    format!("view-{layout:?}"),
                    layout.label(),
                    false,
                    cx,
                    move |s, _, _| s.set_layout(layout),
                )
                .role(Role::RadioButton)
                .aria_toggled(if on { Toggled::True } else { Toggled::False })
                .flex()
                .items_center()
                .h(px(54.))
                .px(px(16.))
                .gap(px(12.))
                .when(on, |d| d.bg(rgb(t.selected)))
                .when(!on, |d| d.hover(move |h| h.bg(rgb(t.hover))))
                .child(
                    div()
                        .w(px(16.))
                        .flex_shrink_0()
                        .when(on, |d| d.child(Icon::Check.draw(16., t.ink))),
                )
                .child(
                    column()
                        .flex_1()
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(self.tr(layout.label())),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_color(rgb(t.second))
                                .child(self.tr(layout.hint())),
                        ),
                ),
            );
        }
        let sizes = ["S", "M", "L"].map(SharedString::from);
        let size = DENSITIES
            .iter()
            .position(|density| *density == self.lib.density)
            .unwrap_or(1);
        let list = matches!(mode, Layout::List | Layout::Detailed);
        let columns = self.lib.shelf_options.waterfall_columns;
        let mut rows = column()
            .px(px(18.))
            .when(!list, |d| {
                d.child(self.view_row(
                    "Cover size",
                    self.segmented(cx, "cover-size", &sizes, size, |s, index, _, _| {
                        s.lib.density = DENSITIES[index];
                        s.save();
                    }),
                ))
            })
            .when(mode == Layout::Waterfall, |d| {
                d.child(self.view_row(
                    "Columns",
                    self.sized_stepper(
                        cx,
                        "waterfall-columns",
                        if columns == 0 {
                            self.tr("Automatic").to_owned()
                        } else {
                            columns.to_string()
                        },
                        108.,
                        |s, delta, _, _| {
                            let columns = &mut s.lib.shelf_options.waterfall_columns;
                            *columns = columns.saturating_add_signed(delta as isize).min(12);
                            s.save();
                        },
                    ),
                ))
            })
            .child(self.view_row(
                "Titles",
                self.switch(
                    cx,
                    "show-titles",
                    "Titles",
                    !self.lib.hide_titles,
                    |s, _, _| {
                        s.lib.hide_titles = !s.lib.hide_titles;
                        s.save();
                    },
                ),
            ));
        if !list {
            rows = rows.child(self.view_row(
                "Tags",
                self.switch(
                    cx,
                    "show-tags",
                    "Tags",
                    self.lib.card_tags != CardTags::None,
                    |s, _, _| {
                        s.lib.card_tags = if s.lib.card_tags == CardTags::None {
                            CardTags::OneLine
                        } else {
                            CardTags::None
                        };
                        s.save();
                    },
                ),
            ));
        } else {
            rows = rows.child(self.view_row(
                "Cover on the right",
                self.switch(
                    cx,
                    "cover-right",
                    "Cover on the right",
                    self.lib.right_cover,
                    |s, _, _| {
                        s.lib.right_cover = !s.lib.right_cover;
                        s.save();
                    },
                ),
            ));
        }
        rows = rows.child(self.view_row(
            "Whole cover, not cropped",
            self.switch(
                cx,
                "whole-covers",
                "Whole cover, not cropped",
                self.lib.whole_covers,
                |s, _, _| {
                    s.lib.whole_covers = !s.lib.whole_covers;
                    s.save();
                },
            ),
        ));
        let own = self.lib.layouts.contains_key(&self.tab);
        let usual = self.lib.layout == mode;
        let plain = self.lib.layouts.is_empty()
            && self.lib.layout == Layout::default()
            && self.lib.density == Density::default()
            && columns == 0;
        let choice = |button: AnyElement| div().px(px(18.)).pt(px(10.)).child(button);
        let differs = self
            .lib
            .layouts
            .values()
            .chain([&self.lib.layout])
            .any(|layout| *layout != mode);
        column()
            .id("view-panel")
            .max_h(px((self.viewport.1 - 120.).max(200.)))
            .overflow_y_scroll()
            .pt(px(10.))
            .pb(px(16.))
            .child(choices)
            .child(div().h(px(1.)).my(px(6.)).flex_shrink_0().bg(rgb(t.rule)))
            .child(rows)
            .when(differs, |d| {
                d.child(choice(self.button(
                    cx,
                    "view-everywhere",
                    Quiet,
                    "Use this view on every page",
                    move |s, _, _| {
                        s.lib.layout = mode;
                        s.lib.layouts.clear();
                        s.save();
                    },
                )))
            })
            .when(!usual, |d| {
                d.child(choice(self.button(
                    cx,
                    "view-usual",
                    Quiet,
                    "Make this the usual view",
                    move |s, _, _| {
                        s.lib.layout = mode;
                        s.lib.layouts.remove(&s.tab);
                        s.save();
                    },
                )))
            })
            .when(own, |d| {
                d.child(choice(self.button(
                    cx,
                    "view-inherit",
                    Quiet,
                    "Use the usual view here",
                    |s, _, _| {
                        s.lib.layouts.remove(&s.tab);
                        s.save();
                    },
                )))
            })
            .when(!plain, |d| {
                d.child(choice(self.button(
                    cx,
                    "view-reset",
                    Quiet,
                    "Reset all views",
                    |s, _, _| {
                        s.lib.layouts.clear();
                        s.lib.layout = Layout::default();
                        s.lib.density = Density::default();
                        s.lib.shelf_options.waterfall_columns = 0;
                        s.save();
                    },
                )))
            })
            .into_any_element()
    }
}
