use super::*;
use koma_desktop::theme::mix;

pub(super) fn ordered_tags(g: &Gallery) -> impl Iterator<Item = &Tag> {
    let shown = |tag: &&Tag| {
        !matches!(tag.kind.as_str(), "language" | "category" | "uploader")
            && !(tag.kind == "parody" && tag.name == "original")
    };
    let maker = |tag: &&Tag| matches!(tag.kind.as_str(), "artist" | "group");
    g.tags
        .iter()
        .filter(maker)
        .chain(g.tags.iter().filter(move |tag| shown(tag) && !maker(tag)))
}

struct Fields {
    artist: bool,
    tags: bool,
    language: bool,
    opened: bool,
}

impl Fields {
    fn of(width: f32) -> Self {
        Self {
            artist: width >= 560.,
            tags: width >= 900.,
            language: width >= 1000.,
            opened: width >= 700.,
        }
    }
}

fn share(grow: f32) -> Div {
    div().flex_basis(px(0.)).flex_grow(grow).min_w_0()
}

fn fixed(width: f32) -> Div {
    div().w(px(width)).flex_shrink_0()
}

impl Desk {
    pub(super) fn card_title(&self, g: &Gallery) -> String {
        if self.lib.hide_titles {
            g.artist().unwrap_or(g.site.name()).to_owned()
        } else {
            g.title.clone()
        }
    }

    pub(super) fn language_text(&self, g: &Gallery) -> Option<&'static str> {
        let language = g.effective_language()?;
        let normal = normalize_language(language);
        LANGUAGES
            .iter()
            .find(|(slug, _)| *slug == normal)
            .map(|(_, label)| self.tr(label))
    }

    pub(super) fn page_text(&self, g: &Gallery) -> Option<String> {
        let page = self.page_of(g);
        if page == 0 {
            None
        } else if page >= g.pages {
            Some(self.tr("Read to the end").to_owned())
        } else {
            Some(
                self.tr("Page {n} of {total}")
                    .replace("{n}", &grouped(page))
                    .replace("{total}", &grouped(g.pages)),
            )
        }
    }

    fn facts_text(&self, g: &Gallery) -> String {
        let pages = (g.pages > 0).then(|| self.count_text(g.pages, "1 page", "{n} pages"));
        self.language_text(g)
            .map(str::to_owned)
            .into_iter()
            .chain(pages)
            .collect::<Vec<_>>()
            .join(", ")
    }

    fn card_facts(&self, g: &Gallery) -> Div {
        let t = self.theme();
        let missing = g.site == Site::Local && !self.offline(g);
        let known = self
            .place()
            .site()
            .and_then(|_| self.catalog.facts(g))
            .unwrap_or_default();
        let text = if missing {
            self.tr("File is missing").to_owned()
        } else if self.place().site().is_some() {
            let mut text = self.facts_text(g);
            if let Some(rating) = known.rating {
                text.push_str(&format!(", {:.1}", f32::from(rating) / 100.));
            }
            text
        } else {
            self.page_text(g).unwrap_or_else(|| self.facts_text(g))
        };
        div()
            .flex()
            .items_center()
            .gap(px(4.))
            .h(px(19.))
            .text_size(px(13.))
            .line_height(px(19.))
            .text_color(rgb(if missing { t.coral } else { t.second }))
            .when(g.site != Site::Local && self.offline(g), |d| {
                d.child(Icon::Download.draw(13., t.accent))
            })
            .child(div().min_w_0().truncate().child(text))
            .children(known.favorites.map(|count| {
                div()
                    .flex()
                    .flex_shrink_0()
                    .items_center()
                    .gap(px(3.))
                    .child(Icon::Heart.draw(12., t.second))
                    .child(if count < 1000 {
                        count.to_string()
                    } else {
                        format!("{:.1}K", count as f64 / 1000.)
                    })
            }))
    }

    fn tag_words(
        &self,
        g: &Gallery,
        index: usize,
        limit: usize,
        gap: f32,
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        let t = self.theme();
        ordered_tags(g)
            .take(limit)
            .enumerate()
            .map(|(at, tag)| {
                let picked = tag.clone();
                let label = self.tag_label(tag);
                self.labeled_trigger(
                    format!("tag-{index}-{at}-{}", tag.name),
                    label.clone(),
                    false,
                    cx,
                    move |s, w, c| s.follow_card_tag(picked.clone(), w, c),
                )
                .tab_stop(false)
                .m(px(-2.))
                .mr(px(gap - 2.))
                .flex_shrink_0()
                .max_w_full()
                .truncate()
                .text_color(rgb(tag_color(&tag.kind, t)))
                .hover(move |d| d.text_color(rgb(t.ink)))
                .child(label)
                .into_any_element()
            })
            .collect()
    }

    fn follow_card_tag(&mut self, tag: Tag, w: &mut Window, cx: &mut Context<Self>) {
        if self.place() != Place::Library {
            self.follow_tag(tag, w, cx);
            return;
        }
        let mut query = self.query.clone();
        query.add(tag, false);
        self.active = None;
        self.reset_detail();
        self.restore_query(query, w, cx);
    }

    fn chosen(&self, g: &Gallery, index: usize) -> bool {
        match &self.active {
            Some(open) => open.url == g.url,
            None => {
                let shelf = &self.shelves[self.tab];
                shelf.marked && shelf.selected == index || self.picked(&g.url)
            }
        }
    }

    pub(super) fn is_favorite(&self, g: &Gallery) -> bool {
        self.lib.favorites.iter().any(|url| url == &g.url)
    }

    pub(super) fn picked_urls(&self) -> Vec<String> {
        self.lib
            .entries
            .iter()
            .filter(|g| self.picked(&g.url))
            .map(|g| g.url.clone())
            .collect()
    }

    pub(super) fn card(&self, g: &Gallery, tile: &Tile, cx: &Context<Self>) -> Stateful<Div> {
        let mut card = self.held_card(g, tile, cx);
        if let Some((tab, index, focus)) = &self.collections.return_card
            && *tab == self.tab
            && *index == tile.index
        {
            card = card.track_focus(focus);
        }
        self.book_drag(g, card, cx)
    }

    fn held_card(&self, g: &Gallery, tile: &Tile, cx: &Context<Self>) -> Stateful<Div> {
        let index = tile.index;
        let selecting = self.place() == Place::Library && self.collections.selecting;
        self.trigger(
            format!("book-{index}-{}", g.url),
            self.card_title(g),
            cx,
            move |s, w, c| {
                if selecting {
                    s.pick_cards(index, false);
                } else {
                    s.open_card(index, w, c);
                }
            },
        )
        .when(self.chosen(g, index), |d| {
            d.aria_description(self.tr("Chosen"))
        })
        .aria_keyshortcuts("Shift+F10")
        .absolute()
        .left(px(tile.left - 2.))
        .top(px(tile.top - 2.))
        .w(px(tile.width + 4.))
        .h(px(tile.height + 4.))
        .on_key_down(cx.listener(move |s, e: &KeyDownEvent, w, c| {
            if s.card_key(index, e, w, c) {
                c.stop_propagation();
                c.notify();
            }
        }))
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |s, e: &MouseDownEvent, w, c| {
                s.card_menu(index, Some(e.position), w, c);
                c.stop_propagation();
            }),
        )
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |s, e: &MouseDownEvent, w, c| {
                let m = e.modifiers;
                if m.platform || m.control || m.shift {
                    s.pick_cards(index, m.shift);
                    s.collections.hold = None;
                    s.collections.held = true;
                    c.notify();
                    return;
                }
                let (tab, start) = (s.tab, e.position);
                let timer = c.background_executor().timer(Duration::from_millis(550));
                s.collections.held = false;
                s.collections.hold = Some(c.spawn_in(w, async move |view, cx| {
                    timer.await;
                    let _ = view.update_in(cx, |s, w, c| {
                        if s.tab == tab
                            && s.page == 0
                            && !s.palette
                            && !c.has_active_drag()
                            && !s.lock.locked()
                            && w.is_window_active()
                            && (w.mouse_position() - start).magnitude() <= 6.
                        {
                            s.collections.held = true;
                            s.card_menu(index, Some(start), w, c);
                        }
                    });
                }));
            }),
        )
    }

    /// Refined book jacket with subtle spine sheen, warm page edge, and elevation shadow.
    pub(super) fn book_binding(&self, g: &Gallery, width: f32, height: f32) -> Div {
        let t = self.theme();
        let page = self.page_of(g);
        let dark = t.is_dark();
        let edge = if dark { 0xb7aa88 } else { 0xcbbda0 };
        let shadow = if dark { 0x04070799 } else { 0x1a1e1c38 };
        self.covers
            .watch(div(), &g.url)
            .relative()
            .flex_shrink_0()
            .w(px(width))
            .h(px(height))
            .overflow_hidden()
            .rounded(px(5.))
            .bg(rgb(t.raised))
            .shadow(vec![
                BoxShadow::new(px(0.), px(10.), rgba(shadow).into()).blur_radius(px(20.)),
            ])
            .child(self.cover(g, width, height))
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .w(px((width * 0.09).clamp(6., 18.)))
                    .h_full()
                    .bg(linear_gradient(
                        90.,
                        linear_color_stop(rgba(0x02040475), 0.),
                        linear_color_stop(rgba(0x02040400), 1.),
                    )),
            )
            .child(
                div()
                    .absolute()
                    .top(px(2.))
                    .bottom(px(2.))
                    .right_0()
                    .w(px(2.))
                    .bg(rgb(edge)),
            )
            .when(page > 0 && g.pages > 0, |d| {
                d.child(
                    div()
                        .absolute()
                        .left_0()
                        .bottom_0()
                        .w_full()
                        .h(px(3.))
                        .bg(rgba(0x090e0e66))
                        .child(
                            div()
                                .h_full()
                                .w(relative((page as f32 / g.pages as f32).min(1.)))
                                .bg(rgb(t.accent)),
                        ),
                )
            })
    }

    /// Larger display jacket for the Home hero exhibit with deeper layered shadow.
    pub(super) fn hero_binding(&self, g: &Gallery, width: f32) -> Div {
        let t = self.theme();
        let height = (width * 1.416).round();
        let dark = t.is_dark();
        let spine_edge = if dark { 0xd5c8af } else { 0xb5a486 };
        let rim = rgba(if dark { 0xffffff38 } else { 0x0000001e });
        let deep = if dark { 0x050908b8 } else { 0x1a1e1c4a };
        let soft = if dark { 0x080b0978 } else { 0x1a1e1c28 };
        self.covers
            .watch(div(), &g.url)
            .relative()
            .flex_shrink_0()
            .w(px(width))
            .h(px(height))
            .overflow_hidden()
            .rounded(px(6.))
            .bg(rgb(t.raised))
            .border_1()
            .border_color(rim)
            .shadow(vec![
                BoxShadow::new(px(6.), px(14.), rgba(deep).into()).blur_radius(px(20.)),
                BoxShadow::new(px(12.), px(26.), rgba(soft).into()).blur_radius(px(34.)),
            ])
            .child(self.cover(g, width, height))
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .w(px((width * 0.1).clamp(10., 24.)))
                    .h_full()
                    .bg(linear_gradient(
                        90.,
                        linear_color_stop(rgba(0x02040485), 0.),
                        linear_color_stop(rgba(0x02040400), 1.),
                    )),
            )
            .child(
                div()
                    .absolute()
                    .top(px(2.))
                    .bottom(px(2.))
                    .right_0()
                    .w(px(3.))
                    .bg(rgb(spine_edge)),
            )
    }

    /// Circular translucent heart badge overlaid on Library covers.
    pub(super) fn favorite_badge(
        &self,
        g: &Gallery,
        id: impl Into<SharedString>,
        size: f32,
        cx: &Context<Self>,
    ) -> AnyElement {
        let fav = self.is_favorite(g);
        let book = g.clone();
        let tint = if fav { 0xffd191 } else { 0xffffff };
        let bg = if fav { 0x0d1717eb } else { 0x0d1717c8 };
        let label = format!("{} {}", self.tr("Favorite"), self.card_title(g));
        self.labeled_trigger(id, label, false, cx, move |s, _, _| {
            s.keep_card(&book, true);
        })
        .role(Role::CheckBox)
        .aria_toggled(if fav { Toggled::True } else { Toggled::False })
        .flex()
        .items_center()
        .justify_center()
        .size(px(size))
        .rounded_full()
        .bg(rgba(bg))
        .hover(move |d| d.bg(rgba(0x0d1717f2)))
        .on_mouse_down(MouseButton::Left, |_, _, c| c.stop_propagation())
        .child(Icon::Heart.draw((size * 0.45).clamp(15., 18.), tint))
        .into_any_element()
    }

    fn pick_badge(&self, picked: bool) -> Div {
        let t = self.theme();
        let fill = if picked {
            t.accent
        } else {
            mix(t.ground, 0x000000, 0.45)
        };
        div()
            .absolute()
            .top(px(8.))
            .left(px(8.))
            .size(px(26.))
            .rounded_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgba((fill << 8) | if picked { 0xff } else { 0xc8 }))
            .border_2()
            .border_color(rgb(if picked { t.accent } else { 0xffffff }))
            .when(picked, |d| d.child(Icon::Check.draw(14., t.on_accent)))
    }

    fn cover_box(&self, g: &Gallery, width: f32, height: f32) -> Div {
        self.book_binding(g, width, height)
    }

    fn cover_ring(&self, width: f32, height: f32) -> Div {
        div()
            .absolute()
            .left(px(-3.))
            .top(px(-3.))
            .w(px(width + 6.))
            .h(px(height + 6.))
            .rounded(px(7.))
            .border(px(3.))
            .border_color(rgb(self.theme().accent))
    }

    pub(super) fn bare_tile(&self, g: &Gallery, tile: &Tile, cx: &Context<Self>) -> AnyElement {
        let in_library = self.place() == Place::Library;
        let selecting = in_library && self.collections.selecting;
        let picked = self.picked(&g.url);
        self.card(g, tile, cx)
            .child(self.cover_box(g, tile.width, tile.cover))
            .when(in_library && !selecting && tile.width >= 96., |d| {
                d.child(
                    div()
                        .absolute()
                        .left(px(8.))
                        .top(px((tile.cover - 46.).max(8.)))
                        .child(self.favorite_badge(g, format!("fav-bare-{}", tile.index), 38., cx)),
                )
            })
            .when(selecting, |d| d.child(self.pick_badge(picked)))
            .when(self.chosen(g, tile.index), |d| {
                d.child(self.cover_ring(tile.width, tile.cover))
            })
            .into_any_element()
    }

    pub(super) fn wall_tile(
        &self,
        g: &Gallery,
        tile: &Tile,
        layout: Layout,
        cx: &Context<Self>,
    ) -> AnyElement {
        match layout {
            Layout::Covers => self.bare_tile(g, tile, cx),
            Layout::Gallery | Layout::Waterfall => self.captioned_tile(g, tile, cx),
            Layout::List => self.line_tile(g, tile, cx),
            Layout::Detailed => self.detailed_tile(g, tile, cx),
        }
    }

    fn captioned_tile(&self, g: &Gallery, tile: &Tile, cx: &Context<Self>) -> AnyElement {
        let in_library = self.place() == Place::Library;
        let selecting = in_library && self.collections.selecting;
        let picked = self.picked(&g.url);
        let tags = match self.lib.card_tags {
            CardTags::None => None,
            CardTags::OneLine => Some(
                div()
                    .flex()
                    .h(px(19.))
                    .overflow_hidden()
                    .children(self.tag_words(g, tile.index, 4, 9., cx)),
            ),
            CardTags::All => Some(
                div()
                    .flex()
                    .flex_wrap()
                    .overflow_hidden()
                    .children(self.tag_words(g, tile.index, usize::MAX, 9., cx)),
            ),
        };
        self.card(g, tile, cx)
            .child(self.cover_box(g, tile.width, tile.cover))
            .when(in_library && !selecting && tile.width >= 96., |d| {
                d.child(
                    div()
                        .absolute()
                        .left(px(8.))
                        .top(px((tile.cover - 46.).max(8.)))
                        .child(self.favorite_badge(g, format!("fav-tile-{}", tile.index), 38., cx)),
                )
            })
            .when(selecting, |d| d.child(self.pick_badge(picked)))
            .child(
                column()
                    .pt(px(9.))
                    .w_full()
                    .when(!self.lib.hide_titles, |d| {
                        d.child(
                            div()
                                .h(px(20.))
                                .truncate()
                                .text_size(px(15.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(g.title.clone()),
                        )
                    })
                    .child(self.card_facts(g))
                    .children(tags.map(|tags| tags.text_size(px(13.)).line_height(px(19.)))),
            )
            .when(self.chosen(g, tile.index), |d| {
                d.child(self.cover_ring(tile.width, tile.cover))
            })
            .into_any_element()
    }

    pub(super) fn list_head(&self) -> Div {
        let t = self.theme();
        let fields = Fields::of(self.available - 2. * self.pad());
        let name = |cell: Div, label: &'static str| cell.truncate().child(self.tr(label));
        div()
            .flex()
            .items_center()
            .flex_shrink_0()
            .h(px(34.))
            .mx(px(self.pad()))
            .gap(px(20.))
            .text_color(rgb(t.third))
            .border_b_1()
            .border_color(rgb(t.rule))
            .when(!self.lib.right_cover, |d| d.child(fixed(62.)))
            .child(name(share(2.2), "Title"))
            .when(fields.artist, |d| d.child(name(share(1.2), "Artist")))
            .when(fields.tags, |d| d.child(name(share(1.6), "Tags")))
            .when(fields.language, |d| d.child(name(fixed(100.), "Language")))
            .child(name(fixed(90.), "Pages"))
            .child(name(fixed(150.), "Progress"))
            .when(fields.opened, |d| d.child(name(fixed(130.), "Opened")))
            .when(self.lib.right_cover, |d| d.child(fixed(62.)))
    }

    fn progress_field(&self, g: &Gallery) -> Div {
        let page = self.page_of(g);
        if page == 0 || g.pages == 0 {
            return div().child(self.tr("Unread"));
        }
        let t = self.theme();
        column()
            .child(format!("{}%", page * 100 / g.pages))
            .child(meter(page, g.pages, t).mt(px(4.)))
    }

    fn opened_text(&self, g: &Gallery) -> String {
        self.lib.opened.get(&g.url).map_or_else(String::new, |at| {
            self.day_text(Day::of(Some(*at), unix_now(), self.lib.maintenance.utc))
        })
    }

    fn line_tile(&self, g: &Gallery, tile: &Tile, cx: &Context<Self>) -> AnyElement {
        let t = self.theme();
        let fields = Fields::of(tile.width);
        let cover = || {
            fixed(62.).child(
                self.covers
                    .watch(div(), &g.url)
                    .w(px(46.))
                    .h(px(66.))
                    .overflow_hidden()
                    .child(self.cover(g, 46., 66.)),
            )
        };
        self.card(g, tile, cx)
            .flex()
            .items_center()
            .gap(px(20.))
            .text_color(rgb(t.second))
            .hover(move |d| d.bg(rgb(t.hover)))
            .when(self.chosen(g, tile.index), |d| d.bg(rgb(t.selected)))
            .when(!self.lib.right_cover, |d| d.child(cover()))
            .child(
                share(2.2)
                    .truncate()
                    .text_size(px(15.))
                    .text_color(rgb(t.ink))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(self.card_title(g)),
            )
            .when(fields.artist, |d| {
                d.child(
                    share(1.2)
                        .truncate()
                        .text_color(rgb(t.teal))
                        .child(g.artist().unwrap_or_default().to_owned()),
                )
            })
            .when(fields.tags, |d| {
                d.child(
                    share(1.6)
                        .flex()
                        .overflow_hidden()
                        .children(self.tag_words(g, tile.index, 5, 12., cx)),
                )
            })
            .when(fields.language, |d| {
                d.child(
                    fixed(100.)
                        .truncate()
                        .child(self.language_text(g).unwrap_or_default()),
                )
            })
            .child(fixed(90.).child(grouped(g.pages)))
            .child(fixed(150.).child(self.progress_field(g)))
            .when(fields.opened, |d| {
                d.child(fixed(130.).truncate().child(self.opened_text(g)))
            })
            .when(self.lib.right_cover, |d| d.child(cover()))
            .child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .h(px(1.))
                    .bg(rgb(t.rule)),
            )
            .into_any_element()
    }

    fn detailed_tile(&self, g: &Gallery, tile: &Tile, cx: &Context<Self>) -> AnyElement {
        let t = self.theme();
        let (width, height) = wall::DETAIL_COVER;
        let cover = || self.cover_box(g, width, height);
        let place = if g.site == Site::Local {
            self.tr(this_device())
        } else {
            g.site.name()
        };
        let facts = [Some(place.to_owned()), Some(self.facts_text(g))]
            .into_iter()
            .flatten()
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>()
            .join(", ");
        let state = self
            .page_text(g)
            .unwrap_or_else(|| self.tr("Unread").to_owned());
        let text = column()
            .flex_1()
            .h_full()
            .child(
                div()
                    .truncate()
                    .text_size(px(15.))
                    .line_height(px(22.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(self.card_title(g)),
            )
            .child(div().truncate().text_color(rgb(t.second)).child(facts))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .overflow_hidden()
                    .mt(px(4.))
                    .line_height(px(22.))
                    .text_size(px(13.))
                    .children(self.tag_words(g, tile.index, usize::MAX, 9., cx)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(14.))
                    .mt_auto()
                    .text_color(rgb(t.second))
                    .child(div().flex_shrink_0().child(state))
                    .child(div().w(px(180.)).child(meter(self.page_of(g), g.pages, t)))
                    .child(div().min_w_0().truncate().child(self.opened_text(g))),
            );
        self.card(g, tile, cx)
            .flex()
            .gap(px(20.))
            .py(px(8.))
            .hover(move |d| d.bg(rgb(t.hover)))
            .when(self.chosen(g, tile.index), |d| d.bg(rgb(t.selected)))
            .when(!self.lib.right_cover, |d| d.child(cover()))
            .child(text)
            .when(self.lib.right_cover, |d| d.child(cover()))
            .child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .h(px(1.))
                    .bg(rgb(t.rule)),
            )
            .into_any_element()
    }
}
