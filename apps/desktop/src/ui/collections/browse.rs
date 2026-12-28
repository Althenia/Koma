use super::*;

#[derive(Default)]
pub(super) struct LocalBrowser {
    pub(super) selected: Option<String>,
    pub(super) groups: Vec<LocalGroup>,
    scroll: UniformListScrollHandle,
    previous: usize,
}

impl Shelf {
    pub(super) fn browsing_groups(&self) -> bool {
        self.local
            .as_ref()
            .is_some_and(|browser| browser.selected.is_none())
    }
    fn history_page(&mut self, index: usize) {
        self.reset();
        self.history.page = index;
    }
}

impl Desk {
    pub(super) fn shelf_back(&mut self, w: &mut Window, c: &mut Context<Self>) -> bool {
        let shelf = &mut self.shelves[self.tab];
        if let Some(mut browser) = shelf.local.take() {
            shelf.reset();
            if browser.selected.take().is_some() {
                shelf.local = Some(browser);
            } else {
                shelf.anchor = Some(browser.previous);
            }
        } else if shelf.from_home {
            if self.history_tabs.last() == Some(&0) {
                self.history_tabs.pop();
            }
            self.navigate(0);
            self.history_tabs.pop();
        } else {
            return false;
        }
        self.focus.focus(w, c);
        true
    }

    pub(super) fn browse_controls(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let shelf = &self.shelves[self.tab];
        let mut controls = row().w_full().flex_shrink_0().gap_1();
        if shelf.local.is_some() || shelf.from_home {
            controls = controls.child(self.icon_button(
                cx,
                "shelf-back",
                Icon::Back,
                "Back · Alt+Left",
                |s, w, c| {
                    s.shelf_back(w, c);
                },
            ));
        }
        if self.tab == 2 {
            if let Some(browser) = &shelf.local {
                if let Some(group) = &browser.selected {
                    controls = controls.child(title(group_label(group).to_owned()).truncate());
                } else {
                    controls = controls.child(title("Local groups")).child(div().flex_1());
                    for (index, (order, label)) in [
                        (LocalOrder::Recent, "Recent"),
                        (LocalOrder::Name, "A–Z"),
                        (LocalOrder::MostBooks, "Most books"),
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        controls = controls.child(self.button(
                            cx,
                            format!("group-order-{index}"),
                            if order == self.lib.shelf_options.local_order {
                                Selected
                            } else {
                                Quiet
                            },
                            label,
                            move |s, _, _| {
                                s.lib.shelf_options.local_order = order;
                                s.shelves[2].dirty = true;
                                if let Some(local) = &s.shelves[2].local {
                                    local.scroll.scroll_to_item_strict(0, ScrollStrategy::Top);
                                }
                                s.save();
                            },
                        ));
                    }
                }
            } else if shelf.has_local {
                controls = controls.child(self.button(
                    cx,
                    "browse-local",
                    Secondary,
                    "Local groups",
                    |s, w, c| {
                        let shelf = &mut s.shelves[2];
                        shelf.local = Some(LocalBrowser {
                            previous: shelf.current_item(),
                            ..Default::default()
                        });
                        shelf.dirty = true;
                        s.focus.focus(w, c);
                    },
                ));
            } else if !shelf.from_home {
                return None;
            }
        } else if self.tab == 4 && !self.lib.history.is_empty() {
            let page = shelf.history.page;
            let pages = shelf.history.pages;
            if pages > 1 {
                if page > 0 {
                    controls = controls.child(self.icon_button(
                        cx,
                        "history-previous",
                        Icon::Left,
                        "Previous history page",
                        move |s, _, _| s.shelves[4].history_page(page - 1),
                    ));
                }
                controls = controls.child(folio_num(format!("{} / {pages}", page + 1), 13.));
                if page + 1 < pages {
                    controls = controls.child(self.icon_button(
                        cx,
                        "history-next",
                        Icon::Right,
                        "Next history page",
                        move |s, _, _| s.shelves[4].history_page(page + 1),
                    ));
                }
            }
            if shelf.history.unavailable > 0 {
                controls = controls.child(self.button(
                    cx,
                    "history-retry",
                    Secondary,
                    format!("{} missing · Retry", shelf.history.unavailable),
                    |s, _, _| s.shelves[4].dirty = true,
                ));
            }
            controls = controls.child(div().flex_1()).child(self.button(
                cx,
                "history-clear",
                Quiet,
                "Clear history",
                |s, w, c| s.show_shelf_overlay(None, w, c),
            ));
        } else if !shelf.from_home {
            return None;
        }
        Some(controls.into_any_element())
    }

    pub(super) fn group_rows(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let browser = self.shelves[self.tab].local.as_ref()?;
        if browser.selected.is_some() {
            return None;
        }
        if browser.groups.is_empty() {
            return Some(
                meta(
                    "No matching local groups. Clear filters or go Back.",
                    self.theme(),
                )
                .into_any_element(),
            );
        }
        Some(
            uniform_list(
                "local-groups",
                browser.groups.len(),
                cx.processor(|s, range: std::ops::Range<usize>, _, c| {
                    let Some(local) = s.shelves[2].local.as_ref() else {
                        return Vec::new();
                    };
                    range
                        .filter_map(|i| {
                            let group = local.groups.get(i)?;
                            let name = group.name.clone();
                            let label = group_label(&name).to_string();
                            let t = s.theme();
                            Some(
                                s.trigger(
                                    format!("local-group-{name}"),
                                    label.clone(),
                                    c,
                                    move |s, w, c| {
                                        let shelf = &mut s.shelves[2];
                                        if let Some(local) = &mut shelf.local {
                                            local.selected = Some(name.clone());
                                        }
                                        shelf.reset();
                                        s.focus.focus(w, c);
                                    },
                                )
                                .h(px(48.))
                                .w_full()
                                .flex()
                                .items_center()
                                .gap_2()
                                .px(px(10.))
                                .rounded(px(6.))
                                .hover(move |d| d.bg(rgb(t.surface_2)))
                                .child(title(label).truncate().flex_1())
                                .child(
                                    folio_num(group.count.to_string(), 13.)
                                        .text_color(rgb(t.muted)),
                                )
                                .child(Icon::Right.draw(16., t.muted)),
                            )
                        })
                        .collect::<Vec<_>>()
                }),
            )
            .on_scroll(self.shelf_scroll(browser.scroll.0.borrow().base_handle.clone(), cx))
            .track_scroll(&browser.scroll)
            .min_h_0()
            .w_full()
            .flex_1()
            .into_any_element(),
        )
    }

    pub(super) fn return_top(&mut self) {
        let dashboard = self.dashboard();
        let shelf = &mut self.shelves[self.tab];
        shelf.direction = None;
        if dashboard {
            shelf.home.set_offset(Point::default());
        } else if shelf.browsing_groups() {
            if let Some(browser) = &shelf.local {
                browser.scroll.scroll_to_item_strict(0, ScrollStrategy::Top);
            }
        } else if self.tab == 4 && shelf.history.page > 0 {
            shelf.history_page(0);
        } else {
            shelf.jump(0);
        }
    }
}

fn group_label(name: &str) -> &str {
    if name.is_empty() { "Ungrouped" } else { name }
}
