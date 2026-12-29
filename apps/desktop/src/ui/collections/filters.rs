use super::*;

const CLEAR: &str = "clear-history";
const LANGUAGES_SHOWN: usize = 5;
const FOLDER_ROW: f32 = 398.;
const FOLDER_GAP: f32 = 32.;

impl Desk {
    fn change_library(&mut self, change: impl FnOnce(&mut Self)) {
        change(self);
        self.shelves[self.tab].reset();
    }

    pub(super) fn clear_library_filters(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let folder = self.collections.narrow.folder.take();
        self.collections.narrow = Narrow {
            folder: folder.filter(|_| self.tab == FOLDERS),
            ..Narrow::default()
        };
        self.restore_query(Query::default(), w, cx);
    }

    fn shelf_words(&self, facets: &Facets, cx: &Context<Self>) -> Vec<AnyElement> {
        let counts = &facets.shelves;
        let word = |id: &'static str, label: &'static str, count: usize, tab, reading: bool| {
            let on = self.tab == tab && (tab != 2 || self.collections.reading == reading);
            self.word(cx, id, label, Some(count), on, move |s, w, c| {
                s.collections.narrow.folder = None;
                s.collections.reading = reading;
                s.visit(tab, w, c);
                s.shelves[tab].reset();
            })
        };
        vec![
            word(
                "shelf-all",
                "All",
                counts[LibraryView::Library as usize],
                2,
                false,
            ),
            word(
                "shelf-reading",
                "Reading",
                counts[LibraryView::Reading as usize],
                2,
                true,
            ),
            word(
                "shelf-favorites",
                "Favorites",
                counts[LibraryView::Favorites as usize],
                5,
                false,
            ),
            word(
                "shelf-later",
                "Read later",
                counts[LibraryView::Later as usize],
                6,
                false,
            ),
            word(
                "shelf-history",
                "History",
                counts[LibraryView::History as usize],
                HISTORY,
                false,
            ),
            word(
                "shelf-folders",
                "Folders",
                facets.folders.len(),
                FOLDERS,
                false,
            ),
        ]
    }

    fn language_words(&self, facets: &Facets, limit: usize, cx: &Context<Self>) -> Vec<AnyElement> {
        let chosen = |slug: &str| self.collections.narrow.languages.iter().any(|l| l == slug);
        facets
            .languages
            .iter()
            .enumerate()
            .filter(|(at, (slug, _))| *at < limit || chosen(slug))
            .map(|(_, (slug, count))| {
                let on = chosen(slug);
                let picked = slug.clone();
                let label = LANGUAGES
                    .iter()
                    .find(|(known, _)| known == slug)
                    .map_or_else(|| slug.clone(), |(_, label)| self.tr(label).to_owned());
                self.word(
                    cx,
                    format!("language-{slug}"),
                    label,
                    Some(*count),
                    on,
                    move |s, _, _| {
                        s.change_library(|s| {
                            toggle(&mut s.collections.narrow.languages, picked.clone())
                        })
                    },
                )
            })
            .collect()
    }

    fn source_words(&self, facets: &Facets, cx: &Context<Self>) -> Vec<AnyElement> {
        let source = self.query.source;
        let choose = |id: String, label: &'static str, count, site: Option<Site>| {
            self.word(cx, id, label, count, source == site, move |s, _, _| {
                s.change_library(|s| s.query.source = site)
            })
        };
        let mut words = vec![choose("from-anywhere".into(), "Anywhere", None, None)];
        words.extend(facets.sources.iter().map(|(site, count)| {
            let label = if *site == Site::Local {
                this_device()
            } else {
                site.name()
            };
            choose(format!("from-{site:?}"), label, Some(*count), Some(*site))
        }));
        words
    }

    fn state_words(&self, facets: &Facets, cx: &Context<Self>) -> Vec<AnyElement> {
        ReadState::ALL
            .into_iter()
            .zip(facets.states)
            .map(|(state, count)| {
                self.word(
                    cx,
                    format!("status-{state:?}"),
                    state.label(),
                    (state != ReadState::Any).then_some(count),
                    self.collections.narrow.state == state,
                    move |s, _, _| s.change_library(|s| s.collections.narrow.state = state),
                )
            })
            .collect()
    }

    fn more_words(&self, facets: &Facets, cx: &Context<Self>) -> Vec<Div> {
        let t = self.theme();
        let translations = LanguageStatus::ALL
            .into_iter()
            .zip(facets.translations)
            .map(|(status, count)| {
                self.word(
                    cx,
                    format!("translation-{status:?}"),
                    status.label(),
                    (status != LanguageStatus::Any).then_some(count),
                    self.collections.narrow.translation == status,
                    move |s, _, _| s.change_library(|s| s.collections.narrow.translation = status),
                )
            })
            .collect();
        let tags = |exclude: bool| -> Vec<AnyElement> {
            facets
                .tags
                .iter()
                .map(|(tag, count)| {
                    let on = self
                        .query
                        .chips
                        .iter()
                        .any(|(chip, without)| chip == tag && *without == exclude);
                    let picked = tag.clone();
                    self.word(
                        cx,
                        format!(
                            "{}-{}:{}",
                            if exclude { "without" } else { "with" },
                            tag.kind,
                            tag.name
                        ),
                        self.tag_label(tag),
                        (!exclude).then_some(*count),
                        on,
                        move |s, _, _| {
                            s.change_library(|s| {
                                s.query.chips.retain(|(chip, _)| *chip != picked);
                                if !on {
                                    s.query.add(picked.clone(), exclude);
                                }
                            })
                        },
                    )
                })
                .collect()
        };
        let mut rows = vec![word_row("Translation", translations, t)];
        if !facets.tags.is_empty() {
            rows.push(word_row("With tags", tags(false), t));
            rows.push(word_row("Without", tags(true), t));
        }
        rows
    }

    fn library_filters(&self, cx: &Context<Self>) -> Div {
        let t = self.theme();
        let facets = &self.shelves[self.tab].facets;
        let more = self.layer_open(shell::FILTERS);
        let drop = |label: &'static str| {
            self.drop_word(cx, "library-filters", label, more, |s, w, c| {
                s.toggle_layer(shell::FILTERS, w, c)
            })
        };
        let limit = if more { usize::MAX } else { LANGUAGES_SHOWN };
        let languages = self.language_words(facets, limit, cx);
        let left = (!languages.is_empty()).then(|| word_row("Language", languages, t));
        let source = word_row("From", self.source_words(facets, cx), t);
        let mut states = self.state_words(facets, cx);
        let extra = if more {
            self.more_words(facets, cx)
        } else {
            vec![]
        };
        let page = column()
            .id("library-filter-rows")
            .flex_shrink_0()
            .when(more, |d| {
                d.max_h(px(self.viewport.1 * 0.5)).overflow_y_scroll()
            });
        if self.narrow() {
            let shelves = div()
                .flex()
                .flex_wrap()
                .items_center()
                .min_h(px(52.))
                .py(px(10.))
                .gap_x(px(16.))
                .children(self.shelf_words(facets, cx))
                .child(drop("Filters"));
            return column().flex_shrink_0().child(shelves).when(more, |d| {
                d.child(
                    page.children(left)
                        .child(source)
                        .child(word_row("Status", states, t))
                        .children(extra),
                )
            });
        }
        states.push(drop("More"));
        let shelves = word_row("Shelf", self.shelf_words(facets, cx), t);
        column().flex_shrink_0().child(
            page.child(super::super::facets(
                [shelves].into_iter().chain(left).collect(),
                vec![source, word_row("Status", states, t)],
                false,
            ))
            .children(extra),
        )
    }

    pub(super) fn library_sentence(&self) -> String {
        let narrow = &self.collections.narrow;
        let shelf = match (self.tab, self.collections.reading) {
            (2, true) => Some("Reading"),
            (HISTORY, _) => Some("History"),
            (5, _) => Some("Favorites"),
            (6, _) => Some("Read later"),
            _ => None,
        };
        let mut parts: Vec<String> = shelf
            .map(|name| self.tr(name).to_owned())
            .into_iter()
            .collect();
        if self.tab == FOLDERS {
            parts.extend(narrow.folder.as_deref().map(|name| self.folder_name(name)));
        }
        if !narrow.languages.is_empty() {
            let names: Vec<_> = narrow
                .languages
                .iter()
                .map(|slug| {
                    LANGUAGES
                        .iter()
                        .find(|(known, _)| known == slug)
                        .map_or(slug.as_str(), |(_, label)| self.tr(label))
                })
                .collect();
            parts.push(names.join(&format!(" {} ", self.tr("or"))));
        }
        if narrow.translation != LanguageStatus::Any {
            parts.push(self.tr(narrow.translation.label()).to_owned());
        }
        if let Some(site) = self.query.source {
            parts.push(if site == Site::Local {
                self.tr(this_device()).to_owned()
            } else {
                site.name().to_owned()
            });
        }
        if narrow.state != ReadState::Any {
            parts.push(self.tr(narrow.state.label()).to_owned());
        }
        parts.join(", ")
    }

    fn folder_name(&self, name: &str) -> String {
        if name.is_empty() {
            self.tr("Without a folder").to_owned()
        } else {
            name.to_owned()
        }
    }

    fn library_query(&self, cx: &Context<Self>) -> Div {
        let tokens = self
            .query
            .chips
            .iter()
            .map(|(tag, excluded)| {
                let gone = tag.clone();
                let turned = tag.clone();
                self.token(
                    cx,
                    format!("library-token-{}:{}", tag.kind, tag.name),
                    tag,
                    *excluded,
                    move |s, _, _| {
                        s.change_library(|s| {
                            koma_desktop::catalog::flip(&mut s.query, &turned);
                        })
                    },
                    move |s, _, _| {
                        s.change_library(|s| s.query.chips.retain(|(chip, _)| *chip != gone))
                    },
                )
            })
            .collect();
        let end = if self.active.is_some() {
            let open = self.layer_open(shell::FILTERS);
            let books = self.shelves[self.tab].items.len();
            vec![
                div()
                    .min_w_0()
                    .max_w(px(self.viewport.0 * 0.4))
                    .truncate()
                    .child(self.library_sentence())
                    .into_any_element(),
                self.drop_word(cx, "library-filters", "Filters", open, |s, w, c| {
                    s.toggle_layer(shell::FILTERS, w, c)
                }),
                div()
                    .child(self.count_text(books, "1 book", "{n} books"))
                    .into_any_element(),
            ]
        } else {
            vec![self.action(
                cx,
                "import-folders",
                Secondary,
                Icon::Plus,
                "Import folders",
                |s, w, c| s.visit(9, w, c),
            )]
        };
        self.query_line(cx, tokens, self.input.clone(), end)
    }

    fn library_count(&self, cx: &Context<Self>) -> Div {
        let t = self.theme();
        let shelf = &self.shelves[self.tab];
        let books = shelf.items.len();
        if self.tab == FOLDERS {
            let Some(folder) = &self.collections.narrow.folder else {
                let text = self.count_text(shelf.facets.folders.len(), "1 folder", "{n} folders");
                return count_bar(text, vec![self.folder_sort(cx)], t);
            };
            let text = format!(
                "{}, {}",
                self.folder_name(folder),
                self.count_text(books, "1 book", "{n} books")
            );
            let mut controls =
                vec![
                    self.button(cx, "all-folders", Quiet, "All folders", |s, _, _| {
                        s.change_library(|s| s.collections.narrow.folder = None)
                    }),
                ];
            controls.extend(self.wall_controls(cx));
            return count_bar(text, controls, t);
        }
        if self.tab == HISTORY {
            let mut controls = vec![];
            if shelf.missing > 0 {
                controls.push(
                    div()
                        .child(self.count_text(
                            shelf.missing,
                            "1 book is no longer in your library",
                            "{n} books are no longer in your library",
                        ))
                        .into_any_element(),
                );
            }
            if !self.lib.history.is_empty() {
                controls.push(self.clear_control(cx));
            }
            return count_bar(self.count_text(books, "1 book", "{n} books"), controls, t);
        }
        let text = if self.query.source != Some(Site::Local) {
            self.count_text(books, "1 book", "{n} books")
        } else if cfg!(target_os = "macos") {
            self.count_text(books, "1 book on this Mac", "{n} books on this Mac")
        } else {
            self.count_text(books, "1 book on this PC", "{n} books on this PC")
        };
        count_bar(text, self.wall_controls(cx), t)
    }

    fn clear_control(&self, cx: &Context<Self>) -> AnyElement {
        let t = self.theme();
        let open = self.layer_open(CLEAR);
        let word = self
            .text_trigger(cx, CLEAR, "Clear history", |s, w, c| {
                s.toggle_layer(CLEAR, w, c)
            })
            .aria_expanded(open)
            .h(px(32.))
            .hover(move |d| d.text_color(rgb(t.ink)))
            .child(self.tr("Clear history"))
            .into_any_element();
        self.below(word, open, 340., || {
            column()
                .p(px(18.))
                .gap(px(10.))
                .child(
                    self.tr(
                        "This empties the whole list. Books, files and the page you left stay.",
                    ),
                )
                .child(self.button(
                    cx,
                    "clear-history-now",
                    Danger,
                    "Clear history",
                    |s, w, c| {
                        s.close_layer(w, c);
                        s.lib.clear_history();
                        s.invalidate();
                        s.save();
                    },
                ))
                .into_any_element()
        })
    }

    fn folder_wall(&self, cx: &Context<Self>) -> AnyElement {
        let t = self.theme();
        let shelf = &self.shelves[self.tab];
        let folders = &shelf.facets.folders;
        if folders.is_empty() {
            return self.empty_wall(cx);
        }
        let pad = self.pad();
        let width = self.available - 2. * pad;
        let columns = if self.narrow() {
            2
        } else {
            koma_desktop::theme::columns(width, 420.).max(3)
        };
        let cell = (width + FOLDER_GAP) / columns as f32 - FOLDER_GAP;
        let rows = folders.len().div_ceil(columns);
        let step = FOLDER_ROW + FOLDER_GAP;
        let first = ((shelf.y() - OVERSCAN).max(0.) / step) as usize;
        let last = ((shelf.y() + self.viewport.1 + OVERSCAN) / step).ceil() as usize;
        let mut body = div()
            .relative()
            .w_full()
            .flex_shrink_0()
            .h(px(rows as f32 * step + 8.));
        let shown = (first * columns).min(folders.len())..(last * columns).min(folders.len());
        for at in shown {
            let folder = &folders[at];
            let name = folder.name.clone();
            let books = self.count_text(folder.books, "1 book", "{n} books");
            let state = if folder.unread == 0 {
                self.tr("all started").to_owned()
            } else {
                self.tr("{n} unread")
                    .replace("{n}", &grouped(folder.unread))
            };
            let large = (cell - 4.) * 2. / 3.;
            let picture = |place: usize, wide: f32, high: f32| {
                let book = folder
                    .covers
                    .get(place)
                    .and_then(|index| self.lib.entries.get(*index));
                div()
                    .w(px(wide))
                    .h(px(high))
                    .overflow_hidden()
                    .bg(rgb(t.raised))
                    .children(book.map(|g| self.cover(g, wide, high)))
            };
            body = body.child(
                self.trigger(
                    format!("folder-{name}"),
                    format!("{}, {books}, {state}", self.folder_name(&name)),
                    cx,
                    move |s, _, _| {
                        s.change_library(|s| s.collections.narrow.folder = Some(name.clone()))
                    },
                )
                .absolute()
                .left(px(pad + (at % columns) as f32 * (cell + FOLDER_GAP) - 2.))
                .top(px((at / columns) as f32 * step + 2.))
                .w(px(cell + 4.))
                .child(
                    div()
                        .flex()
                        .gap(px(4.))
                        .child(picture(0, large, 340.))
                        .child(
                            column()
                                .gap(px(4.))
                                .child(picture(1, cell - 4. - large, 168.))
                                .child(picture(2, cell - 4. - large, 168.)),
                        ),
                )
                .child(
                    heading(self.folder_name(&folder.name), 20.)
                        .mt(px(12.))
                        .truncate(),
                )
                .child(
                    div()
                        .truncate()
                        .text_color(rgb(t.second))
                        .child(format!("{books}, {state}")),
                ),
            );
        }
        div()
            .id("folders")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&shelf.scroll)
            .on_scroll(self.wheel(shelf.scroll.clone(), cx))
            .child(body)
            .into_any_element()
    }

    pub(in crate::ui) fn render_library(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.refresh_shelf();
        let pad = self.pad();
        let open = self.active.is_some();
        let folders = self.tab == FOLDERS && self.collections.narrow.folder.is_none() && !open;
        let shelf = &self.shelves[self.tab];
        let empty = if folders {
            shelf.facets.folders.is_empty()
        } else {
            shelf.items.is_empty()
        };
        let mut top = column()
            .flex_shrink_0()
            .px(px(pad))
            .child(self.library_query(cx));
        if !open || self.layer_open(shell::FILTERS) {
            top = top.child(self.library_filters(cx));
        }
        if !open {
            top = top
                .children((self.tab == 2).then(|| self.import_note(cx)).flatten())
                .when(!empty, |d| d.child(self.library_count(cx)));
        }
        let wall = if folders {
            self.folder_wall(cx)
        } else {
            self.wall(w, cx)
        };
        column()
            .size_full()
            .child(top)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .when(!open && !empty && !folders, |d| d.mt(px(-4.)))
                    .child(wall),
            )
            .into_any_element()
    }
}
