use super::page::{RANK_ROW, ranked};
use super::*;
use ButtonKind::*;

pub(super) const GO: &str = "site-pager-date";
const BOOKS: &str = "site-pager-books";
const SENT: &str = "inspect-query";
const PERCENTS: [u8; 5] = [10, 25, 50, 75, 90];
const LONGEST: usize = 10;

#[derive(Clone)]
pub(in crate::ui) enum SiteAct {
    Refresh,
    Origin,
    Flip(Tag),
    Kinds(u16),
    Sent,
    Go,
    Books,
    Book(usize),
    Turn(Move),
}

impl Desk {
    pub(super) fn origin(&self, site: Site) -> Option<&Gallery> {
        let Feed::Related(id) = self.search_of(site).feed else {
            return None;
        };
        self.sites
            .related
            .as_ref()
            .filter(|(of, _)| *of == id)
            .map(|(_, g)| g)
    }

    pub(super) fn show_origin(&mut self, site: Site, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(g) = self.origin(site).cloned() {
            self.details(g, w, cx);
        }
    }

    pub(super) fn flip_tag(&mut self, site: Site, tag: &Tag, cx: &mut Context<Self>) {
        flip(&mut self.query, tag);
        self.search_soon(site, cx);
    }

    fn loaded_books(&self, site: Site) -> Vec<(usize, &Gallery)> {
        let books = self.catalog.items(site);
        if ranked(self.search_of(site).feed) {
            return books
                .iter()
                .enumerate()
                .filter(|(_, g)| !self.lib.blocking.gallery(g))
                .collect();
        }
        self.shelves[site_tab(site)]
            .items
            .iter()
            .enumerate()
            .filter_map(|(place, index)| Some((place, books.get(*index)?)))
            .collect()
    }

    pub(super) fn lanes(&self) -> usize {
        ((self.available / 440.).floor() as usize).clamp(1, 3)
    }

    fn go_to_book(&mut self, site: Site, place: usize, w: &mut Window, cx: &mut Context<Self>) {
        let row = place / self.lanes();
        let board = ranked(self.search_of(site).feed);
        let shelf = &mut self.shelves[site_tab(site)];
        if board {
            shelf
                .scroll
                .set_offset(point(px(0.), px(-RANK_ROW * row as f32)));
        } else {
            shelf.select(place);
        }
        self.focus.focus(w, cx);
        cx.notify();
    }

    fn go_to_gallery(&mut self, site: Site, w: &mut Window, cx: &mut Context<Self>) {
        if let Ok(number) = self.sites.number.parse() {
            self.close_layer(w, cx);
            self.turn_page(site, Move::Gallery(number));
        }
    }

    pub(super) fn open_moves(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.sites.number.clear();
        self.set_month(None);
        self.toggle_layer(GO, w, cx);
    }

    fn open_on_site(&mut self, id: &'static str, w: &mut Window, cx: &mut Context<Self>) {
        if self.active.is_some() {
            self.close_book();
        }
        if self.layer_open(id) {
            return;
        }
        if id == GO {
            self.open_moves(w, cx);
        } else {
            self.toggle_layer(id, w, cx);
        }
    }

    pub(in crate::ui) fn site_commands(&self, typed: &str) -> Vec<(SiteAct, String, String)> {
        let Some(site) = self
            .place()
            .site()
            .filter(|_| self.page == 0 && !self.sites.directory.open)
        else {
            return vec![];
        };
        let say = |act: SiteAct, label: String| (act, label, String::new());
        let list = self.catalog.list(site);
        let mut found = vec![(
            SiteAct::Refresh,
            self.tr("Refresh results").to_owned(),
            "Ctrl+R".to_owned(),
        )];
        if self.origin(site).is_some() {
            found.push(say(
                SiteAct::Origin,
                self.tr("Back to the original book").to_owned(),
            ));
        }
        found.extend(self.query.chips.iter().map(|(tag, out)| {
            let text = if *out {
                "Search with {tag}"
            } else {
                "Search without {tag}"
            };
            say(
                SiteAct::Flip(tag.clone()),
                self.tr(text).replace("{tag}", &self.tag_label(tag)),
            )
        }));
        if list.page().is_some() && !list.loading() {
            let books = self.loaded_books(site);
            if let Ok(number) = typed.trim().parse::<usize>()
                && self.active.is_none()
                && (1..=books.len()).contains(&number)
            {
                found.push(say(
                    SiteAct::Book(number - 1),
                    self.tr("Go to book {n} on this page")
                        .replace("{n}", &number.to_string()),
                ));
            }
            let typed = list.moves(typed);
            let moves = if typed.is_empty() && list.takes_percent() {
                PERCENTS.map(Move::Percent).to_vec()
            } else {
                typed
            };
            found.extend(moves.into_iter().filter_map(|to| {
                let (text, number) = match &to {
                    Move::Page(n) => ("Go to page {n}", n.to_string()),
                    Move::Gallery(n) => ("Go to gallery {n}", n.to_string()),
                    Move::Percent(n) => ("Go to {n}% of the list", n.to_string()),
                    _ => return None,
                };
                Some(say(
                    SiteAct::Turn(to),
                    self.tr(text).replace("{n}", &number),
                ))
            }));
            if list.takes_percent() {
                let text = if list.takes_gallery() {
                    "Go to a date"
                } else {
                    "Go to page"
                };
                found.push(say(SiteAct::Go, self.tr(text).to_owned()));
            }
            if !books.is_empty() {
                found.push(say(
                    SiteAct::Books,
                    self.tr("Go to a book on this page").to_owned(),
                ));
            }
        }
        if site == Site::Ex {
            found.extend(kind_presets().map(|(name, out)| {
                say(
                    SiteAct::Kinds(out),
                    name.map_or_else(
                        || self.tr("All kinds").to_owned(),
                        |name| self.tr("Only {n}").replace("{n}", name),
                    ),
                )
            }));
        }
        found.push(say(SiteAct::Sent, self.tr("Inspect query").to_owned()));
        found
    }

    pub(in crate::ui) fn run_site(&mut self, act: SiteAct, w: &mut Window, cx: &mut Context<Self>) {
        let Some(site) = self.place().site() else {
            return;
        };
        match act {
            SiteAct::Refresh => self.refresh_page(site),
            SiteAct::Origin => self.show_origin(site, w, cx),
            SiteAct::Flip(tag) => self.flip_tag(site, &tag, cx),
            SiteAct::Kinds(out) => {
                if site == Site::Ex {
                    self.change_filters(site, cx, |a| a.excluded = out);
                }
            }
            SiteAct::Sent => self.open_on_site(SENT, w, cx),
            SiteAct::Go => self.open_on_site(GO, w, cx),
            SiteAct::Books => self.open_on_site(BOOKS, w, cx),
            SiteAct::Book(place) => self.go_to_book(site, place, w, cx),
            SiteAct::Turn(to) => self.turn_page(site, to),
        }
        cx.notify();
    }

    fn number_row(&self, site: Site, cx: &Context<Self>) -> Div {
        let t = self.theme();
        let typed = &self.sites.number;
        let shown = if typed.is_empty() {
            self.tr("Gallery number").to_owned()
        } else {
            typed.clone()
        };
        let label = format!("{} {typed}", self.tr("Gallery number"));
        div()
            .flex()
            .items_center()
            .gap(px(14.))
            .child(
                self.labeled_trigger("jump-number", label, false, cx, |_, _, _| {})
                    .role(Role::SpinButton)
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .h(px(34.))
                    .px(px(10.))
                    .rounded(px(4.))
                    .bg(rgb(t.recess))
                    .text_color(rgb(if typed.is_empty() { t.third } else { t.ink }))
                    .on_key_down(cx.listener(move |s, e: &KeyDownEvent, w, c| {
                        let mods = e.keystroke.modifiers;
                        if mods.control || mods.platform || mods.alt {
                            return;
                        }
                        let number = &mut s.sites.number;
                        match e.keystroke.key.as_str() {
                            "backspace" => {
                                number.pop();
                            }
                            "enter" if !e.is_held => s.go_to_gallery(site, w, c),
                            key if key.len() == 1 && key.as_bytes()[0].is_ascii_digit() => {
                                if number.len() < LONGEST {
                                    number.push_str(key);
                                }
                            }
                            _ => return,
                        }
                        c.stop_propagation();
                        c.notify();
                    }))
                    .child(shown),
            )
            .child(
                self.button(cx, "go-index", Secondary, "Go", move |s, w, c| {
                    s.go_to_gallery(site, w, c)
                }),
            )
    }

    fn moves_panel(&self, site: Site, cx: &Context<Self>) -> Div {
        let t = self.theme();
        let list = self.catalog.list(site);
        let dated = list.takes_gallery();
        let numbered = list.page().and_then(|page| page.paging.numbered);
        let month = dated.then(|| {
            self.month_grid(cx, GO, None, move |s, day, w, c| {
                s.close_layer(w, c);
                s.turn_page(site, Move::Date(day.iso()));
            })
        });
        let percents = div().flex().justify_between().children(PERCENTS.map(|n| {
            self.button(
                cx,
                format!("jump-pct-{n}"),
                Quiet,
                format!("{n}%"),
                move |s, w, c| {
                    s.close_layer(w, c);
                    s.turn_page(site, Move::Percent(n));
                },
            )
        }));
        let steps = numbered.map(|(at, last)| {
            let step = |id: &'static str, label: &'static str, to: u32| {
                self.button(cx, id, Quiet, label, move |s, w, c| {
                    s.close_layer(w, c);
                    s.turn_page(site, Move::Page(to));
                })
            };
            div()
                .flex()
                .justify_between()
                .child(step(
                    "jump-p-m10",
                    "10 pages back",
                    at.saturating_sub(10).max(1),
                ))
                .child(step(
                    "jump-p-p10",
                    "10 pages on",
                    at.saturating_add(10).min(last),
                ))
        });
        let books = (!self.loaded_books(site).is_empty()).then(|| {
            self.button(
                cx,
                "jump-results",
                Quiet,
                "Go to a book on this page",
                |s, w, c| s.toggle_layer(BOOKS, w, c),
            )
        });
        self.popover(
            Some(300.),
            column().children(month).child(
                column()
                    .p(px(14.))
                    .gap(px(8.))
                    .when(dated, |d| d.border_t_1().border_color(rgb(t.rule)))
                    .child(
                        div()
                            .text_color(rgb(t.second))
                            .child(self.tr("How far into the list")),
                    )
                    .child(percents)
                    .children(steps)
                    .children(dated.then(|| self.number_row(site, cx)))
                    .children(books),
            ),
        )
    }

    fn books_panel(&self, site: Site, cx: &Context<Self>) -> Div {
        let items = self
            .loaded_books(site)
            .into_iter()
            .map(|(place, g)| {
                let name = if self.lib.hide_titles {
                    g.artist().unwrap_or_default()
                } else {
                    &g.title
                };
                MenuItem::new(
                    format!("jump-idx-{}", place + 1),
                    format!("{}. {name}", place + 1),
                    move |s, w, c| s.go_to_book(site, place, w, c),
                )
            })
            .collect();
        self.popover(Some(420.), self.menu(cx, "jump-books", items))
    }

    pub(super) fn moves_layer(&self, site: Site, cx: &Context<Self>) -> Option<AnyElement> {
        let panel = if self.layer_open(GO) {
            self.moves_panel(site, cx)
        } else if self.layer_open(BOOKS) {
            self.books_panel(site, cx)
        } else {
            return None;
        };
        Some(
            deferred(panel.absolute().right(px(self.pad())).bottom(px(64.)))
                .with_priority(2)
                .into_any_element(),
        )
    }

    pub(super) fn sent_layer(
        &self,
        site: Site,
        top: f32,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        if !self.layer_open(SENT) {
            return None;
        }
        let t = self.theme();
        let lines = match self.catalog.sent(site) {
            Ok(lines) if lines.is_empty() => {
                vec![self.tr("No words or filters are sent.").to_owned()]
            }
            Ok(lines) => lines,
            Err(reason) => vec![
                koma_desktop::locale::Locale::from_code(&self.lib.locale)
                    .text(&reason)
                    .map_or_else(|| reason.clone(), str::to_owned),
            ],
        };
        let head = div()
            .flex()
            .items_center()
            .justify_between()
            .child(heading("Inspect query", 18.))
            .child(
                self.icon_button(cx, "inspect-close", Icon::Close, "Close", |s, w, c| {
                    s.close_layer(w, c);
                }),
            );
        let panel = self
            .popover(
                Some(520.),
                column()
                    .p(px(18.))
                    .gap(px(8.))
                    .child(head)
                    .child(div().text_color(rgb(t.second)).child(site.host()))
                    .children(lines.into_iter().enumerate().map(|(at, line)| {
                        div()
                            .id(("sent-line", at))
                            .role(Role::Label)
                            .aria_value(line.clone())
                            .w_full()
                            .child(line)
                    })),
            )
            .absolute()
            .right(px(self.pad()))
            .top(px(top))
            .id(SENT)
            .role(Role::Dialog)
            .aria_label(self.tr("Inspect query"));
        Some(deferred(panel).with_priority(2).into_any_element())
    }
}
