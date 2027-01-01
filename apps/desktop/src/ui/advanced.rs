use super::*;
use crate::ui::{discover::today, shell::FILTERS};
use ButtonKind::*;
use koma_desktop::catalog::{Day, age_days};
use net::advanced::{Translations, file_hash, upload_for_similarity};
use std::cell::RefCell;

const NESTED: &str = "filters-";
const UPLOADERS: usize = 60;

type TranslatedHints = (Query, bool, Vec<(Tag, u8)>);

pub(super) struct Panel {
    lookup: Option<Task<()>>,
    exact_file: bool,
    uploaders: Vec<String>,
    translations: Option<Translations>,
    loading: bool,
    attempted: bool,
    hints: RefCell<Option<TranslatedHints>>,
    error: String,
}

impl Panel {
    pub(super) fn new() -> Self {
        Self {
            lookup: None,
            exact_file: false,
            uploaders: vec![],
            translations: None,
            loading: false,
            attempted: false,
            hints: RefCell::new(None),
            error: String::new(),
        }
    }
}

fn stepped(value: Option<u32>, delta: i32, step: u32) -> Option<u32> {
    let next = i64::from(value.unwrap_or(0)) + i64::from(delta) * i64::from(step);
    u32::try_from(next).ok().filter(|next| *next > 0)
}

fn day_of(age: &str) -> Option<Day> {
    age_days(age).map(|days| Day::from_number(today().number() - days))
}

fn age_of(day: Day) -> String {
    format!("{}d", (today().number() - day.number()).max(1))
}

pub(super) fn day_label(day: Day, s: &Desk) -> String {
    format!("{} {} {}", day.day, s.tr(day.month_name()), day.year)
}

impl Desk {
    pub(super) fn translation_ready(&self) -> bool {
        self.advanced.translations.is_some()
    }

    pub(super) fn wants_translations(&self) -> bool {
        self.lib.chinese_tags && !self.advanced.attempted
    }

    pub(super) fn load_translations(&mut self, update: bool, cx: &mut Context<Self>) {
        if self.advanced.loading {
            return;
        }
        self.advanced.loading = true;
        self.advanced.attempted = true;
        self.advanced.error.clear();
        let path = root().join("tag-translations.json");
        let task = cx.background_spawn(async move {
            if update {
                Translations::update(&path)
            } else {
                Translations::load(&path).or_else(|_| Translations::update(&path))
            }
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |s, cx| {
                s.advanced.loading = false;
                match result {
                    Ok(names) => {
                        s.advanced.translations = Some(names);
                        s.advanced.hints.replace(None);
                    }
                    Err(_) => {
                        s.advanced.error = s
                            .tr("The Chinese tag names could not be loaded. Try again later.")
                            .to_owned();
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn translated_hints(&self) -> Vec<(Tag, u8)> {
        let Some(names) = self
            .advanced
            .translations
            .as_ref()
            .filter(|_| self.lib.chinese_tags)
        else {
            return vec![];
        };
        let mut cache = self.advanced.hints.borrow_mut();
        if let Some((query, first, hits)) = cache.as_ref()
            && *query == self.query
            && *first == self.lib.chinese_first
        {
            return hits.clone();
        }
        let hits = names.scores(&self.query, self.lib.chinese_first);
        *cache = Some((self.query.clone(), self.lib.chinese_first, hits.clone()));
        hits
    }

    pub(super) fn history_label(&self, query: &Query) -> String {
        let names = self.advanced.translations.as_ref().filter(|_| {
            self.lib.discovery.translate_history
                && !matches!(query.source, Some(Site::Nh | Site::Local))
        });
        let mut shown = query.clone();
        shown.source = None;
        if let Some(names) = names {
            for (tag, _) in &mut shown.chips {
                if let Some(name) = names.label(tag) {
                    tag.name = format!("{} {name}", tag.name);
                }
            }
        }
        shown.label()
    }

    pub(super) fn tag_label(&self, tag: &Tag) -> String {
        let site = self.active.as_ref().map(|g| g.site).or(self.place().site());
        self.advanced
            .translations
            .as_ref()
            .filter(|_| self.lib.chinese_tags && site != Some(Site::Nh))
            .and_then(|names| names.label(tag))
            .map_or_else(|| tag.name.clone(), |name| format!("{} {name}", tag.name))
    }

    pub(super) fn filters_open(&self) -> bool {
        self.layer
            .as_ref()
            .is_some_and(|open| &**open == FILTERS || open.starts_with(NESTED))
    }

    fn find_picture(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let exact = self.advanced.exact_file;
        self.advanced.error.clear();
        self.advanced.lookup = Some(cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    if exact {
                        file_hash(&path)
                    } else {
                        upload_for_similarity(Site::Ex, &path)
                    }
                })
                .await;
            let _ = this.update(cx, |s, cx| {
                s.advanced.lookup = None;
                match result {
                    Ok(hash) => {
                        s.catalog.list_mut(Site::Ex).search.feed = net::Feed::Newest;
                        s.change_filters(Site::Ex, cx, |a| {
                            a.hash = hash;
                            a.similar = (!exact).then_some(Site::Ex);
                        });
                    }
                    Err(error) => s.advanced.error = error.to_string(),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn choose_picture(&mut self, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(self.tr("Choose a picture").into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = chosen.await
                && let Some(path) = paths.into_iter().next()
            {
                let _ = this.update(cx, |s, cx| s.find_picture(path, cx));
            }
        })
        .detach();
    }

    fn set_scope(
        &mut self,
        site: Site,
        scope: SearchScope,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let notes = SearchScope::Notes;
        if self.private(site) != (scope == notes) {
            self.query.text.clear();
            self.input.update(cx, |input, c| input.set("", w, c));
        }
        if scope == notes {
            self.catalog
                .list_mut(site)
                .search
                .show(site, net::Feed::Favorites);
        }
        self.change_filters(site, cx, |a| {
            a.scope = scope;
            if scope != SearchScope::Tags {
                a.power = TagPower::Active;
                a.namespace.clear();
                a.exact = false;
            }
        });
    }

    fn nested(
        &self,
        cx: &Context<Self>,
        name: &'static str,
        label: impl Caption,
        items: Vec<MenuItem>,
    ) -> AnyElement {
        let id = format!("{NESTED}{name}");
        let key = id.clone();
        let button = self.dropdown(
            cx,
            id.clone(),
            label,
            self.layer_open(&id),
            move |s, w, c| s.toggle_layer(key.clone(), w, c),
        );
        self.under(cx, button, &id, 240., false, items)
    }

    pub(super) fn under(
        &self,
        cx: &Context<Self>,
        button: AnyElement,
        id: &str,
        width: f32,
        right: bool,
        items: Vec<MenuItem>,
    ) -> AnyElement {
        let open = self.layer_open(id);
        div()
            .relative()
            .flex_shrink_0()
            .child(button)
            .when(open, |d| {
                let panel = self
                    .popover(Some(width), self.menu(cx, format!("{id}-menu"), items))
                    .rounded(px(12.))
                    .border_1()
                    .border_color(rgb(self.theme().rule))
                    .overflow_hidden();
                let anchor = if right {
                    anchored().anchor(Anchor::TopRight)
                } else {
                    anchored().anchor(Anchor::TopLeft)
                };
                d.child(
                    div()
                        .absolute()
                        .top(px(38.))
                        .w(px(0.))
                        .when(right, |d| d.right_0())
                        .when(!right, |d| d.left_0())
                        .child(
                            deferred(anchor.snap_to_window_with_margin(px(8.)).child(panel))
                                .with_priority(3),
                        ),
                )
            })
            .into_any_element()
    }

    fn choice(
        site: Site,
        id: String,
        label: impl Caption,
        on: bool,
        change: impl Fn(&mut Advanced) + 'static,
    ) -> MenuItem {
        MenuItem::new(id, label, move |s, _, c| {
            s.change_filters(site, c, &change);
            s.layer = Some(FILTERS.into());
        })
        .on(on)
    }

    fn date_choice(&self, site: Site, newer: bool, cx: &Context<Self>) -> AnyElement {
        let a = &self.search_of(site).filters;
        let (name, age) = if newer {
            ("from", &a.newer)
        } else {
            ("until", &a.older)
        };
        let id = format!("{NESTED}{name}");
        let day = day_of(age);
        let label = day.map_or_else(
            || self.tr(if newer { "Any time" } else { "Today" }).to_owned(),
            |day| day_label(day, self),
        );
        let open = self.layer_open(&id);
        let key = id.clone();
        let button = self.dropdown(cx, id.clone(), label, open, move |s, w, c| {
            s.set_month(day);
            s.toggle_layer(key.clone(), w, c)
        });
        div()
            .relative()
            .flex_shrink_0()
            .child(button)
            .when(open, |d| {
                d.child(
                    deferred(
                        self.calendar(cx, &id, day, move |s, day, _, c| {
                            s.change_filters(site, c, |a| {
                                let age = age_of(day);
                                if newer {
                                    a.newer = age;
                                } else {
                                    a.older = age;
                                }
                                let days = |age: &str| age_days(age).unwrap_or(0);
                                if !a.newer.is_empty() && days(&a.newer) <= days(&a.older) {
                                    if newer {
                                        a.older.clear();
                                    } else {
                                        a.newer.clear();
                                    }
                                }
                            });
                            s.layer = Some(FILTERS.into());
                        })
                        .absolute()
                        .top(px(38.))
                        .left_0(),
                    )
                    .with_priority(2),
                )
            })
            .into_any_element()
    }

    fn search_in(&self, site: Site, cx: &Context<Self>) -> Div {
        use SearchScope::*;
        let a = &self.search_of(site).filters;
        let scope = a.scope;
        let pick = |id: &'static str, label: &'static str, on: bool, to: SearchScope| {
            self.check(cx, id, label, on, move |s, w, c| {
                s.set_scope(site, to, w, c)
            })
        };
        let titles = matches!(scope, Anywhere | Title);
        let tags = matches!(scope, Anywhere | Tags);
        let mut rows = vec![];
        if site == Site::Nh {
            rows.push(pick(
                "in-tags",
                "Tags only",
                scope == Tags,
                if scope == Tags { Anywhere } else { Tags },
            ));
        } else {
            rows.push(pick(
                "in-titles",
                "Titles",
                titles,
                match scope {
                    Anywhere => Tags,
                    Tags | Title => Anywhere,
                    _ => Title,
                },
            ));
            rows.push(pick(
                "in-tags",
                "Tags",
                tags,
                match scope {
                    Anywhere => Title,
                    Tags | Title => Anywhere,
                    _ => Tags,
                },
            ));
            rows.push(pick(
                "in-descriptions",
                "Descriptions",
                scope == Description,
                if scope == Description {
                    Anywhere
                } else {
                    Description
                },
            ));
            let down = a.power == TagPower::Downvoted;
            rows.push(self.check(
                cx,
                "in-voted-down",
                "Tags voted down",
                down,
                move |s, w, c| {
                    s.set_scope(site, if down { Anywhere } else { Tags }, w, c);
                    if !down {
                        s.change_filters(site, c, |a| a.power = TagPower::Downvoted);
                    }
                },
            ));
            rows.push(pick(
                "in-notes",
                "My favorite notes",
                scope == Notes,
                if scope == Notes { Anywhere } else { Notes },
            ));
            if scope == Tags {
                rows.push(self.check(
                    cx,
                    "whole-tags",
                    "Whole tags only",
                    a.exact,
                    move |s, _, c| s.change_filters(site, c, |a| a.exact = !a.exact),
                ));
            }
        }
        rows.push(self.check(
            cx,
            "leave-out",
            "Leave out these words",
            a.exclude,
            move |s, _, c| s.change_filters(site, c, |a| a.exclude = !a.exclude),
        ));
        self.filter_column("Search in").children(rows)
    }

    fn filter_column(&self, label: &'static str) -> Div {
        column().child(heading(label, 18.).mb(px(10.)))
    }

    fn only_show(&self, site: Site, cx: &Context<Self>) -> Div {
        let a = &self.search_of(site).filters;
        let flag = |id: &'static str, label: &'static str, on: bool, change: fn(&mut Advanced)| {
            self.check(cx, id, label, on, move |s, _, c| {
                s.change_filters(site, c, change)
            })
        };
        self.filter_column("Only show")
            .child(flag(
                "with-torrent",
                "Books with a torrent",
                a.torrent,
                |a| a.torrent = !a.torrent,
            ))
            .child(flag("deleted-too", "Deleted books too", a.expunged, |a| {
                a.expunged = !a.expunged
            }))
            .child(flag(
                "rated-two",
                "Rated 2 and up",
                a.rating == Some(2),
                |a| a.rating = if a.rating == Some(2) { None } else { Some(2) },
            ))
            .child(div().h(px(12.)))
            .child(flag(
                "my-languages",
                "My language filter",
                !a.ignore_language,
                |a| a.ignore_language = !a.ignore_language,
            ))
            .child(flag(
                "my-uploaders",
                "My uploader filter",
                !a.ignore_uploader,
                |a| a.ignore_uploader = !a.ignore_uploader,
            ))
            .child(flag("my-tags", "My tag filter", !a.ignore_tags, |a| {
                a.ignore_tags = !a.ignore_tags
            }))
    }

    fn uploader_choice(&self, site: Site, cx: &Context<Self>) -> AnyElement {
        let chosen = self
            .query
            .chips
            .iter()
            .find(|(tag, out)| tag.kind == "uploader" && !out)
            .map(|(tag, _)| tag.name.clone());
        let pick = |name: Option<String>, on: bool| {
            let label = name.clone().unwrap_or_else(|| self.tr("Anyone").to_owned());
            MenuItem::new(
                format!("uploader-{}", name.as_deref().unwrap_or_default()),
                label,
                move |s, _, c| {
                    s.query
                        .chips
                        .retain(|(tag, out)| tag.kind != "uploader" || *out);
                    if let Some(name) = &name {
                        s.query.add(Tag::new("uploader", name), false);
                    }
                    s.search_soon(site, c);
                    s.layer = Some(FILTERS.into());
                },
            )
            .on(on)
        };
        let mut items = vec![pick(None, chosen.is_none())];
        items.extend(
            self.advanced
                .uploaders
                .iter()
                .map(|name| pick(Some(name.clone()), chosen.as_ref() == Some(name))),
        );
        let id = format!("{NESTED}uploader");
        let open = self.layer_open(&id);
        let label = chosen.unwrap_or_else(|| self.tr("Anyone").to_owned());
        let key = id.clone();
        let button = self.dropdown(cx, id.clone(), label, open, move |s, w, c| {
            s.collect_uploaders(site);
            s.toggle_layer(key.clone(), w, c);
        });
        self.under(cx, button, &id, 260., false, items)
    }

    fn collect_uploaders(&mut self, site: Site) {
        let mut seen = HashSet::new();
        self.advanced.uploaders = self
            .catalog
            .items(site)
            .iter()
            .chain(self.lib.entries.iter().filter(|g| g.site == site))
            .flat_map(|g| &g.tags)
            .filter(|tag| tag.kind == "uploader" && seen.insert(tag.name.as_str()))
            .take(UPLOADERS)
            .map(|tag| tag.name.clone())
            .collect();
    }

    fn number_range(
        &self,
        cx: &Context<Self>,
        site: Site,
        id: &'static str,
        range: (Option<u32>, Option<u32>),
        step: u32,
        set: fn(&mut Advanced, Option<u32>, Option<u32>),
    ) -> Div {
        let t = self.theme();
        let shown = |value: Option<u32>| {
            value.map_or_else(
                || self.tr("Any").to_owned(),
                |value| frame::grouped(value as usize),
            )
        };
        div()
            .flex()
            .items_center()
            .child(self.stepper(
                cx,
                format!("{id}-least"),
                shown(range.0),
                move |s, delta, _, c| {
                    let least = stepped(range.0, delta, step);
                    let most = range.1.map(|most| most.max(least.unwrap_or(0)));
                    s.change_filters(site, c, |a| set(a, least, most));
                },
            ))
            .child(
                div()
                    .mx(px(10.))
                    .text_color(rgb(t.second))
                    .child(self.tr("to")),
            )
            .child(self.stepper(
                cx,
                format!("{id}-most"),
                shown(range.1),
                move |s, delta, _, c| {
                    let from = range.1.or(range.0);
                    let most =
                        stepped(from, delta, step).filter(|_| range.1.is_some() || delta > 0);
                    let least = range.0.map(|least| least.min(most.unwrap_or(least)));
                    s.change_filters(site, c, |a| set(a, least, most));
                },
            ))
    }

    fn exact_column(&self, site: Site, cx: &Context<Self>) -> Div {
        let t = self.theme();
        let search = self.search_of(site);
        let a = &search.filters;
        let line = |label: &'static str, control: AnyElement| {
            div()
                .flex()
                .items_center()
                .min_h(px(46.))
                .child(
                    div()
                        .w(px(112.))
                        .flex_shrink_0()
                        .text_color(rgb(t.second))
                        .child(self.tr(label)),
                )
                .child(control)
        };
        let pages = self.number_range(
            cx,
            site,
            "exact-pages",
            (a.min_pages, a.max_pages),
            5,
            |a, least, most| {
                a.min_pages = least;
                a.max_pages = most;
                if let Some(least) = least
                    && !valid_eh_page_range(a.min_pages, a.max_pages)
                {
                    a.max_pages = Some(least + 20);
                }
            },
        );
        let dates = div()
            .flex()
            .items_center()
            .child(self.date_choice(site, true, cx))
            .child(
                div()
                    .mx(px(10.))
                    .text_color(rgb(t.second))
                    .child(self.tr("to")),
            )
            .child(self.date_choice(site, false, cx));
        let mut list = self
            .filter_column("Exact")
            .child(line("Pages", pages.into_any_element()));
        list = list.child(line("Added", dates.into_any_element()));
        if site == Site::Nh {
            let range = self.number_range(
                cx,
                site,
                "exact-favorites",
                (a.min_favorites, a.max_favorites),
                100,
                |a, least, most| {
                    a.min_favorites = least;
                    a.max_favorites = most;
                },
            );
            list = list.child(line("Favorited", range.into_any_element()));
        } else {
            list = list.child(line("Uploader", self.uploader_choice(site, cx)));
            let strengths = [
                (TagPower::Active, "Any"),
                (TagPower::Weak, "Weak"),
                (TagPower::Downvoted, "Voted down"),
            ];
            let strength = strengths
                .iter()
                .find(|(power, _)| *power == a.power)
                .map_or("Any", |(_, label)| *label);
            let items = strengths
                .map(|(power, label)| {
                    Self::choice(
                        site,
                        format!("strength-{power:?}"),
                        label,
                        a.power == power,
                        move |a| {
                            a.power = power;
                            if power != TagPower::Active {
                                a.scope = SearchScope::Tags;
                                a.exclude &= power != TagPower::Weak;
                            }
                        },
                    )
                })
                .into();
            list = list.child(line(
                "Tag strength",
                self.nested(cx, "strength", strength, items),
            ));
        }
        if a.scope == SearchScope::Tags {
            let kinds = namespaces_for(Some(site));
            let label = kinds
                .iter()
                .find(|(kind, _)| *kind == a.namespace)
                .map_or("Any", |(_, label)| *label);
            let mut items = vec![Self::choice(
                site,
                "tag-kind-any".into(),
                "Any",
                a.namespace.is_empty(),
                |a| a.namespace.clear(),
            )];
            items.extend(kinds.iter().map(|&(kind, label)| {
                Self::choice(
                    site,
                    format!("tag-kind-{kind}"),
                    label,
                    a.namespace == kind,
                    move |a| a.namespace = kind.to_owned(),
                )
            }));
            list = list.child(line("Kind of tag", self.nested(cx, "kind", label, items)));
        }
        let statuses = LanguageStatus::ALL
            .into_iter()
            .filter(|status| site == Site::Ex || *status != LanguageStatus::Rewrite)
            .map(|status| {
                Self::choice(
                    site,
                    format!("status-{status:?}"),
                    status.label(),
                    a.language_status == status,
                    move |a| a.language_status = status,
                )
            })
            .collect();
        list = list.child(line(
            "Translation",
            self.nested(cx, "status", a.language_status.label(), statuses),
        ));
        if site == Site::Ex {
            list = list.child(line("Tag names", self.tag_names(cx)));
        }
        list.child(line("A clicked tag", self.click_choice(cx)))
    }

    fn tag_names(&self, cx: &Context<Self>) -> AnyElement {
        let label = if self.advanced.loading {
            "Loading…"
        } else if self.lib.chinese_tags {
            "English and Chinese"
        } else {
            "English"
        };
        let pick = |id: &'static str, label: &'static str, chinese: bool| {
            MenuItem::new(id, label, move |s, _, c| {
                s.lib.chinese_tags = chinese;
                if s.wants_translations() {
                    s.load_translations(false, c);
                }
                s.save();
                s.layer = Some(FILTERS.into());
            })
            .on(self.lib.chinese_tags == chinese)
        };
        let items = vec![
            pick("names-english", "English", false),
            pick("names-chinese", "English and Chinese", true),
            MenuItem::rule(),
            MenuItem::new("names-first", "Chinese matches first", |s, _, _| {
                s.lib.chinese_first = !s.lib.chinese_first;
                s.save();
                s.layer = Some(FILTERS.into());
            })
            .on(self.lib.chinese_first),
            MenuItem::new(
                "names-update",
                "Load the newest Chinese names",
                |s, _, c| {
                    s.load_translations(true, c);
                    s.layer = Some(FILTERS.into());
                },
            ),
        ];
        self.nested(cx, "names", label, items)
    }

    fn click_choice(&self, cx: &Context<Self>) -> AnyElement {
        let choices = [
            (Inherit::None, "Starts a new search"),
            (Inherit::Filters, "Keeps the filters"),
            (Inherit::All, "Keeps the whole search"),
        ];
        let now = self.lib.discovery.inherit;
        let label = choices
            .iter()
            .find(|(inherit, _)| *inherit == now)
            .map_or("Starts a new search", |(_, label)| *label);
        let items = choices
            .map(|(inherit, label)| {
                MenuItem::new(format!("click-{inherit:?}"), label, move |s, _, _| {
                    s.lib.discovery.inherit = inherit;
                    s.save();
                    s.layer = Some(FILTERS.into());
                })
                .on(now == inherit)
            })
            .into();
        self.nested(cx, "click", label, items)
    }

    fn picture_column(&self, site: Site, cx: &Context<Self>) -> Div {
        let t = self.theme();
        let a = &self.search_of(site).filters;
        let busy = self.advanced.lookup.is_some();
        let text = if busy {
            "Looking for this picture…"
        } else if a.hash.is_empty() {
            "Drop a page or cover here"
        } else {
            "Books with your picture are shown"
        };
        let labels = ["Similar", "Exact file"].map(|label| SharedString::from(self.tr(label)));
        self.filter_column("Find by picture")
            .child(
                div()
                    .id("picture-drop")
                    .h(px(132.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .border(px(1.5))
                    .border_dashed()
                    .border_color(rgb(t.edge))
                    .text_color(rgb(t.second))
                    .drag_over::<ExternalPaths>(move |d, _, _, _| d.border_color(rgb(t.accent)))
                    .on_drop(cx.listener(|s, paths: &ExternalPaths, _, c| {
                        c.stop_propagation();
                        if let Some(path) = paths.paths().first() {
                            s.find_picture(path.clone(), c);
                        }
                    }))
                    .child(self.tr(text))
                    .child(if busy {
                        self.button(cx, "stop-picture", Accent, "Cancel", |s, _, _| {
                            s.advanced.lookup = None
                        })
                    } else if a.hash.is_empty() {
                        self.button(
                            cx,
                            "choose-picture",
                            Accent,
                            "Choose a picture",
                            |s, _, c| s.choose_picture(c),
                        )
                    } else {
                        self.button(cx, "forget-picture", Accent, "Remove", move |s, _, c| {
                            s.change_filters(site, c, |a| {
                                a.hash.clear();
                                a.similar = None;
                            })
                        })
                    }),
            )
            .child(div().mt(px(12.)).flex().child(self.segmented(
                cx,
                "picture-kind",
                &labels,
                usize::from(self.advanced.exact_file),
                |s, index, _, _| s.advanced.exact_file = index == 1,
            )))
    }

    pub(super) fn filters_panel(
        &self,
        site: Site,
        top: f32,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        if !self.filters_open() {
            return None;
        }
        let t = self.theme();
        let narrow = self.narrow();
        let width = self.available - 2. * self.pad();
        let fixed = |child: Div, size: f32| child.when(!narrow, |d| d.w(px(size)).flex_shrink_0());
        let mut columns = div()
            .flex()
            .flex_wrap()
            .gap_x(px(44.))
            .gap_y(px(24.))
            .child(fixed(self.search_in(site, cx), 200.));
        if site == Site::Ex {
            columns = columns
                .child(fixed(self.only_show(site, cx), 230.))
                .child(self.exact_column(site, cx).flex_1().min_w(px(360.)))
                .child(fixed(self.picture_column(site, cx), 250.));
        } else {
            columns = columns.child(self.exact_column(site, cx).flex_1().min_w(px(360.)));
        }
        let show = self.show_label(site);
        let body = div()
            .id("filters-body")
            .max_h(px((self.viewport.1 - top - 100.).max(240.)))
            .overflow_y_scroll()
            .px(px(28.))
            .pt(px(28.))
            .pb(px(22.))
            .on_any_mouse_down(cx.listener(|s, _, _, c| {
                if !s.layer_open(FILTERS) {
                    s.pressed_layer = s.layer.replace(FILTERS.into());
                    c.notify();
                }
            }))
            .child(columns)
            .when(!self.advanced.error.is_empty(), |d| {
                d.child(
                    div()
                        .mt(px(12.))
                        .text_color(rgb(t.coral))
                        .child(self.advanced.error.clone()),
                )
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(26.))
                    .mt(px(20.))
                    .pt(px(18.))
                    .border_t_1()
                    .border_color(rgb(t.rule))
                    .child(self.button(cx, "filters-done", Primary, show, |s, w, c| {
                        s.close_layer(w, c);
                    }))
                    .child(self.button(
                        cx,
                        "clear-filters",
                        Secondary,
                        "Clear these filters",
                        move |s, w, c| s.clear_filters(site, w, c),
                    )),
            );
        let panel = self
            .popover(Some(width), body)
            .id("filters-panel")
            .role(Role::Dialog)
            .aria_label(self.tr("More filters"))
            .absolute()
            .top(px(top))
            .left(px(self.pad()));
        Some(deferred(panel).into_any_element())
    }

    pub(super) fn clear_filters(&mut self, site: Site, w: &mut Window, cx: &mut Context<Self>) {
        if self.private(site) {
            self.query.text.clear();
            self.input.update(cx, |input, c| input.set("", w, c));
        }
        self.advanced.lookup = None;
        self.advanced.error.clear();
        self.change_filters(site, cx, |a| {
            *a = Advanced {
                order: a.order,
                ..Advanced::default()
            }
        });
    }
}
