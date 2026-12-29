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
        let name = pixel(self.home_title(g), size, line).max_w(px(620.));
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

    fn start_panel(
        &self,
        title: &'static str,
        text: &'static str,
        size: f32,
        line: f32,
        action: AnyElement,
    ) -> Div {
        let t = self.theme();
        tone(t, (180., 0.64))
            .flex()
            .flex_col()
            .justify_end()
            .min_w_0()
            .p(px(32.))
            .child(pixel(title, size, line).max_w(px(640.)))
            .child(
                div()
                    .mt(px(12.))
                    .max_w(px(480.))
                    .text_size(px(16.))
                    .line_height(px(24.))
                    .text_color(rgb(t.second))
                    .child(self.tr(text)),
            )
            .child(div().flex().mt(px(22.)).child(action))
    }

    fn first_start(&self, cx: &Context<Self>) -> AnyElement {
        let signed_in = self.settings.signed_in(Site::Ex);
        let (sign_in, note) = if signed_in {
            ("Open ExHentai", "You are signed in.")
        } else {
            ("Sign in", "Sign in once with your E-Hentai account.")
        };
        let import = self.start_panel(
            "Your books will start here",
            "Open a site, or add the books you already have. What you read stays on this page so you can go on with one click.",
            if self.narrow() { 34. } else { 44. },
            if self.narrow() { 40. } else { 50. },
            self.action(
                cx,
                "start-import",
                Primary,
                Icon::Plus,
                "Import folders or ZIP files",
                |s, w, c| s.visit(9, w, c),
            ),
        );
        let exhentai = self.start_panel(
            "ExHentai",
            note,
            28.,
            34.,
            self.button(cx, "start-exhentai", Primary, sign_in, |s, w, c| {
                s.visit(1, w, c)
            }),
        );
        let nhentai = self.start_panel(
            "nhentai",
            "No account needed to search and read.",
            28.,
            34.,
            self.button(cx, "start-nhentai", Primary, "Open nhentai", |s, w, c| {
                s.visit(8, w, c)
            }),
        );
        div()
            .id("first-start")
            .size_full()
            .overflow_y_scroll()
            .px(px(self.pad()))
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .w_full()
                    .h_full()
                    .min_h(px(520.))
                    .pb(px(40.))
                    .child(import.flex_basis(px(0.)).flex_grow(1.62))
                    .child(
                        column()
                            .flex_basis(px(0.))
                            .flex_grow(1.)
                            .gap(px(8.))
                            .child(exhentai.flex_1())
                            .child(nhentai.flex_1()),
                    ),
            )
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
        if self.home_rows() || self.active.is_some() || self.shelves[0].items.is_empty() {
            return self.wall(w, cx);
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
}
