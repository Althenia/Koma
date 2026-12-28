use super::*;

const SECTIONS: [(usize, &str, &str); 4] = [
    (4, "continue", "Continue reading"),
    (2, "recent", "Recently added"),
    (6, "saved", "Saved for later"),
    (5, "fav", "Favorites"),
];

impl Desk {
    fn home_section(&self, tab: usize, count: usize, by_url: &HashMap<&str, usize>) -> Vec<usize> {
        let visible = |i: &usize| {
            let g = &self.lib.entries[*i];
            !self.lib.blocking.gallery(g) && self.matches_shelf_language(g)
        };
        let resolve = |url: &String| by_url.get(url.as_str()).copied();
        match tab {
            4 => {
                let mut reading = self
                    .lib
                    .history
                    .iter()
                    .filter_map(resolve)
                    .filter(visible)
                    .filter(|i| self.position(&self.lib.entries[*i]) > 0);
                let Some(first) = reading.next() else {
                    return Vec::new();
                };
                let current = &self.lib.entries[first];
                let second = reading.find(|i| {
                    let g = &self.lib.entries[*i];
                    g.url != current.url && self.position(g) < g.pages
                });
                std::iter::once(first).chain(second).collect()
            }
            2 => (0..self.lib.entries.len())
                .rev()
                .filter(visible)
                .take(count)
                .collect(),
            _ => {
                let ids = if tab == 6 {
                    &self.lib.later
                } else {
                    &self.lib.favorites
                };
                ids.iter()
                    .rev()
                    .filter_map(resolve)
                    .filter(visible)
                    .take(count)
                    .collect()
            }
        }
    }

    pub(super) fn prepare_home(&mut self, refresh: Option<usize>) {
        let count = theme::columns(self.available, 152.).min(12);
        let shelf = &self.shelves[0];
        if refresh.is_none() && shelf.home_count == count && !shelf.dirty {
            return;
        }
        let by_url = self
            .lib
            .entries
            .iter()
            .enumerate()
            .map(|(i, g)| (g.url.as_str(), i))
            .collect();
        for (tab, _, _) in SECTIONS {
            if refresh.is_some_and(|id| id != tab) {
                continue;
            }
            let books = self.home_section(tab, count, &by_url);
            self.shelves[0].sections.insert(tab, books);
        }
        let shelf = &mut self.shelves[0];
        shelf.home_count = count;
        shelf.dirty = false;
        shelf.mode = None;
    }

    fn refresh_section(&mut self, tab: usize) {
        self.prepare_home(Some(tab));
        if self.lib.hide_covers || self.lib.no_images {
            return;
        }
        let failed = self.shelves[0]
            .sections
            .get(&tab)
            .into_iter()
            .flatten()
            .filter_map(|index| self.lib.entries.get(*index))
            .filter(|g| self.image_failed(g, 0))
            .cloned()
            .collect::<Vec<_>>();
        for g in failed {
            self.retry_image(&g, 0);
        }
    }

    fn resume_panel(
        &self,
        g: &Gallery,
        width: f32,
        cover_width: f32,
        lead: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = self.theme();
        let origin = Rc::new(Cell::new(None));
        let p = self.position(g);
        let cover = self
            .item_action(g, "feature", origin.clone(), cx)
            .flex_shrink_0()
            .rounded(px(6.))
            .child(self.cover_frame(g, cover_width, cover_width * 1.5, origin));
        let detail = [
            Some(self.tr(g.site.name())),
            g.artist(),
            g.effective_language(),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join("  ·  ");
        let read = if lead {
            self.read_action(g, "feature", cx)
        } else {
            let book = g.clone();
            self.button(
                cx,
                format!("read-feature-{}", g.url),
                Secondary,
                "Resume",
                move |s, w, c| s.open_reader(book.clone(), p, w, c),
            )
        };
        let book = g.clone();
        let details_id = if lead {
            "featured-details".to_owned()
        } else {
            format!("featured-details-{}", g.url)
        };
        let actions = row().gap_2().flex_wrap().child(read).child(self.button(
            cx,
            details_id,
            Secondary,
            "Details",
            move |s, w, c| s.details(book.clone(), w, c),
        ));
        let caption = row()
            .w_full()
            .child(meta(detail, t).min_w_0().flex_1().truncate())
            .when(self.offline(g), |d| {
                d.child(
                    meta("Offline", t)
                        .flex_shrink_0()
                        .text_color(rgb(t.primary))
                        .font_weight(FontWeight::SEMIBOLD),
                )
            });
        let progress = row()
            .w_full()
            .gap_3()
            .child(folio_num(self.folio(g), 13.).flex_shrink_0())
            .child(div().flex_1().child(meter(p, g.pages, t)));
        let tags = self.card_tags(g, if lead { "home-lead" } else { "home-next" }, 4, cx);
        let mut info = column()
            .flex_1()
            .gap(px(8.))
            .when(lead, |d| {
                d.child(section_kicker("CONTINUE READING", t).text_color(rgb(t.primary)))
            })
            .child(
                heading(
                    self.book_title(g),
                    if lead && width >= 480. { 22. } else { 17. },
                )
                .line_clamp(2),
            )
            .child(caption)
            .when(!g.tags.is_empty(), |d| d.child(tags))
            .child(progress);
        let mut panel = row()
            .id(format!("home-resume-{}", g.url))
            .w(px(width))
            .flex_shrink_0()
            .items_start()
            .gap(px(16.))
            .p(px(16.))
            .rounded(px(10.))
            .bg(rgb(t.surface_1))
            .border_1()
            .border_color(rgb(t.rule))
            .child(cover);
        if width == self.available && width >= 760. {
            panel = panel.items_center().child(info).child(actions);
        } else {
            info = info.child(actions);
            panel = panel.child(info);
        }
        panel.into_any_element()
    }

    fn reading_row(&self, books: &[usize], height: f32, cx: &Context<Self>) -> Div {
        let mut reading = row().w_full().items_stretch().gap(px(theme::GUTTER));
        let pair = self.available >= 864. && books.len() > 1;
        let usable = self.available - theme::GUTTER;
        let first = if pair {
            (usable * 0.56).floor()
        } else {
            self.available
        };
        let cover = ((height - 168.) / 6.).clamp(80., 152.).floor();
        if let Some(g) = self.lib.entries.get(books[0]) {
            reading = reading.child(self.resume_panel(g, first, cover.min(first * 0.24), true, cx));
        }
        if pair && let Some(g) = self.lib.entries.get(books[1]) {
            let width = usable - first;
            reading = reading.child(self.resume_panel(
                g,
                width,
                (cover - 8.).min(width * 0.24),
                false,
                cx,
            ));
        }
        reading
    }

    pub(super) fn home(&self, cx: &Context<Self>) -> AnyElement {
        let shelf = &self.shelves[0];
        let height = self.viewport.1
            - if self.lib.shelf_options.bar != ShelfBar::Off {
                48.
            } else {
                0.
            };
        let compact = height < 800.;
        let mut body = column()
            .id("home-shelves")
            .on_scroll(self.shelf_scroll(shelf.home.clone(), cx))
            .track_scroll(&shelf.home)
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .py(px(if compact { 8. } else { 14. }))
            .gap(px(if compact { 18. } else { 28. }));
        let columns = shelf.home_count as f32;
        let caption_extra = if self.lib.show_tags { 24. } else { 0. };
        let width = ((self.available + theme::GUTTER) / columns - theme::GUTTER)
            .floor()
            .min(((height - 432.) / 2. - caption_extra).clamp(120., 216.));
        let gutter =
            ((self.available - columns * width) / (columns - 1.).max(1.)).clamp(theme::GUTTER, 48.);
        let mut empty = true;
        for (tab, key, label) in SECTIONS {
            let Some(books) = shelf.sections.get(&tab).filter(|books| !books.is_empty()) else {
                continue;
            };
            empty = false;
            let header = row()
                .w_full()
                .gap_1()
                .child(heading(self.tr(label), 18.).flex_1().truncate())
                .child(self.icon_button(
                    cx,
                    format!("home-refresh-{tab}"),
                    Icon::Refresh,
                    format!("Refresh {label}"),
                    move |s, _, _| s.refresh_section(tab),
                ))
                .child(self.button(
                    cx,
                    format!("see-{tab}"),
                    Quiet,
                    "View all",
                    move |s, w, c| {
                        s.navigate(tab);
                        s.shelves[tab].from_home = true;
                        s.focus.focus(w, c);
                    },
                ));
            let mut section = column().flex_shrink_0().gap(px(10.)).child(header);
            if tab == 4 {
                section = section.child(self.reading_row(books, height, cx));
            } else {
                let mut covers = row().w_full().items_start().gap(px(gutter));
                for g in books.iter().filter_map(|i| self.lib.entries.get(*i)) {
                    covers =
                        covers.child(self.grid_tile(g, key, width, (width - 4.) * 1.5, false, cx));
                }
                section = section.child(covers);
            }
            body = body.child(section);
        }
        if empty {
            return self.empty_shelf(cx);
        }
        body.into_any_element()
    }
}
