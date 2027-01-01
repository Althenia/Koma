use super::*;
use crate::ui::shell::FILTERS;
use ButtonKind::*;
use koma_desktop::catalog::Page;
use std::ops::Range;

const PAGER: &str = "site-pager";
const QUERY: f32 = 58.;
const FACETS: f32 = 176.;
pub(super) const RANK_ROW: f32 = 156.;
const BOARD: usize = 50;
const FIRST_LANGUAGES: [&str; 6] = [
    "english", "japanese", "chinese", "korean", "thai", "spanish",
];
const FIRST_KINDS: [u16; 6] = [2, 4, 8, 16, 256, 64];
const PAGES: [(&str, Option<u32>, Option<u32>); 4] = [
    ("Any", None, None),
    ("Up to 25", None, Some(25)),
    ("26 to 60", Some(26), Some(60)),
    ("Over 60", Some(61), None),
];
const ADDED: [(&str, &str); 4] = [
    ("Any time", ""),
    ("Today", "1d"),
    ("This week", "7d"),
    ("This month", "1m"),
];
pub(super) fn board_label(feed: Feed) -> &'static str {
    BOARDS
        .iter()
        .find(|(board, _)| *board == feed)
        .map_or("Newest", |(_, label)| label)
}

const BOARDS: [(Feed, &str); 4] = [
    (Feed::RankDay, "Yesterday"),
    (Feed::RankMonth, "Past month"),
    (Feed::RankYear, "Past year"),
    (Feed::RankAll, "All time"),
];

pub(super) struct Without {
    search: Search,
    counts: Vec<Option<ResultCount>>,
    _task: gpui::Task<()>,
}

pub(super) fn ranked(feed: Feed) -> bool {
    BOARDS.iter().any(|(board, _)| *board == feed)
}

fn number(count: ResultCount) -> u64 {
    match count {
        ResultCount::Exact(n) | ResultCount::Approximate(n) => n,
    }
}

impl Desk {
    fn joined(&self, words: Vec<String>) -> String {
        words.join(&format!(" {} ", self.tr("or")))
    }

    pub(super) fn sentence(&self, search: &Search) -> String {
        let a = &search.filters;
        let fill = |key: &'static str, value: &str| self.tr(key).replace("{n}", value);
        let mut parts = vec![];
        match search.feed {
            Feed::Newest => {}
            Feed::Popular => parts.push(self.tr("popular").to_owned()),
            Feed::Watched => parts.push(self.tr("watched tags").to_owned()),
            Feed::Favorites => parts.push(self.tr("my favorites").to_owned()),
            Feed::Random => parts.push(self.tr("random").to_owned()),
            Feed::Related(_) => parts.push(self.tr("similar books").to_owned()),
            _ => parts.push(self.tr("top lists").to_owned()),
        }
        let text = search.query.text.trim();
        if !text.is_empty() {
            parts.push(text.to_owned());
        }
        parts.extend(search.query.chips.iter().map(|(tag, out)| {
            if *out {
                fill("without {n}", &tag.name)
            } else {
                tag.name.clone()
            }
        }));
        let languages: Vec<_> = a
            .effective_languages()
            .iter()
            .map(|slug| self.tr_language(slug))
            .collect();
        if !languages.is_empty() {
            parts.push(self.joined(languages));
        }
        if a.language_status != LanguageStatus::Any {
            parts.push(self.tr(a.language_status.label()).to_lowercase());
        }
        if search.query.source != Some(Site::Nh) && a.excluded != 0 {
            let kinds = CATEGORIES
                .iter()
                .filter(|(_, bit)| a.category_selected(*bit))
                .map(|(name, _)| name.to_lowercase())
                .collect();
            parts.push(self.joined(kinds));
        }
        match (a.min_pages, a.max_pages) {
            (Some(least), Some(most)) => {
                parts.push(fill("{n} pages", &format!("{least}–{most}")));
            }
            (Some(least), None) => {
                parts.push(fill("over {n} pages", &least.saturating_sub(1).to_string()));
            }
            (None, Some(most)) => parts.push(fill("up to {n} pages", &most.to_string())),
            (None, None) => {}
        }
        if let Some(rating) = a.rating {
            parts.push(fill("rated {n} and up", &rating.to_string()));
        }
        if let Some(least) = a.min_favorites {
            parts.push(fill(
                "{n} favorites and up",
                &frame::grouped(least as usize),
            ));
        }
        if !a.newer.is_empty() || !a.older.is_empty() {
            let known = ADDED
                .iter()
                .find(|(_, age)| *age == a.newer && a.older.is_empty())
                .map_or("chosen dates", |(label, _)| *label);
            parts.push(self.tr(known).to_lowercase());
        }
        if !a.hash.is_empty() {
            parts.push(self.tr("with your picture").to_owned());
        }
        parts.join(", ")
    }

    pub(in crate::ui) fn tr_language(&self, slug: &str) -> String {
        LANGUAGES
            .iter()
            .find(|(known, _)| *known == slug)
            .map_or_else(
                || {
                    let mut rest = slug.chars();
                    rest.next()
                        .map(|first| first.to_uppercase().chain(rest).collect())
                        .unwrap_or_default()
                },
                |(_, label)| self.tr(label).to_owned(),
            )
    }

    pub(super) fn search_sentence(&self, site: Site) -> String {
        let search = Search {
            query: self.query.clone(),
            ..self.search_of(site).clone()
        };
        self.sentence(&search)
    }

    pub(in crate::ui) fn set_month(&mut self, day: Option<Day>) {
        self.sites.month = Some(day.unwrap_or_else(today));
    }

    pub(in crate::ui) fn calendar(
        &self,
        cx: &Context<Self>,
        id: &str,
        chosen: Option<Day>,
        pick: impl Fn(&mut Desk, Day, &mut Window, &mut Context<Desk>) + Clone + 'static,
    ) -> Div {
        self.popover(Some(276.), self.month_grid(cx, id, chosen, pick))
    }

    pub(super) fn month_grid(
        &self,
        cx: &Context<Self>,
        id: &str,
        chosen: Option<Day>,
        pick: impl Fn(&mut Desk, Day, &mut Window, &mut Context<Desk>) + Clone + 'static,
    ) -> Div {
        let t = self.theme();
        let today = today();
        let month = Day {
            day: 1,
            ..self.sites.month.unwrap_or(today)
        };
        let later = month.step_month(1) <= today;
        let years = |delta: i32| {
            move |s: &mut Desk, _: &mut Window, _: &mut Context<Desk>| {
                let next = month.step_month(delta);
                s.sites.month = Some(next.min(today).max(Day::from_number(0)));
            }
        };
        let head = div()
            .flex()
            .items_center()
            .child(self.icon_button(
                cx,
                format!("{id}-year-back"),
                Icon::Up,
                "One year back",
                years(-12),
            ))
            .child(self.icon_button(
                cx,
                format!("{id}-month-back"),
                Icon::Left,
                "One month back",
                years(-1),
            ))
            .child(
                div()
                    .flex_1()
                    .text_center()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(format!("{} {}", self.tr(month.month_name()), month.year)),
            )
            .child(self.icon_button(
                cx,
                format!("{id}-month-on"),
                Icon::Right,
                "One month on",
                years(i32::from(later)),
            ))
            .child(self.icon_button(
                cx,
                format!("{id}-year-on"),
                Icon::Down,
                "One year on",
                years(12),
            ));
        let first = month.weekday() as i64;
        let start = month.number();
        let days = i64::from(month.month_days());
        let weeks = (first + days + 6) / 7;
        let grid = column().children((0..weeks).map(|week| {
            div().flex().children((0..7).map(|slot| {
                let offset = week * 7 + slot - first;
                let day = Day::from_number(start + offset);
                if !(0..days).contains(&offset) || day > today {
                    return div()
                        .size(px(36.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(rgb(t.third))
                        .opacity(0.45)
                        .when((0..days).contains(&offset), |d| {
                            d.child(day.day.to_string())
                        })
                        .into_any_element();
                }
                let on = chosen == Some(day);
                let pick = pick.clone();
                self.labeled_trigger(
                    format!("{id}-{}", day.iso()),
                    crate::ui::advanced::day_label(day, self),
                    false,
                    cx,
                    move |s, w, c| pick(s, day, w, c),
                )
                .when(on, |d| d.aria_description(self.tr("Chosen")))
                .size(px(36.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(4.))
                .text_color(rgb(if on { t.on_accent } else { t.ink }))
                .when(on, |d| d.bg(rgb(t.accent)))
                .when(!on, |d| d.hover(move |h| h.bg(rgb(t.selected))))
                .child(day.day.to_string())
                .into_any_element()
            }))
        }));
        column().p(px(12.)).gap(px(8.)).child(head).child(grid)
    }

    fn books(&self, count: usize) -> String {
        self.tr(if count == 1 { "{n} book" } else { "{n} books" })
            .replace("{n}", &frame::grouped(count))
    }

    fn count_label(&self, site: Site) -> String {
        let list = self.catalog.list(site);
        if let Some(g) = self.origin(site) {
            return self.tr("Similar to {title}").replace("{title}", &g.title);
        }
        if ranked(list.search.feed) {
            return self.tr("Best rated books").to_owned();
        }
        let Some(page) = list.page() else {
            return self.tr("Loading books…").to_owned();
        };
        if let Some(read) = page.read {
            return self
                .tr("{n} of {all} on this page")
                .replace("{n}", &page.rows.len().to_string())
                .replace("{all}", &read.to_string());
        }
        match page.count {
            Some(ResultCount::Exact(n)) => self.books(n as usize),
            Some(ResultCount::Approximate(n)) => self
                .tr("About {n} books")
                .replace("{n}", &frame::grouped(n as usize)),
            None => self
                .tr("{n} books on this page")
                .replace("{n}", &page.rows.len().to_string()),
        }
    }

    pub(in crate::ui) fn show_label(&self, site: Site) -> String {
        let list = self.catalog.list(site);
        list.page()
            .filter(|page| self.sites.timer.is_none() && !list.loading() && page.read.is_none())
            .and_then(|page| page.count)
            .map_or_else(
                || self.tr("Show the books").to_owned(),
                |count| {
                    self.tr("Show {n}")
                        .replace("{n}", &self.books(number(count) as usize))
                },
            )
    }

    fn show_order(
        &mut self,
        site: Site,
        order: SearchOrder,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut search = self.search_of(site).clone();
        search.query = self.query.clone();
        search.show(site, Feed::Newest);
        search.filters.order = order;
        self.run_search(site, search, w, cx);
    }

    fn show_row(&self, site: Site, cx: &Context<Self>) -> Div {
        let search = self.search_of(site);
        let feed = search.feed;
        let order = search.filters.order;
        let word = |label: &'static str, to: Feed, on: bool| {
            self.word(
                cx,
                format!("show-{label}"),
                label,
                None,
                on,
                move |s, w, c| s.show_feed(site, to, w, c),
            )
        };
        let words = if site == Site::Nh {
            let by = |label: &'static str, to: SearchOrder| {
                self.word(
                    cx,
                    format!("show-{label}"),
                    label,
                    None,
                    feed == Feed::Newest && order == to,
                    move |s, w, c| s.show_order(site, to, w, c),
                )
            };
            let newest = matches!(order, SearchOrder::Default | SearchOrder::Published);
            vec![
                word("Newest", Feed::Newest, feed == Feed::Newest && newest),
                by("Popular today", SearchOrder::Today),
                by("This week", SearchOrder::Week),
                by("This month", SearchOrder::Month),
                by("All time", SearchOrder::Popular),
                word("My favorites", Feed::Favorites, feed == Feed::Favorites),
                word("Random", Feed::Random, feed == Feed::Random),
            ]
        } else {
            vec![
                word("Newest", Feed::Newest, feed == Feed::Newest),
                word("Popular", Feed::Popular, feed == Feed::Popular),
                word("Watched tags", Feed::Watched, feed == Feed::Watched),
                word("My favorites", Feed::Favorites, feed == Feed::Favorites),
                word("Top lists", Feed::RankMonth, ranked(feed)),
            ]
        };
        word_row("Show", words, self.theme())
    }

    fn more_choices(
        &self,
        cx: &Context<Self>,
        id: &'static str,
        items: Vec<MenuItem>,
        more: usize,
        chosen: usize,
    ) -> AnyElement {
        let label = if chosen > 0 {
            self.tr("{n} chosen").replace("{n}", &chosen.to_string())
        } else {
            self.tr("{n} more").replace("{n}", &more.to_string())
        };
        self.result_menu(cx, id, label, || items)
    }

    fn result_menu(
        &self,
        cx: &Context<Self>,
        id: &'static str,
        label: String,
        choices: impl FnOnce() -> Vec<MenuItem>,
    ) -> AnyElement {
        let open = self.layer_open(id);
        let word = self.drop_word(cx, id, label, open, move |s, w, c| s.toggle_layer(id, w, c));
        let mut slot = div().relative().flex_shrink_0().child(word);
        if open {
            let menu = self.menu(cx, format!("{id}-menu"), choices());
            slot = slot.child(
                deferred(
                    anchored()
                        .snap_to_window_with_margin(px(8.))
                        .child(self.popover(Some(240.), menu)),
                )
                .with_priority(2),
            );
        }
        slot.into_any_element()
    }

    fn language_row(&self, site: Site, cx: &Context<Self>) -> Div {
        let a = &self.search_of(site).filters;
        let first = if site == Site::Nh {
            &FIRST_LANGUAGES[..3]
        } else {
            &FIRST_LANGUAGES[..]
        };
        let mut words: Vec<_> = first
            .iter()
            .map(|&slug| {
                self.word(
                    cx,
                    format!("language-{slug}"),
                    self.tr_language(slug),
                    None,
                    a.has_language(slug),
                    move |s, _, c| s.change_filters(site, c, |a| a.toggle_language(slug)),
                )
            })
            .collect();
        let rest: Vec<_> = LANGUAGES
            .iter()
            .filter(|(slug, _)| !first.contains(slug))
            .collect();
        let chosen = rest.iter().filter(|(slug, _)| a.has_language(slug)).count();
        let more = rest.len();
        let items = rest
            .into_iter()
            .map(|&(slug, label)| {
                MenuItem::new(format!("language-{slug}"), label, move |s, _, c| {
                    s.change_filters(site, c, |a| a.toggle_language(slug));
                    s.layer = Some("more-languages".into());
                })
                .on(a.has_language(slug))
            })
            .collect();
        words.push(self.more_choices(cx, "more-languages", items, more, chosen));
        word_row("Language", words, self.theme())
    }

    fn kind_row(&self, site: Site, cx: &Context<Self>) -> Div {
        let a = &self.search_of(site).filters;
        let (first, rest): (Vec<_>, Vec<_>) = CATEGORIES
            .iter()
            .partition(|(_, bit)| FIRST_KINDS.contains(bit));
        let mut words: Vec<_> = first
            .into_iter()
            .map(|&(name, bit)| {
                self.word(
                    cx,
                    format!("kind-{bit}"),
                    name.to_owned(),
                    None,
                    a.category_selected(bit),
                    move |s, _, c| s.change_filters(site, c, |a| a.toggle_category(bit)),
                )
            })
            .collect();
        let chosen = rest
            .iter()
            .filter(|(_, bit)| a.category_selected(*bit))
            .count();
        let more = rest.len();
        let presets = kind_presets().map(|(name, out)| {
            let label = name.map_or_else(
                || self.tr("All kinds").to_owned(),
                |name| self.tr("Only {n}").replace("{n}", name),
            );
            MenuItem::new(format!("cat-quick-{out}"), label, move |s, _, c| {
                s.change_filters(site, c, |a| a.excluded = out)
            })
            .on(a.excluded == out)
        });
        let items = presets
            .chain([MenuItem::rule()])
            .chain(rest.into_iter().map(|&(name, bit)| {
                MenuItem::new(format!("kind-{bit}"), name.to_owned(), move |s, _, c| {
                    s.change_filters(site, c, |a| a.toggle_category(bit));
                    s.layer = Some("more-kinds".into());
                })
                .on(a.category_selected(bit))
            }))
            .collect();
        words.push(self.more_choices(cx, "more-kinds", items, more, chosen));
        word_row("Kind", words, self.theme())
    }

    fn pages_row(&self, site: Site, cx: &Context<Self>) -> Div {
        let a = &self.search_of(site).filters;
        let mut words: Vec<_> = PAGES
            .into_iter()
            .map(|(label, least, most)| {
                self.word(
                    cx,
                    format!("pages-{label}"),
                    label,
                    None,
                    (a.min_pages, a.max_pages) == (least, most),
                    move |s, _, c| {
                        s.change_filters(site, c, |a| {
                            a.min_pages = least;
                            a.max_pages = most;
                        })
                    },
                )
            })
            .collect();
        words.push(
            self.drop_word(cx, "pages-exact", "Exact", false, |s, w, c| {
                s.toggle_layer(FILTERS, w, c)
            }),
        );
        word_row("Book length", words, self.theme())
    }

    fn worth_row(&self, site: Site, cx: &Context<Self>) -> Div {
        let a = &self.search_of(site).filters;
        if site == Site::Nh {
            let words = [
                ("Any", None),
                ("100 and up", Some(100)),
                ("1,000 and up", Some(1000)),
                ("5,000 and up", Some(5000)),
            ]
            .map(|(label, least)| {
                self.word(
                    cx,
                    format!("favorited-{label}"),
                    label,
                    None,
                    a.min_favorites == least && a.max_favorites.is_none(),
                    move |s, _, c| {
                        s.change_filters(site, c, |a| {
                            a.min_favorites = least;
                            a.max_favorites = None;
                        })
                    },
                )
            });
            return word_row("Favorited", words.into(), self.theme());
        }
        let words = [
            ("Any", None),
            ("3 and up", Some(3)),
            ("4 and up", Some(4)),
            ("5", Some(5)),
        ]
        .map(|(label, least)| {
            self.word(
                cx,
                format!("rating-{label}"),
                label,
                None,
                a.rating == least,
                move |s, _, c| s.change_filters(site, c, |a| a.rating = least),
            )
        });
        word_row("Rating", words.into(), self.theme())
    }

    fn added_row(&self, site: Site, cx: &Context<Self>) -> Div {
        let t = self.theme();
        let a = &self.search_of(site).filters;
        let mut words: Vec<_> = ADDED
            .into_iter()
            .map(|(label, age)| {
                self.word(
                    cx,
                    format!("added-{label}"),
                    label,
                    None,
                    a.newer == age && a.older.is_empty(),
                    move |s, _, c| {
                        s.change_filters(site, c, |a| {
                            a.newer = age.to_owned();
                            a.older.clear();
                        })
                    },
                )
            })
            .collect();
        if site == Site::Nh {
            words.push(
                self.text_trigger(cx, "all-tags-open", "All tags", |s, _, c| s.open_tags(c))
                    .ml_auto()
                    .h(px(32.))
                    .gap(px(6.))
                    .hover(move |d| d.bg(rgb(t.hover)))
                    .child(self.tr("All tags"))
                    .child(Icon::Right.draw(14., t.ink))
                    .into_any_element(),
            );
        } else if !self.narrow() {
            words.push(self.more_word(cx));
        }
        word_row("Added", words, t)
    }

    fn more_word(&self, cx: &Context<Self>) -> AnyElement {
        self.drop_word(
            cx,
            "more-filters",
            "More filters",
            self.filters_open(),
            |s, w, c| {
                if s.filters_open() {
                    s.close_layer(w, c);
                } else {
                    s.toggle_layer(FILTERS, w, c);
                }
            },
        )
    }

    fn facet_rows(&self, site: Site, cx: &Context<Self>) -> Div {
        if ranked(self.search_of(site).feed) {
            return div().pt(px(12.)).child(self.show_row(site, cx));
        }
        let mut left = vec![self.show_row(site, cx), self.language_row(site, cx)];
        if site == Site::Ex {
            left.push(self.kind_row(site, cx));
        }
        facets(
            left,
            vec![
                self.pages_row(site, cx),
                self.worth_row(site, cx),
                self.added_row(site, cx),
            ],
            self.narrow(),
        )
    }

    fn narrow_facets(&self, site: Site, cx: &Context<Self>) -> Div {
        let t = self.theme();
        let open = self.sites.facets;
        let filters = self.drop_word(cx, "narrow-filters", "Filters", open, |s, _, _| {
            s.sites.facets = !s.sites.facets
        });
        if !open {
            let sentence = self.sentence(self.search_of(site));
            let text = if sentence.is_empty() {
                self.tr("Everything, newest first").to_owned()
            } else {
                sentence
            };
            return div()
                .flex()
                .items_center()
                .h(px(52.))
                .flex_shrink_0()
                .gap(px(20.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(rgb(t.accent))
                        .child(text),
                )
                .child(filters);
        }
        // Keep the return to results reachable, including when long labels wrap.
        let room = self.viewport.1 - frame::BAR - tabs::STRIP - QUERY - 72.;
        column()
            .flex_shrink_0()
            .child(
                div()
                    .id("compact-facets")
                    .max_h(px(room.max(0.)))
                    .overflow_y_scroll()
                    .child(self.facet_rows(site, cx)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(26.))
                    .pt(px(12.))
                    .pb(px(18.))
                    .border_b_1()
                    .border_color(rgb(t.rule))
                    .child(self.button(
                        cx,
                        "narrow-done",
                        Primary,
                        self.show_label(site),
                        |s, _, _| s.sites.facets = false,
                    ))
                    .child(self.button(
                        cx,
                        "narrow-clear",
                        Secondary,
                        "Clear filters",
                        move |s, w, c| s.clear_filters(site, w, c),
                    ))
                    .child(self.more_word(cx)),
            )
    }

    fn favorites_row(&self, site: Site, cx: &Context<Self>) -> Div {
        let t = self.theme();
        let bar = div()
            .id("favorite-lists")
            .flex()
            .items_center()
            .w_full()
            .h(px(44.))
            .mt(px(4.))
            .flex_shrink_0()
            .gap(px(24.))
            .border_t_1()
            .border_color(rgb(t.rule))
            .overflow_x_scroll()
            .child(
                div()
                    .min_w(px(74.))
                    .flex_shrink_0()
                    .text_color(rgb(t.third))
                    .child(self.tr(if site == Site::Nh { "Account" } else { "List" })),
            );
        if site == Site::Nh {
            let name = self.usage_name(site);
            return div().child(
                bar.children(name.map(|name| {
                    div()
                        .flex_shrink_0()
                        .text_color(rgb(t.accent))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(name)
                }))
                .child(self.button(
                    cx,
                    "random-favorite",
                    Quiet,
                    "Open a random favorite",
                    |s, _, c| s.random_favorite(c),
                ))
                .child(self.button(
                    cx,
                    "favorite-account",
                    Quiet,
                    "Account settings",
                    |s, w, c| s.setup(w, c),
                )),
            );
        }
        let colors = [
            t.coral, t.blue, t.violet, t.accent, t.amber, t.teal, t.edge, t.third, t.second, t.ink,
        ];
        let chosen = self.search_of(site).filters.favorite_category;
        let lists = self
            .catalog
            .list(site)
            .page()
            .map_or(&[][..], |page| &page.lists);
        let entry = |id: String, name: String, count: u64, color: u32, list: Option<u8>| {
            let on = chosen == list;
            self.text_trigger(cx, id, name.clone(), move |s, _, c| {
                s.change_filters(site, c, |a| a.favorite_category = list)
            })
            .when(on, |d| d.aria_description(self.tr("Chosen")))
            .h(px(32.))
            .gap(px(8.))
            .text_color(rgb(if on { t.ink } else { t.second }))
            .when(on, |d| d.font_weight(FontWeight::SEMIBOLD))
            .hover(move |d| d.text_color(rgb(t.ink)))
            .child(div().size(px(10.)).flex_shrink_0().bg(rgb(color)))
            .child(div().max_w(px(160.)).truncate().child(name))
            .child(
                div()
                    .text_color(rgb(t.third))
                    .child(frame::grouped(count as usize)),
            )
        };
        let all = lists.iter().map(|(_, count)| count).sum();
        div().child(
            bar.child(entry(
                "favorite-list-all".to_owned(),
                self.tr("All").to_owned(),
                all,
                t.ink,
                None,
            ))
            .children(
                lists
                    .iter()
                    .enumerate()
                    .filter(|(index, (_, count))| *count > 0 || chosen == Some(*index as u8))
                    .map(|(index, (name, count))| {
                        entry(
                            format!("favorite-list-{index}"),
                            name.clone(),
                            *count,
                            colors[index % colors.len()],
                            Some(index as u8),
                        )
                    }),
            )
            .child(div().ml_auto().child(self.button(
                cx,
                "edit-lists",
                Quiet,
                "Edit lists",
                |s, w, c| {
                    s.setup(w, c);
                    s.settings.exhentai = true;
                },
            ))),
        )
    }

    fn random_favorite(&mut self, cx: &mut Context<Self>) {
        let Some(g) = self.catalog.items(Site::Nh).first().cloned() else {
            return;
        };
        let task = cx.background_spawn(async move {
            net::community::load(&g, net::community::Topic::RandomFavorite)
        });
        cx.spawn(async move |this, c| {
            let result = task.await;
            let _ = this.update(c, |s, c| {
                match result.map(|snapshot| snapshot.view) {
                    Ok(net::community::View::RandomFavorite(url)) => s.open_link(url),
                    Ok(_) => {}
                    Err(error) => s.status = error.to_string(),
                }
                c.notify();
            });
        })
        .detach();
    }

    fn token_row(&self, site: Site, cx: &Context<Self>) -> Vec<AnyElement> {
        self.query
            .chips
            .iter()
            .map(|(tag, out)| {
                let gone = tag.clone();
                let turned = tag.clone();
                self.token(
                    cx,
                    format!("token-{}-{}", tag.kind, tag.name),
                    tag,
                    *out,
                    move |s, _, c| s.flip_tag(site, &turned, c),
                    move |s, _, c| {
                        s.query.chips.retain(|(tag, _)| *tag != gone);
                        s.search_soon(site, c);
                    },
                )
            })
            .collect()
    }

    fn position_text(&self, page: &Page, feed: Feed) -> String {
        let shown = |from: u64, to: u64, total: Option<u64>| {
            let text = match total {
                Some(_) => self.tr("{from} to {to} of {total} books"),
                None => self.tr("{from} to {to}"),
            };
            text.replace("{from}", &frame::grouped(from as usize))
                .replace("{to}", &frame::grouped(to as usize))
                .replace(
                    "{total}",
                    &frame::grouped(total.unwrap_or_default() as usize),
                )
        };
        let total = page.count.map(number);
        match (page.paging.position, page.paging.numbered) {
            (Some((from, to)), _) => shown(from, to, total),
            (None, Some((at, last))) if ranked(feed) => {
                let board = BOARD as u64;
                let from = u64::from(at - 1) * board + 1;
                shown(from, from + board - 1, Some(u64::from(last) * board))
            }
            (None, Some((at, last))) => self
                .tr("Page {n} of {total}")
                .replace("{n}", &at.to_string())
                .replace("{total}", &last.to_string()),
            (None, None) => self
                .tr("{n} books on this page")
                .replace("{n}", &page.rows.len().to_string()),
        }
    }

    fn added_note(&self, (oldest, newest): (u64, u64)) -> String {
        let (from, to) = (Day::at(oldest), Day::at(newest));
        let year = |day: Day| {
            if day.year == today().year {
                String::new()
            } else {
                format!(" {}", day.year)
            }
        };
        let full = |day: Day| format!("{} {}{}", day.day, self.tr(day.month_name()), year(day));
        if from == to {
            return self.tr("added {day}").replace("{day}", &full(to));
        }
        let start = if (from.year, from.month) == (to.year, to.month) {
            from.day.to_string()
        } else {
            full(from)
        };
        self.tr("added {from} to {to}")
            .replace("{from}", &start)
            .replace("{to}", &full(to))
    }

    fn site_pager(&self, site: Site, cx: &Context<Self>) -> Option<AnyElement> {
        let list = self.catalog.list(site);
        let page = list.page()?;
        let paging = &page.paging;
        let pager = Pager {
            previous: list.has_previous(),
            next: list.has_next(),
            first: paging.first.is_some(),
            last: paging.last.is_some(),
            numbers: paging.numbered,
            position: self.position_text(page, list.search.feed),
            note: page
                .added
                .filter(|_| paging.by_date)
                .map(|added| self.added_note(added)),
            dates: list.takes_gallery(),
            jumps: paging.numbered.is_some(),
        };
        if !(pager.previous || pager.next || pager.first || pager.last || pager.dates) {
            return None;
        }
        Some(self.pager(cx, PAGER, pager, move |s, turn, w, c| {
            let to = match turn {
                Turn::First => Move::First,
                Turn::Previous => Move::Previous,
                Turn::Next => Move::Next,
                Turn::Last => Move::Last,
                Turn::Page(number) => Move::Page(number),
                Turn::Jump => return s.open_moves(w, c),
            };
            s.turn_page(site, to);
        }))
    }

    fn rank_cell(&self, site: Site, index: usize, cx: &Context<Self>) -> AnyElement {
        let t = self.theme();
        let Some(g) = self.catalog.items(site).get(index).cloned() else {
            return div().flex_1().into_any_element();
        };
        let before = self
            .catalog
            .list(site)
            .page()
            .and_then(|page| page.paging.numbered)
            .map_or(0, |(at, _)| (at as usize - 1) * BOARD);
        let rank = before + index + 1;
        let number = pixel(rank.to_string(), 36., 40.)
            .w(px(58.))
            .flex_shrink_0()
            .text_right()
            .text_color(rgb(if rank <= 3 { t.accent } else { t.third }));
        let cell = div()
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(px(18.))
            .child(number);
        if self.lib.blocking.gallery(&g) {
            return cell
                .text_color(rgb(t.third))
                .child(self.tr("Hidden by your rules"))
                .into_any_element();
        }
        let mut facts = vec![];
        facts.extend(
            g.tags
                .iter()
                .find(|tag| tag.kind == "language" && tag.name != "translated")
                .map(|tag| self.tr_language(&tag.name)),
        );
        facts.push(self.tr("{n} pages").replace("{n}", &g.pages.to_string()));
        if let Some(rating) = self.catalog.facts(&g).and_then(|facts| facts.rating) {
            facts.push(format!("{:.1}", f32::from(rating) / 100.));
        }
        let artist = g.artist().unwrap_or_default().to_owned();
        let title = if self.lib.hide_titles {
            artist.clone()
        } else {
            g.title.clone()
        };
        let book = g.clone();
        cell.child(
            self.labeled_trigger(
                format!("rank-{}", g.url),
                format!("{rank}. {title}"),
                false,
                cx,
                {
                    let g = g.clone();
                    move |s, w, c| s.details(g.clone(), w, c)
                },
            )
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(px(18.))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |s, e: &MouseDownEvent, w, c| {
                    c.stop_propagation();
                    s.book_menu(book.clone(), e.position, w, c);
                }),
            )
            .child(self.cover(&g, 92., 138.))
            .child(
                column()
                    .flex_1()
                    .child(
                        div()
                            .text_size(px(15.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .line_clamp(2)
                            .child(title),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_color(rgb(t.second))
                            .child(facts.join(", ")),
                    )
                    .child(div().truncate().text_color(rgb(t.teal)).child(artist)),
            ),
        )
        .when(g.pages > 0, |d| {
            d.child(self.icon_button(
                cx,
                format!("rank-read-{index}"),
                Icon::Read,
                if self.offline(&g) {
                    "Read"
                } else {
                    "Read online"
                },
                move |s, w, c| s.resume_detail(g.clone(), w, c),
            ))
        })
        .into_any_element()
    }

    fn board(&self, site: Site, cx: &Context<Self>) -> AnyElement {
        let lanes = self.lanes();
        let rows = self.catalog.items(site).len().div_ceil(lanes);
        let handle = UniformListScrollHandle::new();
        handle.0.borrow_mut().base_handle = self.shelves[site_tab(site)].scroll.clone();
        uniform_list(
            "top-list",
            rows,
            cx.processor(move |s, range: Range<usize>, _, cx| {
                range
                    .map(|row| {
                        div().flex().w_full().h(px(RANK_ROW)).gap(px(32.)).children(
                            (0..lanes).map(|lane| s.rank_cell(site, row * lanes + lane, cx)),
                        )
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&handle)
        .flex_1()
        .min_h_0()
        .w_full()
        .pt(px(12.))
        .into_any_element()
    }

    fn favorite_order(&self, site: Site, cx: &Context<Self>) -> AnyElement {
        const ORDER: &str = "favorite-order";
        let published = self.search_of(site).filters.order == SearchOrder::Published;
        let pick = |id: &'static str, label: &'static str, order: SearchOrder, on: bool| {
            MenuItem::new(id, label, move |s, _, c| {
                s.change_filters(site, c, |a| a.order = order)
            })
            .on(on)
        };
        let label = if published {
            "Published first"
        } else {
            "Last added"
        };
        let button = self.drop_word(cx, ORDER, label, self.layer_open(ORDER), |s, w, c| {
            s.toggle_layer(ORDER, w, c)
        });
        self.under(
            cx,
            button,
            ORDER,
            220.,
            true,
            vec![
                pick(
                    "order-added",
                    "Last added",
                    SearchOrder::Favorited,
                    !published,
                ),
                pick(
                    "order-published",
                    "Published first",
                    SearchOrder::Published,
                    published,
                ),
            ],
        )
    }

    fn books_per_page(&self, site: Site, cx: &Context<Self>) -> AnyElement {
        let current = self.catalog.list(site).page_size();
        let label = self.tr("{n} per page").replace("{n}", &current.to_string());
        self.result_menu(cx, "books-per-page", label, || {
            BOOKS_PER_PAGE
                .into_iter()
                .map(|size| {
                    let label = self
                        .tr("{n} books per page")
                        .replace("{n}", &size.to_string());
                    MenuItem::new(format!("books-per-page-{size}"), label, move |s, _, _| {
                        if s.catalog.list(site).page_size() != size {
                            if s.sites.timer.is_some() {
                                s.submit_search(site, Some(size));
                            } else {
                                let request = s.catalog.resize(site, size);
                                s.send_request(request);
                            }
                        }
                    })
                    .on(size == current)
                })
                .collect()
        })
    }

    fn books_bar(&self, site: Site, cx: &Context<Self>) -> Div {
        let t = self.theme();
        let list = self.catalog.list(site);
        let feed = list.search.feed;
        let mut right = vec![];
        if self.origin(site).is_some() {
            right.push(self.button(
                cx,
                "related-origin",
                Quiet,
                "Back to the original book",
                move |s, w, c| s.show_origin(site, w, c),
            ));
        }
        if list.loading() {
            right.push(
                self.button(cx, "stop-search", Quiet, "Stop", move |s, _, _| {
                    s.stop_search(site)
                }),
            );
        }
        if ranked(feed) {
            let labels = BOARDS.map(|(_, label)| SharedString::from(self.tr(label)));
            let chosen = BOARDS
                .iter()
                .position(|(board, _)| *board == feed)
                .unwrap_or(1);
            right.push(
                self.segmented(cx, "board", &labels, chosen, move |s, index, w, c| {
                    s.show_feed(site, BOARDS[index].0, w, c)
                }),
            );
        } else {
            if list.search.paged() {
                right.push(self.books_per_page(site, cx));
            }
            let mut controls = self.wall_controls(cx);
            if site == Site::Ex && feed == Feed::Favorites && !controls.is_empty() {
                controls[0] = self.favorite_order(site, cx);
            }
            right.extend(controls);
        }
        let refresh = self.icon_button(
            cx,
            "refresh-feed",
            Icon::Refresh,
            "Refresh results",
            move |s, _, _| s.refresh_page(site),
        );
        count_bar_beside(self.count_label(site), Some(refresh), right, t)
    }

    fn announcement(&self, site: Site, cx: &Context<Self>) -> Option<Div> {
        let t = self.theme();
        let text = self
            .catalog
            .list(site)
            .page()?
            .announcement
            .clone()
            .filter(|text| self.sites.dismissed.as_ref() != Some(text))?;
        let gone = text.clone();
        Some(
            div()
                .flex()
                .items_center()
                .flex_shrink_0()
                .min_h(px(40.))
                .gap(px(14.))
                .text_color(rgb(t.second))
                .child(Icon::Info.draw(16., t.second))
                .child(div().flex_1().min_w_0().line_clamp(2).child(text))
                .child(self.icon_button(
                    cx,
                    "dismiss-announcement",
                    Icon::Close,
                    "Dismiss message",
                    move |s, _, _| s.sites.dismissed = Some(gone.clone()),
                )),
        )
    }

    fn waiting(&self) -> AnyElement {
        let t = self.theme();
        let columns = ((self.available - 2. * self.pad()) / 190.).floor().max(2.) as usize;
        column()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .gap(px(24.))
            .children((0..3).map(|_| {
                div()
                    .flex()
                    .gap(px(8.))
                    .children((0..columns).map(|_| div().flex_1().h(px(270.)).bg(rgb(t.raised))))
            }))
            .into_any_element()
    }

    fn sign_in_page(&self, site: Site, cx: &Context<Self>) -> AnyElement {
        let t = self.theme();
        let stay = div()
            .flex()
            .items_center()
            .gap(px(14.))
            .mt(px(22.))
            .child(self.stay_signed_in(site, cx))
            .child(self.tr(settings::STAY))
            .into_any_element();
        let signing = self.settings.changing_account();
        let (title, text, label) = if site == Site::Nh {
            (
                "Sign in to see this list",
                "Your nhentai favorites belong to your account. Searching and reading work without one.",
                "Sign in to nhentai",
            )
        } else {
            (
                "Sign in to open ExHentai",
                "ExHentai has no sign-in of its own. It opens with your E-Hentai account. Koma uses that account only for ExHentai.",
                "Sign in with E-Hentai",
            )
        };
        let mut actions = vec![
            self.button(cx, "site-sign-in", Primary, label, move |s, _, _| {
                s.sign_in(site)
            }),
        ];
        if site == Site::Nh {
            actions.push(self.button(
                cx,
                "site-newest",
                Secondary,
                "Show the newest books",
                move |s, w, c| s.show_feed(site, Feed::Newest, w, c),
            ));
        }
        let message = self.message(cx, title, text, Some(stay), actions);
        if !signing {
            return message;
        }
        column()
            .relative()
            .flex_1()
            .min_h_0()
            .child(column().flex_1().min_h_0().opacity(0.2).child(message))
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .occlude()
                    .flex()
                    .items_end()
                    .justify_center()
                    .pb(px(60.))
                    .gap(px(18.))
                    .text_color(rgb(t.second))
                    .child(
                        div()
                            .h(px(40.))
                            .flex()
                            .items_center()
                            .child(self.tr("Waiting for you to sign in.")),
                    )
                    .child(
                        self.button(cx, "cancel-sign-in", Secondary, "Cancel", |s, _, _| {
                            s.cancel_sign_in()
                        }),
                    ),
            )
            .into_any_element()
    }

    fn no_access(&self, site: Site, cx: &Context<Self>) -> AnyElement {
        let name = self.usage_name(site);
        let text = match name {
            Some(name) => self
                .tr("You are signed in to E-Hentai as {name}, but ExHentai sent back an empty page. New accounts often have to wait before they get access.")
                .replace("{name}", &name),
            None => self
                .tr("You are signed in to E-Hentai, but ExHentai sent back an empty page. New accounts often have to wait before they get access.")
                .to_owned(),
        };
        self.message(
            cx,
            "ExHentai did not open for this account",
            text,
            None,
            vec![
                self.action(
                    cx,
                    "access-again",
                    Primary,
                    Icon::Refresh,
                    "Check again",
                    move |s, _, _| s.check_again(site),
                ),
                self.button(
                    cx,
                    "access-other",
                    Secondary,
                    "Use another account",
                    move |s, _, _| s.sign_in(site),
                ),
            ],
        )
    }

    fn search_other(&mut self, site: Site, w: &mut Window, cx: &mut Context<Self>) {
        let other = if site == Site::Nh { Site::Ex } else { Site::Nh };
        let mut search = Search::new(other);
        search.query = self.query.clone();
        search.filters = self.search_of(site).filters.clone();
        search.filters.hash.clear();
        search.filters.similar = None;
        let known = namespaces_for(Some(other));
        for (tag, _) in &mut search.query.chips {
            if !known.iter().any(|(kind, _)| *kind == tag.kind) {
                tag.kind = "tag".to_owned();
            }
        }
        search.show(other, Feed::Newest);
        self.open_search(other, search, None, w, cx);
    }

    fn stopped(&self, site: Site, cx: &Context<Self>) -> AnyElement {
        self.message(
            cx,
            "You stopped this search",
            "Your search is still here.",
            None,
            vec![self.action(
                cx,
                "stopped-again",
                Primary,
                Icon::Refresh,
                "Search again",
                move |s, _, _| s.retry(site),
            )],
        )
    }

    pub(in crate::ui) fn site_error(&self, error: &str) -> String {
        koma_desktop::catalog::explain(
            error,
            koma_desktop::locale::Locale::from_code(&self.lib.locale),
        )
    }

    fn failed(&self, site: Site, error: String, cx: &Context<Self>) -> AnyElement {
        let other = if site == Site::Nh {
            "Search ExHentai instead"
        } else {
            "Search nhentai instead"
        };
        let mut actions = vec![
            self.action(
                cx,
                "site-retry",
                Primary,
                Icon::Refresh,
                "Try again",
                move |s, _, _| s.retry(site),
            ),
            self.button(cx, "site-other", Secondary, other, move |s, w, c| {
                s.search_other(site, w, c)
            }),
            self.button(
                cx,
                "site-network",
                Secondary,
                "Network settings",
                |s, w, c| {
                    s.setup(w, c);
                    s.settings.section = settings::Section::Network;
                },
            ),
        ];
        if self.catalog.list(site).page().is_some() {
            actions.push(self.button(
                cx,
                "site-dismiss",
                Secondary,
                "Back to the last page",
                move |s, _, _| s.catalog.dismiss(site),
            ));
        }
        self.message(
            cx,
            self.tr("{site} is not answering")
                .replace("{site}", site.name()),
            format!(
                "{} {}",
                self.site_error(&error),
                self.tr("Your search is still here.")
            ),
            None,
            actions,
        )
    }

    fn count_without(&mut self, site: Site, cx: &mut Context<Self>) {
        let search = self.search_of(site).clone();
        if self
            .sites
            .without
            .as_ref()
            .is_some_and(|known| known.search == search)
        {
            return;
        }
        let tries: Vec<_> = (0..search.query.chips.len().min(4))
            .map(|index| {
                let mut less = search.clone();
                less.query.chips.remove(index);
                less.sent(site)
            })
            .collect();
        let counts = vec![None; tries.len()];
        let task = cx.spawn(async move |this, c| {
            for (index, search) in tries.into_iter().enumerate() {
                let found = c
                    .background_executor()
                    .spawn(async move {
                        net::discover(site, search.feed, &search.query, None, &search.asked(site))
                            .map(|page| {
                                page.count
                                    .unwrap_or(ResultCount::Exact(page.rows.len() as u64))
                            })
                            .ok()
                    })
                    .await;
                let kept = this.update(c, |s, c| {
                    if let Some(without) = &mut s.sites.without {
                        without.counts[index] = found;
                    }
                    c.notify();
                });
                if kept.is_err() {
                    return;
                }
            }
        });
        self.sites.without = Some(Without {
            search,
            counts,
            _task: task,
        });
    }

    fn nothing_found(&self, site: Site, cx: &Context<Self>) -> AnyElement {
        let t = self.theme();
        let search = self.search_of(site);
        let counts = self
            .sites
            .without
            .as_ref()
            .filter(|without| without.search == *search)
            .map_or(&[][..], |without| &without.counts);
        let rows = self
            .query
            .chips
            .iter()
            .take(4)
            .enumerate()
            .map(|(index, (tag, out))| {
                let color = tag_color(&tag.kind, t);
                let name = self.tag_label(tag);
                let gone = tag.clone();
                let icon = if *out { Icon::Minus } else { Icon::Plus };
                self.text_trigger(
                    cx,
                    format!("without-{index}"),
                    self.tr("Search without {n}").replace("{n}", &name),
                    move |s, _, _| {
                        s.query.chips.retain(|(tag, _)| *tag != gone);
                        s.submit(site);
                    },
                )
                .h(px(36.))
                .gap(px(10.))
                .text_color(rgb(color))
                .hover(move |d| d.bg(rgb(t.hover)))
                .child(icon.draw(14., color))
                .child(div().min_w_0().truncate().child(name))
                .children(counts.get(index).copied().flatten().map(|count| {
                    div()
                        .flex()
                        .flex_shrink_0()
                        .ml_auto()
                        .gap(px(5.))
                        .text_color(rgb(t.second))
                        .child(self.tr("without it:"))
                        .child(
                            div()
                                .text_color(rgb(t.ink))
                                .child(self.books(number(count) as usize)),
                        )
                }))
            });
        let extra = column()
            .w_full()
            .max_w(px(460.))
            .mt(px(22.))
            .children(rows)
            .into_any_element();
        let (title, text) = if self.query.is_empty() && search.filters == Advanced::default() {
            ("This list is empty", "The site has no books here yet.")
        } else if self.query.chips.is_empty() {
            (
                "No book has all of this",
                "Other words or fewer filters may find something.",
            )
        } else {
            (
                "No book has all of this",
                "Take one word away and there is something to read.",
            )
        };
        self.message(
            cx,
            title,
            text,
            Some(extra),
            vec![
                self.button(
                    cx,
                    "clear-search",
                    Primary,
                    "Clear everything",
                    move |s, w, c| s.clear_search(site, w, c),
                ),
                self.button(
                    cx,
                    "nothing-filters",
                    Secondary,
                    "Clear filters",
                    move |s, w, c| s.clear_filters(site, w, c),
                ),
            ],
        )
    }

    fn empty_page(&self, site: Site, hidden: bool, cx: &Context<Self>) -> AnyElement {
        let list = self.catalog.list(site);
        let mut actions = vec![];
        if list.has_next() {
            actions.push(
                self.button(cx, "empty-next", Primary, "Next page", move |s, _, _| {
                    s.turn_page(site, Move::Next)
                }),
            );
        }
        if hidden {
            actions.push(
                self.button(cx, "empty-rules", Secondary, "Blocked", |s, w, c| {
                    s.setup(w, c);
                    s.settings.section = settings::Section::Blocked;
                }),
            );
        } else {
            actions.push(self.button(
                cx,
                "empty-clear",
                Secondary,
                "Clear filters",
                move |s, w, c| s.clear_filters(site, w, c),
            ));
        }
        let (title, text) = if hidden {
            (
                "Your rules hide every book on this page",
                "Look at the next page or change what is blocked.",
            )
        } else {
            (
                "No book on this page fits your filters",
                "These filters look at one page at a time.",
            )
        };
        self.message(cx, title, text, None, actions)
    }

    fn site_body(
        &mut self,
        site: Site,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Option<Div>, AnyElement, bool) {
        let signing = self.settings.changing_account();
        match self.catalog.list(site).state().clone() {
            _ if signing && self.catalog.list(site).page().is_none() => {
                return (None, self.sign_in_page(site, cx), false);
            }
            SourceState::SignIn => return (None, self.sign_in_page(site, cx), false),
            SourceState::NoAccess => return (None, self.no_access(site, cx), false),
            SourceState::Stopped => return (None, self.stopped(site, cx), false),
            SourceState::Failed(error) => return (None, self.failed(site, error, cx), false),
            _ => {}
        }
        let list = self.catalog.list(site);
        let loading = list.loading();
        let feed = list.search.feed;
        let Some(page) = list.page() else {
            return (Some(self.books_bar(site, cx)), self.waiting(), false);
        };
        if page.rows.is_empty() && !loading {
            if list.no_hits() && page.read.unwrap_or(0) == 0 {
                if self.query.chips.len() > 1 {
                    self.count_without(site, cx);
                }
                return (None, self.nothing_found(site, cx), true);
            }
            let bar = self.books_bar(site, cx);
            return (Some(bar), self.empty_page(site, false, cx), true);
        }
        let rows = page.rows.len();
        let body = if ranked(feed) && self.active.is_none() {
            self.board(site, cx)
        } else {
            let wall = self.wall(w, cx);
            if rows > 0 && self.active.is_none() && self.shelves[self.tab].items.is_empty() {
                self.empty_page(site, true, cx)
            } else {
                wall
            }
        };
        let body = column()
            .flex_1()
            .min_h_0()
            .when(loading, |d| d.opacity(0.5))
            .child(body)
            .into_any_element();
        (Some(self.books_bar(site, cx)), body, true)
    }

    pub(in crate::ui) fn result_read(
        &self,
        g: &Gallery,
        tile: &koma_desktop::wall::Tile,
        layout: Layout,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        if self.place().site() != Some(g.site) || g.pages == 0 || self.active.is_some() {
            return None;
        }
        let book = g.clone();
        let t = self.theme();
        let row = matches!(layout, Layout::List | Layout::Detailed);
        let label = if self.offline(g) {
            "Read"
        } else {
            "Read online"
        };
        let text = !row && tile.width >= 146. && self.tr(label).chars().count() <= 14;
        let left = if row && self.lib.right_cover {
            tile.left + tile.width - 44.
        } else {
            tile.left + 4.
        };
        let top = if row {
            tile.top + (tile.height - 40.) / 2.
        } else {
            tile.top + tile.cover - 46.
        };
        Some(
            self.labeled_trigger(
                format!("result-read-{}", tile.index),
                label,
                !text,
                cx,
                move |s, w, c| s.resume_detail(book.clone(), w, c),
            )
            .absolute()
            .left(px(left))
            .top(px(top))
            .flex()
            .items_center()
            .justify_center()
            .h(px(40.))
            .min_w(px(40.))
            .px(px(9.))
            .gap(px(6.))
            .rounded(px(10.))
            .bg(rgb(t.raised))
            .text_color(rgb(t.ink))
            .hover(move |d| d.bg(rgb(t.selected)))
            .child(Icon::Read.draw(18., t.accent))
            .when(text, |d| d.child(self.tr(label)))
            .into_any_element(),
        )
    }

    pub(in crate::ui) fn render_site(
        &mut self,
        site: Site,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if self.wants_translations() {
            self.load_translations(false, cx);
        }
        if site == Site::Nh && self.sites.directory.open {
            return self.render_tags(cx);
        }
        if !self.settings.changing_account()
            && self.search_of(site).query.public_terms()
            && let Some(request) = self.catalog.wake(site)
        {
            self.send_request(request);
        }
        let favorites = self.search_of(site).feed == Feed::Favorites;
        let hint = match (favorites, site) {
            (true, Site::Nh) => "Search my nhentai favorites",
            (true, _) => "Search my ExHentai favorites",
            _ => self.place().search_hint(),
        };
        self.input
            .update(cx, |input, c| input.set_placeholder(hint, c));
        let open = self.active.is_some();
        let (bar, body, listed) = self.site_body(site, w, cx);
        let list = self.catalog.list(site);
        let locked_out =
            matches!(list.state(), SourceState::SignIn | SourceState::NoAccess) && site == Site::Ex;
        let signing = self.settings.changing_account() && list.page().is_none();
        if locked_out || signing {
            return column()
                .size_full()
                .px(px(self.pad()))
                .pb(px(self.pad()))
                .child(body)
                .into_any_element();
        }
        let t = self.theme();
        let end = if open {
            let sentence = self.sentence(self.search_of(site));
            vec![
                div()
                    .max_w(px(420.))
                    .truncate()
                    .text_color(rgb(t.accent))
                    .child(sentence)
                    .into_any_element(),
                self.drop_word(
                    cx,
                    "book-filters",
                    "Filters",
                    self.filters_open(),
                    |s, w, c| s.toggle_layer(FILTERS, w, c),
                ),
                div()
                    .w(px(150.))
                    .min_w_0()
                    .text_right()
                    .truncate()
                    .child(self.count_label(site))
                    .into_any_element(),
            ]
        } else {
            self.save_row(site, cx)
        };
        let query = self.query_line(cx, self.token_row(site, cx), self.input.clone(), end);
        let narrow = self.narrow();
        let mut top = column().flex_shrink_0().px(px(self.pad())).child(query);
        if !open {
            top = top.child(if narrow {
                self.narrow_facets(site, cx)
            } else {
                self.facet_rows(site, cx)
            });
            if favorites {
                top = top.child(self.favorites_row(site, cx));
            }
            top = top.children(self.announcement(site, cx)).children(bar);
        }
        let below = tabs::STRIP
            + if open {
                50.
            } else if narrow {
                QUERY + 50.
            } else {
                FACETS
            };
        let menu = tabs::STRIP + if open { 50. } else { QUERY };
        let padded = !listed || self.catalog.items(site).is_empty();
        let boarded = ranked(self.search_of(site).feed) && !open;
        let hints = self.hint_panel(menu, cx);
        let filters = self.filters_panel(site, below, cx);
        let saved = self.saved_menu(site, menu, cx);
        column()
            .relative()
            .size_full()
            .child(self.tab_strip(site, w, cx))
            .child(top)
            .child(
                column()
                    .flex_1()
                    .min_h_0()
                    .when(padded || boarded, |d| d.px(px(self.pad())))
                    .when(padded, |d| d.pb(px(16.)))
                    .child(body),
            )
            .children(self.site_pager(site, cx).filter(|_| listed && !open))
            .children(hints)
            .children(filters)
            .children(saved)
            .children(self.moves_layer(site, cx))
            .children(self.sent_layer(site, menu, cx))
            .into_any_element()
    }
}
