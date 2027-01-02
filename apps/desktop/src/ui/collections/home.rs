use super::*;
use koma_desktop::theme::mix;

const COVERS_MOST: usize = 24;
const NIGHT: u32 = 0x0d0e13;
const PALE: u32 = 0xf2f2fa;
const SILVER: u32 = 0xb4b6c7;
const TRACK: u32 = 0x2d2e3b;

enum Source {
    Search { name: String, site: Site },
    Reading,
    Added,
}

pub(super) struct Section {
    source: Source,
    count: usize,
    books: usize,
}

impl Section {
    pub(super) fn space(&self) -> wall::Section {
        wall::Section {
            books: self.books,
            paired: matches!(self.source, Source::Search { .. }),
        }
    }
}

impl Desk {
    pub(super) fn news_counts(&self) -> Vec<usize> {
        let mut counts: Vec<_> = self
            .lib
            .quick_searches
            .iter()
            .map(|search| self.saved_news(&search.name).map_or(0, |news| news.count))
            .collect();
        counts.push(usize::from(self.narrow()));
        counts
    }

    pub(super) fn gather_home(&mut self, asked: &Asked) {
        let on_disk = |g: &Gallery| self.offline(g);
        let shelf = |view| {
            self.lib.shelf(
                view,
                &asked.query,
                &asked.narrow,
                SortOrder::Recent,
                &on_disk,
            )
        };
        let reading = shelf(LibraryView::Reading);
        let panels = wall::panel_count(reading.len(), self.narrow());
        let entries = |indices: &[usize]| -> Vec<Gallery> {
            indices
                .iter()
                .take(COVERS_MOST)
                .map(|index| self.lib.entries[*index].clone())
                .collect()
        };
        let mut books = entries(&reading[..panels]);
        let mut sections = vec![];
        for search in &self.lib.quick_searches {
            let Some(news) = self.saved_news(&search.name) else {
                continue;
            };
            let fresh: Vec<_> = news.books.iter().take(COVERS_MOST).cloned().collect();
            if fresh.is_empty() {
                continue;
            }
            sections.push(Section {
                source: Source::Search {
                    name: search.name.clone(),
                    site: search.query.source.unwrap_or(Site::Ex),
                },
                count: news.count,
                books: fresh.len(),
            });
            books.extend(fresh);
        }
        let added = shelf(LibraryView::Library);
        for (source, count, more) in [
            (Source::Reading, reading.len(), entries(&reading[panels..])),
            (Source::Added, added.len(), entries(&added)),
        ] {
            if !more.is_empty() {
                sections.push(Section {
                    source,
                    count,
                    books: more.len(),
                });
                books.extend(more);
            }
        }
        let shelf = &mut self.shelves[0];
        shelf.items = (0..books.len()).collect();
        shelf.books = books;
        shelf.sections = sections;
        shelf.reading = panels;
    }

    pub(super) fn home_head(&self, index: usize, cx: &Context<Self>) -> AnyElement {
        let t = self.theme();
        let Some(section) = self.shelves[0].sections.get(index) else {
            return div().into_any_element();
        };
        let (label, place, count) = match &section.source {
            Source::Search { name, site } => (
                name.clone(),
                site.name(),
                self.tr("{n} new").replace("{n}", &grouped(section.count)),
            ),
            Source::Reading => (
                self.tr("Reading").to_owned(),
                self.tr("Library"),
                grouped(section.count),
            ),
            Source::Added => (
                self.tr("Recently added").to_owned(),
                self.tr("Library"),
                grouped(section.count),
            ),
        };
        self.text_trigger(
            cx,
            format!("home-section-{index}"),
            format!("{label}, {place}, {count}"),
            move |s, w, c| s.open_section(index, w, c),
        )
        .h(px(wall::HOME_HEAD))
        .gap(px(24.))
        .hover(move |d| d.text_color(rgb(t.accent)))
        .child(heading(label, 18.).min_w_0().truncate())
        .child(div().flex_shrink_0().text_color(rgb(t.second)).child(place))
        .child(div().flex_shrink_0().text_color(rgb(t.accent)).child(count))
        .into_any_element()
    }

    fn open_section(&mut self, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        let Some(section) = self.shelves[0].sections.get(index) else {
            return;
        };
        let reading = match &section.source {
            Source::Search { name, .. } => {
                let name = name.clone();
                self.open_saved_search(&name, w, cx);
                return;
            }
            Source::Reading => true,
            Source::Added => false,
        };
        self.collections.show_all();
        self.collections.reading = reading;
        self.collections.bookmarks = false;
        self.visit(2, w, cx);
    }

    pub(super) fn home_tile(&self, g: &Gallery, tile: &Tile, cx: &Context<Self>) -> AnyElement {
        if tile.index >= self.shelves[0].reading {
            return self.bare_tile(g, tile, cx);
        }
        let lead = tile.index == 0;
        let mint = Theme::for_mode(true).accent;
        let narrow = self.narrow();
        let picture = match self.picture_at(g, 0, tile.width.max(tile.height / 1.5)) {
            Some(image) => img(image)
                .size_full()
                .object_fit(ObjectFit::Cover)
                .into_any_element(),
            None => self.cover(g, tile.width, tile.height),
        };
        let shade = |alpha: u32| rgba(NIGHT << 8 | alpha);
        let (start, end) = if lead && !narrow {
            ((shade(0x0d), 0.4), (shade(0xf0), 1.))
        } else {
            ((shade(0x00), 0.3), (shade(0xf5), 0.92))
        };
        let (side, bottom, size, line) = match (lead, narrow) {
            (true, false) => (32., 30., 44., 50.),
            (true, true) => (20., 18., 34., 40.),
            (false, false) => (20., 18., 20., 25.),
            (false, true) => (20., 18., 19., 25.),
        };
        let page = self.page_text(g).unwrap_or_default();
        let index = tile.index;
        let name = heading(self.home_title(g), size)
            .line_height(px(line))
            .max_w(px(620.));
        let mut text = column()
            .absolute()
            .left(px(side))
            .right(px(side))
            .bottom(px(bottom))
            .text_color(rgb(PALE))
            .child(if lead {
                name.line_clamp(2)
            } else {
                name.truncate()
            });
        if lead {
            let hover = mix(mint, PALE, 0.16);
            let makers = [
                g.artist().map(str::to_owned),
                self.language_text(g).map(str::to_owned),
            ]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(", ");
            text = text.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(if narrow { 18. } else { 22. }))
                    .mt(px(if narrow { 12. } else { 20. }))
                    .child(
                        self.labeled_trigger("read-on", "Read on", false, cx, move |s, w, c| {
                            s.read_card(index, w, c)
                        })
                        .flex()
                        .flex_shrink_0()
                        .items_center()
                        .h(px(40.))
                        .px(px(18.))
                        .gap(px(10.))
                        .rounded(px(4.))
                        .bg(rgb(mint))
                        .text_color(rgb(NIGHT))
                        .font_weight(FontWeight::SEMIBOLD)
                        .focus_visible(|d| d.border_color(rgb(PALE)))
                        .hover(move |d| d.bg(rgb(hover)))
                        .child(Icon::Play.draw(16., NIGHT))
                        .child(self.tr("Read on")),
                    )
                    .child(div().flex_shrink_0().child(page))
                    .when(!narrow, |d| {
                        d.child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_color(rgb(SILVER))
                                .child(makers),
                        )
                    }),
            );
        } else {
            let done = self.page_of(g) as f32 / g.pages.max(1) as f32;
            text = text
                .child(
                    div()
                        .mt(px(if narrow { 0. } else { 6. }))
                        .truncate()
                        .text_color(rgb(if narrow { PALE } else { SILVER }))
                        .child(page),
                )
                .when(!narrow, |d| {
                    d.child(
                        div()
                            .mt(px(10.))
                            .h(px(3.))
                            .w_full()
                            .bg(rgb(TRACK))
                            .child(div().h_full().w(relative(done)).bg(rgb(mint))),
                    )
                });
        }
        let t = self.theme();
        let open = self.shelves[0].marked && self.shelves[0].selected == index;
        self.card(g, tile, cx)
            .when(lead, |d| {
                d.aria_label(format!("{}, {}", self.tr("Read on"), self.home_title(g)))
            })
            .child(
                self.covers
                    .watch(div(), &g.url)
                    .relative()
                    .w(px(tile.width))
                    .h(px(tile.height))
                    .overflow_hidden()
                    .bg(rgb(NIGHT))
                    .child(picture)
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .left_0()
                            .size_full()
                            .bg(linear_gradient(
                                180.,
                                linear_color_stop(start.0, start.1),
                                linear_color_stop(end.0, end.1),
                            )),
                    )
                    .child(text)
                    .when(open, |d| {
                        d.child(
                            div()
                                .absolute()
                                .top_0()
                                .left_0()
                                .size_full()
                                .border(px(3.))
                                .border_color(rgb(t.accent)),
                        )
                    }),
            )
            .into_any_element()
    }

    fn home_title(&self, g: &Gallery) -> String {
        if self.lib.hide_titles {
            g.artist().unwrap_or(g.site.name()).to_owned()
        } else {
            g.title.clone()
        }
    }

    /// The two sites as a pair of quiet entries: which one needs an account and how to
    /// open it. Shown on the first start and under the shelves of Home.
    fn source_tiles(&self, cx: &Context<Self>) -> Div {
        let t = self.theme();
        let (sign_in, note) = if self.settings.signed_in(Site::Ex) {
            ("Open ExHentai", "You are signed in.")
        } else {
            ("Sign in", "Sign in once with your E-Hentai account.")
        };
        let tile = |icon: Icon, name: &'static str, note: &'static str, action: AnyElement| {
            column()
                .flex_basis(px(0.))
                .flex_grow(1.)
                .min_w(px(240.))
                .gap(px(8.))
                .p(px(20.))
                .rounded(px(4.))
                .bg(rgb(t.recess))
                .child(
                    row()
                        .gap(px(10.))
                        .child(icon.draw(18., t.accent))
                        .child(heading(name, 18.).text_color(rgb(t.ink))),
                )
                .child(
                    div()
                        .text_size(px(14.))
                        .line_height(px(20.))
                        .text_color(rgb(t.second))
                        .child(self.tr(note)),
                )
                .child(div().flex().mt(px(6.)).child(action))
        };
        div()
            .flex()
            .flex_wrap()
            .gap(px(16.))
            .w_full()
            .child(tile(
                Icon::Globe,
                "ExHentai",
                note,
                self.button(cx, "start-exhentai", Secondary, sign_in, |s, w, c| {
                    s.visit(1, w, c)
                }),
            ))
            .child(tile(
                Icon::Compass,
                "nhentai",
                "No account needed to search and read.",
                self.button(cx, "start-nhentai", Secondary, "Open nhentai", |s, w, c| {
                    s.visit(8, w, c)
                }),
            ))
    }

    fn first_start(&self, cx: &Context<Self>) -> AnyElement {
        let t = self.theme();
        let narrow = self.narrow();
        let page = column()
            .w_full()
            .max_w(px(1280.))
            .px(px(self.pad()))
            .pt(px(if narrow { 40. } else { 72. }))
            .pb(px(40.))
            .gap(px(12.))
            .child(
                pixel(
                    "Your books will start here",
                    if narrow { 34. } else { 44. },
                    if narrow { 40. } else { 50. },
                )
                .max_w(px(720.)),
            )
            .child(
                div()
                    .max_w(px(560.))
                    .text_size(px(16.))
                    .line_height(px(24.))
                    .text_color(rgb(t.second))
                    .child(self.tr("Open a site, or add the books you already have. What you read stays on this page so you can go on with one click.")),
            )
            .child(div().flex().mt(px(12.)).child(self.action(
                cx,
                "start-import",
                Primary,
                Icon::Plus,
                "Import folders or ZIP files",
                |s, w, c| s.visit(9, w, c),
            )))
            .child(self.rack_section_head("home-head-sources", "From your sources", None))
            .child(self.source_tiles(cx));
        div()
            .id("first-start")
            .size_full()
            .overflow_y_scroll()
            .child(div().flex().justify_center().w_full().child(page))
            .into_any_element()
    }

    pub(in crate::ui) fn refresh_home(&mut self) {
        self.shelves[0].dirty = true;
        self.refresh_shelf();
        self.ask_news_again();
        let failed: Vec<_> = (0..self.shelves[0].items.len())
            .filter_map(|index| self.book_at(index))
            .filter(|g| self.image_failed(g, 0))
            .cloned()
            .collect();
        for g in failed {
            self.retry_image(&g, 0);
        }
    }

    pub(in crate::ui) fn render_home(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if w.is_window_active() {
            self.refresh_news(cx);
        }
        self.refresh_shelf();
        if self.active.is_none() && self.lib.entries.is_empty() && self.shelves[0].items.is_empty()
        {
            return self.first_start(cx);
        }
        if self.active.is_some() || self.shelves[0].items.is_empty() {
            return self.wall(w, cx);
        }
        if self.home_rows() {
            return self.render_editorial_home(cx);
        }
        let t = self.theme();
        let books = self.shelves[0].items.len();
        let top = div().px(px(self.pad())).flex_shrink_0().child(count_bar(
            self.count_text(books, "1 book open", "{n} books open"),
            vec![self.view_control(cx)],
            t,
        ));
        let wall = self.wall(w, cx);
        column()
            .size_full()
            .child(top)
            .child(div().flex_1().min_h_0().w_full().mt(px(-4.)).child(wall))
            .into_any_element()
    }

    fn render_editorial_home(&self, cx: &Context<Self>) -> AnyElement {
        let t = self.theme();
        let pad = self.pad();
        let shelf = &self.shelves[0];
        let mut body = column().w_full().pb(px(40.));
        if let Some(hero) = self.book_at(0) {
            body = body.child(self.hero_section(hero, 0, cx));
        }
        let mut inner = column().w_full().max_w(px(1280.)).px(px(pad));
        let mut cursor = shelf.reading;
        let mut rendered_sections = 0usize;
        for (sec_idx, section) in shelf.sections.iter().enumerate() {
            let end = (cursor + section.books).min(shelf.items.len());
            let items: Vec<usize> = (cursor..end).collect();
            cursor = end;
            if items.is_empty() {
                continue;
            }
            let (label, link_text) = match &section.source {
                Source::Search { name, .. } => (
                    name.clone(),
                    self.tr("{n} new").replace("{n}", &grouped(section.count)),
                ),
                Source::Reading => (
                    self.tr("Reading").to_owned(),
                    self.tr("Show all").to_owned(),
                ),
                Source::Added => (
                    self.tr("Your library").to_owned(),
                    self.tr("All books").to_owned(),
                ),
            };
            let link = self.button(
                cx,
                format!("home-sec-link-{sec_idx}"),
                Quiet,
                link_text,
                move |s, w, c| s.open_section(sec_idx, w, c),
            );
            inner = inner
                .child(self.rack_section_head(format!("home-head-{sec_idx}"), label, Some(link)))
                .child(self.home_rack(&items, cx));
            rendered_sections += 1;
        }
        // Include remaining active reading panels beyond the hero jacket when present.
        if shelf.reading > 1 && shelf.items.len() > 1 {
            let rest: Vec<usize> = (1..shelf.items.len().min(shelf.reading)).collect();
            let all_btn = self.button(cx, "home-all-reading", Quiet, "Show all", |s, w, c| {
                s.collections.show_all();
                s.collections.reading = true;
                s.visit(2, w, c);
            });
            inner = inner
                .child(self.rack_section_head("home-head-reading", "Reading", Some(all_btn)))
                .child(self.home_rack(&rest, cx));
            rendered_sections += 1;
        }
        if rendered_sections == 0 && !shelf.items.is_empty() {
            let all_btn = self.button(cx, "home-all-library", Quiet, "All books", |s, w, c| {
                s.collections.show_all();
                s.visit(2, w, c);
            });
            let indices: Vec<usize> = (0..shelf.items.len()).collect();
            inner = inner
                .child(self.rack_section_head("home-head-library", "Your library", Some(all_btn)))
                .child(self.home_rack(&indices, cx));
        }
        inner = inner
            .child(self.rack_section_head("home-head-sources", "From your sources", None))
            .child(self.source_tiles(cx));
        body = body.child(div().w_full().flex().justify_center().child(inner));
        div()
            .id("home-scroll")
            .size_full()
            .overflow_y_scroll()
            .bg(rgb(t.ground))
            .child(body)
            .into_any_element()
    }

    fn hero_section(&self, g: &Gallery, index: usize, cx: &Context<Self>) -> AnyElement {
        let t = self.theme();
        let narrow = self.viewport.0 < 760.;
        let compact = self.viewport.1 < 460.;
        let pad = self.pad();
        let ground_rgb = t.ground;
        let fade = |alpha: u32| rgba(ground_rgb << 8 | alpha);
        let min_h = if compact {
            216.
        } else if narrow {
            264.
        } else {
            (self.viewport.1 * 0.46).clamp(320., 468.)
        };
        let jacket_w = if compact {
            92.
        } else if narrow {
            106.
        } else if self.viewport.0 < 980. {
            148.
        } else {
            (self.viewport.0 * 0.145).clamp(174., 240.)
        };
        let title_text = self.home_title(g);
        let long = title_text.chars().count() > 14;
        let title_size = if compact {
            26.
        } else if narrow {
            if long { 28. } else { 36. }
        } else if self.viewport.0 < 980. {
            if long { 36. } else { 48. }
        } else if long {
            46.
        } else {
            60.
        };
        let page = self
            .page_text(g)
            .unwrap_or_else(|| self.tr("Unread").to_owned());
        let artist = g.artist().map(str::to_owned);
        let lang = self.language_text(g).map(str::to_owned);
        let pages_label = (g.pages > 0).then(|| self.count_text(g.pages, "1 page", "{n} pages"));
        let hero_img = (!self.lib.hide_covers && !self.lib.no_images)
            .then(|| self.picture_at(g, 0, self.viewport.0.max(400.)))
            .flatten();
        // The picture spans the whole band, so no hard edge of it can show as a dark
        // stripe; the scrims alone keep the words readable.
        let pano = div()
            .absolute()
            .top_0()
            .right_0()
            .bottom_0()
            .w_full()
            .overflow_hidden()
            .bg(rgb(t.ground))
            .children(hero_img.map(|image| img(image).size_full().object_fit(ObjectFit::Cover)));
        let scrim_x = div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .bg(linear_gradient(
                90.,
                linear_color_stop(fade(0xff), 0.24),
                linear_color_stop(fade(0x00), 0.68),
            ));
        let scrim_y = div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .bg(linear_gradient(
                180.,
                linear_color_stop(fade(0x00), 0.56),
                linear_color_stop(fade(0xff), 1.0),
            ));
        let started = self.page_of(g) > 0;
        let kicker = row()
            .gap(px(10.))
            .text_size(px(if narrow { 11. } else { 12. }))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(t.amber))
            .child(self.tr(if started {
                "Continue reading"
            } else {
                "Your library"
            }))
            .child(div().size(px(4.)).rounded_full().bg(rgb(t.amber)))
            .child(page);
        let mut byline = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x(px(16.))
            .gap_y(px(4.))
            .text_size(px(if narrow { 13. } else { 14. }))
            .text_color(rgb(t.second));
        if let Some(artist) = artist {
            byline = byline.child(
                row()
                    .min_w_0()
                    .gap(px(6.))
                    .child(Icon::Read.draw(14., t.third))
                    .child(div().min_w_0().truncate().child(artist)),
            );
        }
        if let Some(pages) = pages_label {
            byline = byline.child(div().child(pages));
        }
        if let Some(lang) = lang {
            byline = byline.child(
                row()
                    .gap(px(6.))
                    .child(Icon::Globe.draw(14., t.third))
                    .child(lang),
            );
        }
        let read_btn = self
            .text_trigger(
                cx,
                "hero-read",
                if g.site == Site::Local || self.offline(g) {
                    "Continue reading"
                } else {
                    "Continue online"
                },
                move |s, w, c| s.read_card(index, w, c),
            )
            .h(px(44.))
            .px(px(20.))
            .gap(px(10.))
            .rounded(px(9.))
            .bg(rgb(t.accent))
            .text_color(rgb(t.on_accent))
            .font_weight(FontWeight::SEMIBOLD)
            .hover(move |h| h.bg(rgb(mix(t.accent, t.ink, 0.14))))
            .child(Icon::Read.draw(16., t.on_accent))
            .child(self.tr(if g.site == Site::Local || self.offline(g) {
                "Continue reading"
            } else {
                "Continue online"
            }));
        let details_btn = self
            .text_trigger(cx, "hero-details", "Book details", move |s, w, c| {
                s.open_card(index, w, c)
            })
            .h(px(44.))
            .px(px(18.))
            .gap(px(8.))
            .rounded(px(9.))
            .bg(rgb(t.hover))
            .text_color(rgb(t.ink))
            .font_weight(FontWeight::SEMIBOLD)
            .hover(move |h| h.bg(rgb(t.selected)))
            .child(self.tr("Book details"))
            .child(Icon::Right.draw(15., t.second));
        let actions = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(10.))
            .mt(px(if compact { 10. } else { 22. }))
            .child(read_btn)
            .child(details_btn);
        let jacket_btn = self
            .labeled_trigger(
                "hero-jacket",
                self.card_title(g),
                false,
                cx,
                move |s, w, c| s.open_card(index, w, c),
            )
            .flex_shrink_0()
            .child(self.hero_binding(g, jacket_w));
        let copy = column()
            .flex_1()
            .min_w_0()
            .max_w(px(640.))
            .gap(px(if compact { 6. } else { 10. }))
            .child(kicker)
            .child(
                heading(title_text, title_size)
                    .line_height(px(title_size * 1.06))
                    .line_clamp(2)
                    .text_color(rgb(t.ink)),
            )
            .child(byline)
            .child(actions);
        let exhibit = div().relative().flex().justify_center().w_full().child(
            div()
                .flex()
                .items_center()
                .w_full()
                .max_w(px(1280.))
                .px(px(pad))
                .py(px(if compact { 16. } else { 32. }))
                .gap(px(if narrow { 20. } else { 44. }))
                .child(jacket_btn)
                .child(copy),
        );
        self.covers
            .watch(div(), &g.url)
            .relative()
            .flex()
            .items_center()
            .w_full()
            .min_h(px(min_h))
            .overflow_hidden()
            .bg(rgb(t.ground))
            .child(pano)
            .when(!narrow, |d| d.child(scrim_x))
            .when(narrow, |d| {
                d.child(div().absolute().top_0().left_0().size_full().bg(fade(0x9a)))
            })
            .child(scrim_y)
            .child(exhibit)
            .into_any_element()
    }

    fn rack_section_head(
        &self,
        id: impl Into<SharedString>,
        title_text: impl Caption,
        action: Option<AnyElement>,
    ) -> Stateful<Div> {
        let t = self.theme();
        div()
            .id(id.into())
            .flex()
            .items_center()
            .w_full()
            .gap(px(16.))
            .mt(px(28.))
            .mb(px(18.))
            .child(
                heading(title_text, 24.)
                    .flex_shrink_0()
                    .text_color(rgb(t.ink)),
            )
            .child(div().flex_1().h(px(1.)).bg(rgb(t.rule)))
            .children(action)
    }

    fn home_rack(&self, indices: &[usize], cx: &Context<Self>) -> AnyElement {
        let t = self.theme();
        let pad = self.pad();
        // The rows sit in a column of at most 1280 px that keeps the gutter inside it.
        let width = self.viewport.0.min(1280.) - 2. * pad;
        let dense = self.lib.density == Density::Small;
        let cols = if dense {
            if width >= 1100. {
                7
            } else if width >= 900. {
                6
            } else if width >= 720. {
                5
            } else if width >= 540. {
                4
            } else {
                3
            }
        } else if width >= 1100. {
            5
        } else if width >= 860. {
            4
        } else if width >= 660. {
            3
        } else {
            2
        };
        let gap = if width < 660. {
            16.
        } else if dense {
            20.
        } else {
            28.
        };
        let cell = ((width - gap * (cols - 1) as f32) / cols as f32).max(88.);
        let cover_h = (cell * 1.416).round();
        let mut rows = column().w_full().gap(px(28.));
        for row_indices in indices.chunks(cols) {
            let mut line = div().flex().w_full().gap(px(gap));
            for &index in row_indices {
                let Some(g) = self.book_at(index) else {
                    continue;
                };
                let subtitle = self
                    .page_text(g)
                    .unwrap_or_else(|| self.tr("Unread").to_owned());
                let card = div()
                    .relative()
                    .w(px(cell))
                    .flex_shrink_0()
                    .child(
                        self.labeled_trigger(
                            format!("home-rack-{index}-{}", g.url),
                            self.card_title(g),
                            false,
                            cx,
                            move |s, w, c| s.open_card(index, w, c),
                        )
                        .flex()
                        .flex_col()
                        .w_full()
                        .gap(px(4.))
                        .child(div().mb(px(8.)).child(self.book_binding(g, cell, cover_h)))
                        .when(!self.lib.hide_titles, |d| {
                            d.child(
                                div()
                                    .w_full()
                                    .truncate()
                                    .text_size(px(15.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(t.ink))
                                    .child(g.title.clone()),
                            )
                        })
                        .child(
                            div()
                                .w_full()
                                .truncate()
                                .text_size(px(13.))
                                .text_color(rgb(t.second))
                                .child(subtitle),
                        ),
                    )
                    .when(cell >= 96., |d| {
                        d.child(
                            div()
                                .absolute()
                                .left(px(8.))
                                .top(px((cover_h - 46.).max(8.)))
                                .child(self.favorite_badge(
                                    g,
                                    format!("home-fav-{index}"),
                                    38.,
                                    cx,
                                )),
                        )
                    });
                line = line.child(card);
            }
            rows = rows.child(line);
        }
        rows.into_any_element()
    }
}
