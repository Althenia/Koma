use super::*;
use crate::ui::shell::SAVED;
use ButtonKind::*;

pub(super) struct Form {
    name: Entity<input::TextInput>,
    pub(super) open: bool,
    edit: Option<String>,
    tab: bool,
    icon: QuickIcon,
    error: &'static str,
    more: Option<String>,
    removing: Option<String>,
    cleared: Option<Vec<Query>>,
}

impl Form {
    pub(super) fn new(cx: &mut App) -> Self {
        Self {
            name: input::inline(cx, "Name of this search"),
            open: false,
            edit: None,
            tab: false,
            icon: QuickIcon::Search,
            error: "",
            more: None,
            removing: None,
            cleared: None,
        }
    }
}

fn quick_icon(icon: QuickIcon) -> Icon {
    match icon {
        QuickIcon::Search => Icon::Search,
        QuickIcon::Star => Icon::Star,
        QuickIcon::Book => Icon::Read,
        QuickIcon::Heart => Icon::Heart,
    }
}

impl Desk {
    pub(super) fn recent_searches(&self, site: Option<Site>) -> Vec<Query> {
        self.lib
            .search_history
            .iter()
            .filter(|query| query.source.is_none_or(|only| Some(only) == site))
            .cloned()
            .collect()
    }

    pub(super) fn recent_row(
        &self,
        id: impl Into<SharedString>,
        query: Query,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = self.theme();
        let id: SharedString = id.into();
        let label = self.history_label(&query);
        let gone = query.clone();
        div()
            .flex()
            .items_center()
            .h(px(38.))
            .px(px(18.))
            .gap(px(12.))
            .hover(move |d| d.bg(rgb(t.selected)))
            .child(
                self.text_trigger(cx, id.clone(), label.clone(), move |s, w, c| {
                    let site = query.source.or(s.place().site()).unwrap_or(Site::Ex);
                    let search = Search {
                        query: query.clone(),
                        ..Search::new(site)
                    };
                    s.layer = None;
                    s.run_search(site, search, w, c);
                })
                .flex_1()
                .min_w_0()
                .gap(px(12.))
                .child(Icon::Clock.draw(15., t.third))
                .child(div().min_w_0().truncate().child(label)),
            )
            .child(self.icon_button(
                cx,
                format!("{id}-remove"),
                Icon::Close,
                "Remove from recent searches",
                move |s, _, _| {
                    s.lib.search_history.retain(|query| *query != gone);
                    s.save();
                },
            ))
            .into_any_element()
    }

    pub(super) fn save_row(&self, site: Site, cx: &Context<Self>) -> Vec<AnyElement> {
        let t = self.theme();
        let open = self.layer_open(SAVED);
        let save = self
            .text_trigger(cx, "save-search", "Save this search", move |s, w, c| {
                s.start_form(site, None, w, c)
            })
            .hover(move |d| d.text_color(rgb(t.ink)))
            .child(self.tr("Save this search"));
        let saved = self.drop_word(cx, "saved-searches", "Saved", open, |s, w, c| {
            s.sites.form.open = false;
            s.toggle_layer(SAVED, w, c)
        });
        if self.narrow() {
            vec![saved]
        } else {
            vec![save.into_any_element(), saved]
        }
    }

    fn start_form(
        &mut self,
        site: Site,
        edit: Option<&QuickSearch>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.catalog.list_mut(site).search.query = self.query.clone();
        let name = match edit {
            Some(item) => item.name.clone(),
            None => self.search_sentence(site),
        };
        let form = &mut self.sites.form;
        form.open = true;
        form.edit = edit.map(|item| item.name.clone());
        form.tab = edit.is_some_and(|item| item.tab);
        form.icon = edit.map_or(QuickIcon::Search, |item| item.icon);
        form.error = "";
        form.more = None;
        form.name.update(cx, |field, c| field.set(&name, w, c));
        form.name.focus_handle(cx).focus(w, cx);
        if !self.layer_open(SAVED) {
            self.toggle_layer(SAVED, w, cx);
        }
    }

    fn save_search(&mut self, site: Site, w: &mut Window, cx: &mut Context<Self>) {
        let name = self.sites.form.name.read(cx).content.trim().to_owned();
        let search = self.search_of(site).clone();
        let feed = match search.feed {
            Feed::Newest => QuickFeed::Newest,
            Feed::Watched => QuickFeed::Watched,
            Feed::Favorites => QuickFeed::Favorites,
            _ => {
                self.sites.form.error = "Only Newest, Watched tags and My favorites can be saved.";
                return;
            }
        };
        let index = self
            .sites
            .form
            .edit
            .as_ref()
            .and_then(|old| self.lib.quick_searches.iter().position(|q| q.name == *old));
        let item = QuickSearch {
            name: name.clone(),
            query: Query {
                source: Some(site),
                ..search.query
            },
            feed,
            filters: search.filters,
            tab: self.sites.form.tab,
            icon: self.sites.form.icon,
            seen: newest_id(self.catalog.items(site)),
        };
        if let Err(error) = self.lib.store_quick(index, item) {
            self.sites.form.error = error;
            return;
        }
        if let Some(old) = self.sites.form.edit.take() {
            self.sites.parked.remove(&old);
            self.sites.news.remove(&old);
        }
        self.sites.form.open = false;
        self.sites.opened.insert(site, name);
        self.save();
        self.close_layer(w, cx);
    }

    pub(in crate::ui) fn open_saved_search(
        &mut self,
        name: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(item) = self
            .lib
            .quick_searches
            .iter()
            .find(|item| item.name == name)
            .cloned()
        else {
            return;
        };
        if item.filters.scope == SearchScope::Notes || !item.query.public_terms() {
            self.status = "This saved search looks in private notes and cannot run.".into();
            return;
        }
        self.layer = None;
        let site = item.query.source.unwrap_or(Site::Ex);
        self.park(site);
        let fresh = self.saved_news(name).is_none();
        if let Some(parked) = self.sites.parked.remove(name).filter(|_| fresh) {
            self.stop_shown(site);
            self.navigate(site_tab(site), cx);
            self.sites.directory.open = false;
            self.catalog.resume(site, parked.list);
            let query = self.search_of(site).query.clone();
            self.restore_query(query, w, cx);
            self.show_page_at(site, parked.scroll);
        } else {
            let search = Search {
                filters: item.effective_filters(),
                query: item.query,
                feed: quick_feed(item.feed),
            };
            self.run_search(site, search, w, cx);
        }
        self.sites.opened.insert(site, name.to_owned());
        self.focus.focus(w, cx);
    }

    fn move_saved(&mut self, name: &str, up: bool) {
        let list = &mut self.lib.quick_searches;
        if let Some(at) = list.iter().position(|item| item.name == name)
            && let Some(to) = at.checked_add_signed(if up { -1 } else { 1 })
            && to < list.len()
        {
            list.swap(at, to);
            self.save();
        }
    }

    fn remove_saved(&mut self, name: &str) {
        self.lib.quick_searches.retain(|item| item.name != name);
        self.sites.parked.remove(name);
        self.sites.news.remove(name);
        self.sites.opened.retain(|_, open| open != name);
        self.sites.form.removing = None;
        self.sites.form.more = None;
        self.save();
    }

    fn saved_row(&self, item: &QuickSearch, cx: &Context<Self>) -> AnyElement {
        let t = self.theme();
        let name = item.name.clone();
        let site = item.query.source.unwrap_or(Site::Ex);
        let search = Search {
            query: item.query.clone(),
            feed: quick_feed(item.feed),
            filters: item.effective_filters(),
        };
        let text = format!("{}, {}", site.name(), self.sentence(&search));
        let on = self.sites.opened.values().any(|open| *open == name);
        let news = self
            .saved_news(&name)
            .map(|news| self.tr("{n} new").replace("{n}", &news.count.to_string()));
        let more = self.sites.form.more.as_ref() == Some(&name);
        let (open, key) = (name.clone(), name.clone());
        let line = div()
            .flex()
            .items_center()
            .h(px(58.))
            .px(px(18.))
            .gap(px(12.))
            .when(on, |d| d.bg(rgb(t.selected)))
            .hover(move |d| d.bg(rgb(t.selected)))
            .child(
                self.text_trigger(cx, format!("saved-{name}"), name.clone(), move |s, w, c| {
                    s.open_saved_search(&open, w, c)
                })
                .flex_1()
                .min_w_0()
                .gap(px(12.))
                .when(item.tab, |d| {
                    d.child(quick_icon(item.icon).draw(16., t.second))
                })
                .child(
                    column()
                        .flex_1()
                        .child(
                            div()
                                .truncate()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(name.clone()),
                        )
                        .child(div().truncate().text_color(rgb(t.second)).child(text)),
                )
                .children(
                    news.map(|news| div().flex_shrink_0().text_color(rgb(t.accent)).child(news)),
                ),
            )
            .child(self.icon_button(
                cx,
                format!("saved-more-{name}"),
                Icon::More,
                format!("{} {name}", self.tr("Change")),
                move |s, _, _| {
                    let form = &mut s.sites.form;
                    form.removing = None;
                    form.more = (!more).then(|| key.clone());
                },
            ));
        let actions = more.then(|| {
            let removing = self.sites.form.removing.as_ref() == Some(&name);
            let (up, down, gone, edit) = (name.clone(), name.clone(), name.clone(), item.clone());
            div()
                .flex()
                .flex_wrap()
                .px(px(18.))
                .pb(px(6.))
                .gap_x(px(24.))
                .child(self.button(
                    cx,
                    format!("saved-edit-{name}"),
                    Quiet,
                    "Edit",
                    move |s, w, c| {
                        s.open_saved_search(&edit.name, w, c);
                        s.start_form(site, Some(&edit), w, c);
                    },
                ))
                .child(self.button(
                    cx,
                    format!("saved-up-{name}"),
                    Quiet,
                    "Move up",
                    move |s, _, _| s.move_saved(&up, true),
                ))
                .child(self.button(
                    cx,
                    format!("saved-down-{name}"),
                    Quiet,
                    "Move down",
                    move |s, _, _| s.move_saved(&down, false),
                ))
                .child(self.button(
                    cx,
                    format!("saved-remove-{name}"),
                    if removing { Danger } else { Quiet },
                    if removing {
                        "Remove for good"
                    } else {
                        "Remove"
                    },
                    move |s, _, _| {
                        if removing {
                            s.remove_saved(&gone);
                        } else {
                            s.sites.form.removing = Some(gone.clone());
                        }
                    },
                ))
        });
        column().child(line).children(actions).into_any_element()
    }

    fn form_panel(&self, site: Site, cx: &Context<Self>) -> Div {
        let t = self.theme();
        let form = &self.sites.form;
        let label = if form.edit.is_some() {
            "Update this search"
        } else {
            "Save this search"
        };
        let icons = [
            (QuickIcon::Search, "Search"),
            (QuickIcon::Star, "Star"),
            (QuickIcon::Book, "Book"),
            (QuickIcon::Heart, "Heart"),
        ];
        column()
            .px(px(18.))
            .pb(px(14.))
            .gap(px(10.))
            .on_key_down(cx.listener(move |s, e: &KeyDownEvent, w, c| {
                if e.keystroke.key == "enter"
                    && s.sites.form.name.focus_handle(c).is_focused(w)
                    && !s.sites.form.name.read(c).composing()
                {
                    s.save_search(site, w, c);
                    c.stop_propagation();
                    c.notify();
                }
            }))
            .child(
                div()
                    .h(px(44.))
                    .flex()
                    .items_center()
                    .text_size(px(16.))
                    .border_b_2()
                    .border_color(rgb(t.accent))
                    .child(form.name.clone()),
            )
            .child(
                div()
                    .text_color(rgb(t.second))
                    .child(self.sentence(self.search_of(site))),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_x(px(20.))
                    .child(self.check(
                        cx,
                        "form-pin",
                        "Keep at the top with its page",
                        form.tab,
                        |s, _, _| s.sites.form.tab = !s.sites.form.tab,
                    ))
                    .when(form.tab, |d| {
                        d.children(icons.map(|(icon, name)| {
                            div()
                                .rounded(px(4.))
                                .when(form.icon == icon, |d| d.bg(rgb(t.control_on())))
                                .child(self.icon_button(
                                    cx,
                                    format!("form-icon-{icon:?}"),
                                    quick_icon(icon),
                                    name,
                                    move |s, _, _| s.sites.form.icon = icon,
                                ))
                        }))
                    }),
            )
            .when(!form.error.is_empty(), |d| {
                d.child(div().text_color(rgb(t.coral)).child(self.tr(form.error)))
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(26.))
                    .child(
                        self.button(cx, "form-save", Primary, label, move |s, w, c| {
                            s.save_search(site, w, c)
                        }),
                    )
                    .child(
                        self.button(cx, "form-cancel", Secondary, "Cancel", |s, _, _| {
                            s.sites.form.open = false;
                            s.sites.form.edit = None;
                        }),
                    ),
            )
    }

    pub(super) fn saved_menu(
        &mut self,
        site: Site,
        top: f32,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.layer_open(SAVED) {
            return None;
        }
        self.refresh_news(cx);
        let t = self.theme();
        let narrow = self.narrow();
        let head = |label: &'static str| {
            heading(label, 18.)
                .px(px(18.))
                .pb(px(10.))
                .text_color(rgb(t.ink))
        };
        let mut items: Vec<_> = self.lib.quick_searches.iter().collect();
        items.sort_by_key(|item| !item.tab);
        let saved = column()
            .when(!narrow, |d| d.flex_basis(px(0.)).flex_grow(1.35))
            .child(head("Saved"))
            .when(self.sites.form.open, |d| d.child(self.form_panel(site, cx)))
            .when(narrow && !self.sites.form.open, |d| {
                d.child(div().px(px(18.)).child(self.button(
                    cx,
                    "save-search-narrow",
                    Secondary,
                    "Save this search",
                    move |s, w, c| s.start_form(site, None, w, c),
                )))
            })
            .when(items.is_empty() && !self.sites.form.open, |d| {
                d.child(
                    div()
                        .px(px(18.))
                        .text_color(rgb(t.second))
                        .child(self.tr("Searches you save wait here and count their new books.")),
                )
            })
            .children(items.into_iter().map(|item| self.saved_row(item, cx)));
        let hidden = self.lib.discovery.hide_history;
        let recent = self.recent_searches(Some(site));
        let mut side = column()
            .when(!narrow, |d| {
                d.flex_basis(px(0.))
                    .flex_grow(1.)
                    .border_l_1()
                    .border_color(rgb(t.rule))
            })
            .child(head("Recent"));
        if !hidden {
            side = side.children(recent.iter().take(8).enumerate().map(|(index, query)| {
                self.recent_row(format!("recent-{index}"), query.clone(), cx)
            }));
        }
        let (id, label) = if self.sites.form.cleared.is_some() {
            ("restore-recent", "Bring recent searches back")
        } else {
            ("clear-recent", "Clear recent searches")
        };
        side = side.child(
            column()
                .px(px(18.))
                .text_color(rgb(t.second))
                .when(
                    !recent.is_empty() || self.sites.form.cleared.is_some(),
                    |d| {
                        d.child(self.button(cx, id, Quiet, label, |s, _, _| {
                            match s.sites.form.cleared.take() {
                                Some(old) => s.lib.search_history = old,
                                None => {
                                    s.sites.form.cleared = Some(s.lib.search_history.clone());
                                    s.lib.clear_recent_searches();
                                }
                            }
                            s.save();
                        }))
                    },
                )
                .child(self.check(
                    cx,
                    "show-recent",
                    "Show recent searches",
                    !hidden,
                    |s, _, _| {
                        s.lib.discovery.hide_history = !s.lib.discovery.hide_history;
                        s.save();
                    },
                ))
                .when(self.lib.chinese_tags, |d| {
                    d.child(self.check(
                        cx,
                        "translate-recent",
                        "Chinese tag names here too",
                        self.lib.discovery.translate_history,
                        |s, _, _| {
                            s.lib.discovery.translate_history = !s.lib.discovery.translate_history;
                            s.save();
                        },
                    ))
                }),
        );
        let width = 760f32.min((self.available - 2. * self.pad()).max(280.));
        let body = div()
            .id("saved-body")
            .flex()
            .when(narrow, |d| d.flex_col())
            .max_h(px((self.viewport.1 - top - 24.).max(180.)))
            .overflow_y_scroll()
            .pt(px(18.))
            .pb(px(14.))
            .gap_y(px(18.))
            .child(saved)
            .child(side);
        let panel = self
            .popover(Some(width), body)
            .id("saved-menu")
            .role(Role::Dialog)
            .aria_label(self.tr("Saved searches"))
            .rounded(px(12.))
            .border_1()
            .border_color(rgb(t.rule))
            .overflow_hidden()
            .absolute()
            .top(px(top))
            .right(px(self.pad()));
        Some(deferred(panel).with_priority(2).into_any_element())
    }
}
