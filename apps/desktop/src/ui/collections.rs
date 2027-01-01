mod card;
mod filters;
mod home;
mod strip;
mod view;

use super::*;
use ButtonKind::*;
use koma_desktop::{
    frame::{BAR, grouped},
    locale::Locale,
    wall::{self, LEAD, Measure, Plan, Spec, Tile},
};
use std::{cell::RefCell, rc::Rc};

pub(super) const FOLDERS: usize = 10;
const HISTORY: usize = 4;
const DIVIDER: f32 = 12.;
const OVERSCAN: f32 = 120.;

#[derive(Default)]
pub(super) struct Collections {
    return_card: Option<(usize, usize, FocusHandle)>,
    narrow: Narrow,
    reading: bool,
    bookmarks: bool,
    selecting: bool,
    held: bool,
    hold: Option<Task<()>>,
    dragged: Option<f32>,
}

impl Collections {
    pub(super) fn show_all(&mut self) {
        self.narrow = Narrow::default();
        self.reading = false;
        self.bookmarks = false;
    }
}

#[derive(Clone, PartialEq)]
struct Asked {
    view: LibraryView,
    query: Query,
    narrow: Narrow,
    order: SortOrder,
    news: Vec<usize>,
}

struct Opened {
    url: String,
    index: Option<usize>,
}

#[derive(Clone, Copy, PartialEq)]
struct Planned {
    spec: Spec,
    locale: Locale,
    open: Option<(usize, f32)>,
}

#[derive(Default)]
pub(super) struct Shelf {
    pub(super) dirty: bool,
    pub(super) items: Vec<usize>,
    pub(super) scroll: ScrollHandle,
    selected: usize,
    marked: bool,
    asked: Option<Asked>,
    changed: bool,
    facets: Rc<Facets>,
    days: Vec<(Day, usize)>,
    missing: usize,
    books: Vec<Gallery>,
    sections: Vec<home::Section>,
    reading: usize,
    plan: Rc<Plan>,
    planned: Option<Planned>,
    tag_lines: RefCell<Vec<Option<usize>>>,
    opened: Option<Opened>,
    before: Option<f32>,
    kept: Option<f32>,
    direction: Option<ShelfScroll>,
    scrolls: bool,
}

impl Shelf {
    pub(super) fn reset(&mut self) {
        *self = Self {
            dirty: true,
            facets: self.facets.clone(),
            ..Self::default()
        };
    }

    fn y(&self) -> f32 {
        (-f32::from(self.scroll.offset().y)).max(0.)
    }

    fn scroll_to(&self, y: f32) {
        self.scroll.set_offset(point(px(0.), px(-y)));
    }

    pub(super) fn select(&mut self, index: usize) {
        self.selected = index;
        self.marked = true;
        let view = f32::from(self.scroll.bounds().size.height);
        if view > 0. {
            self.scroll_to(self.plan.reveal(index, self.y(), view));
        }
    }
}

fn this_device() -> &'static str {
    if cfg!(target_os = "macos") {
        "This Mac"
    } else {
        "This PC"
    }
}

fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs() as i64)
}

impl Desk {
    /// Shows the bar again as soon as focus is in it or the page has nothing to scroll.
    pub(super) fn settle_bar(&mut self, w: &Window, cx: &App) {
        let inside = self.bar_focus.contains_focused(w, cx);
        let shelf = &mut self.shelves[self.tab];
        if inside || !shelf.scrolls {
            shelf.direction = None;
        }
        self.bar_away =
            self.page == 0 && !self.lib.shelf_options.bar.visible_after(shelf.direction);
    }

    pub(super) fn before_page(&mut self) {
        self.shelves[self.tab].scrolls = false;
    }

    pub(super) fn after_page(&self, w: &mut Window, cx: &Context<Self>) {
        if self.bar_away && !self.shelves[self.tab].scrolls {
            cx.on_next_frame(w, |_, _, c| c.notify());
        }
    }

    pub(super) fn show_bar(&mut self, tab: usize) {
        self.shelves[tab].direction = None;
    }

    fn turn_bar(&mut self, direction: ShelfScroll, w: &mut Window, cx: &mut Context<Self>) {
        let mode = self.lib.shelf_options.bar;
        let shelf = &mut self.shelves[self.tab];
        // Without the bar the list is taller, and it still has to scroll to bring the bar back.
        if f32::from(shelf.scroll.max_offset().y) <= BAR {
            return;
        }
        let shown = mode.visible_after(shelf.direction);
        shelf.direction = Some(direction);
        if mode.visible_after(shelf.direction) != shown {
            if shown && self.bar_focus.contains_focused(w, cx) {
                self.focus.focus(w, cx);
            }
            cx.notify();
        }
    }

    fn home_rows(&self) -> bool {
        self.tab == 0 && !self.lib.simple_home
    }

    fn shelf_view(&self) -> LibraryView {
        match self.tab {
            0 => LibraryView::Reading,
            2 if self.collections.reading => LibraryView::Reading,
            HISTORY => LibraryView::History,
            5 => LibraryView::Favorites,
            6 => LibraryView::Later,
            _ => LibraryView::Library,
        }
    }

    fn shelf_books(&self) -> &[Gallery] {
        if self.home_rows() {
            &self.shelves[0].books
        } else if let Some(site) = self.place().site() {
            self.site_books(site)
        } else {
            &self.lib.entries
        }
    }

    fn book_at(&self, index: usize) -> Option<&Gallery> {
        let shelf = &self.shelves[self.tab];
        self.shelf_books().get(*shelf.items.get(index)?)
    }

    fn page_of(&self, g: &Gallery) -> usize {
        self.lib
            .progress
            .get(&g.url)
            .map_or(0, |page| (*page).min(g.pages))
    }

    fn count_text(&self, n: usize, one: &'static str, other: &'static str) -> String {
        self.tr(if n == 1 { one } else { other })
            .replace("{n}", &grouped(n))
    }

    fn visit(&mut self, tab: usize, w: &mut Window, cx: &mut Context<Self>) {
        self.navigate(tab, cx);
        self.focus.focus(w, cx);
    }

    fn shelf_order(&self) -> SortOrder {
        if self.place().site().is_some() {
            self.lib.shelf_options.site_order
        } else {
            self.lib.sort
        }
    }

    pub(super) fn set_layout(&mut self, mode: Layout) {
        self.lib.layouts.insert(self.tab, mode);
        self.save();
    }

    fn asked(&self) -> Asked {
        let site = self.place().site().is_some();
        let mut narrow = if self.place() == Place::Library {
            self.collections.narrow.clone()
        } else {
            Narrow::default()
        };
        if self.tab != FOLDERS {
            narrow.folder = None;
        }
        Asked {
            view: self.shelf_view(),
            query: if site || self.tab == 0 {
                Query::default()
            } else {
                self.query.clone()
            },
            narrow,
            order: match self.tab {
                0 | HISTORY => SortOrder::Recent,
                _ => self.shelf_order(),
            },
            news: if self.home_rows() {
                self.news_counts()
            } else {
                vec![]
            },
        }
    }

    fn refresh_shelf(&mut self) {
        let asked = self.asked();
        let shelf = &self.shelves[self.tab];
        if !shelf.dirty && shelf.asked.as_ref() == Some(&asked) {
            return;
        }
        if self.home_rows() {
            self.gather_home(&asked);
        } else if self.place().site().is_some() {
            let books = self.shelf_books();
            let mut items: Vec<_> = (0..books.len())
                .filter(|index| !self.lib.blocking.gallery(&books[*index]))
                .collect();
            match asked.order {
                SortOrder::Recent => (),
                SortOrder::Opened => items.sort_by_key(|index| {
                    std::cmp::Reverse(self.lib.opened.get(&books[*index].url).copied())
                }),
                SortOrder::TitleAsc => {
                    items.sort_by_cached_key(|index| books[*index].title.to_lowercase())
                }
                SortOrder::PagesDesc => {
                    items.sort_by_key(|index| std::cmp::Reverse(books[*index].pages))
                }
            }
            self.shelves[self.tab].items = items;
        } else {
            self.gather_library(&asked);
        }
        let shelf = &mut self.shelves[self.tab];
        shelf.selected = shelf.selected.min(shelf.items.len().saturating_sub(1));
        shelf.asked = Some(asked);
        shelf.dirty = false;
        shelf.changed = true;
        shelf.opened = None;
    }

    fn gather_library(&mut self, asked: &Asked) {
        let on_disk = |g: &Gallery| self.offline(g);
        let facets = if self.place() == Place::Library {
            self.lib
                .facets(asked.view, &asked.query, &asked.narrow, &on_disk)
        } else {
            Facets::default()
        };
        let items = if self.tab == FOLDERS && asked.narrow.folder.is_none() {
            vec![]
        } else {
            self.lib.shelf(
                asked.view,
                &asked.query,
                &asked.narrow,
                asked.order,
                &on_disk,
            )
        };
        let mut days: Vec<(Day, usize)> = vec![];
        let mut missing = 0;
        if self.tab == HISTORY {
            let now = unix_now();
            for index in &items {
                let at = self.lib.opened.get(&self.lib.entries[*index].url).copied();
                let day = Day::of(at, now, self.lib.maintenance.utc);
                match days.last_mut() {
                    Some((last, books)) if *last == day => *books += 1,
                    _ => days.push((day, 1)),
                }
            }
            missing = self.lib.missing_history();
        }
        let shelf = &mut self.shelves[self.tab];
        shelf.facets = Rc::new(facets);
        shelf.items = items;
        shelf.days = days;
        shelf.missing = missing;
    }

    fn cover_ratio(&self, g: &Gallery) -> f32 {
        self.image_size(g, 0)
            .filter(|(width, _)| *width > 0)
            .map_or(1.5, |(width, height)| {
                (height as f32 / width as f32).clamp(0.5, 2.2)
            })
    }

    fn tag_lines(&self, g: &Gallery, width: f32, tags: CardTags) -> usize {
        match tags {
            CardTags::None => 0,
            CardTags::OneLine => usize::from(card::ordered_tags(g).next().is_some()),
            CardTags::All => wall::text_lines(
                card::ordered_tags(g).map(|tag| {
                    self.tag_label(tag)
                        .chars()
                        .map(|c| if c.is_ascii() { 7.4 } else { 13.5 })
                        .sum::<f32>()
                        + 9.
                }),
                width,
            ),
        }
    }

    fn measure(&self, index: usize, width: f32, tags: CardTags) -> Measure {
        let Some(g) = self.book_at(index) else {
            return Measure {
                ratio: 1.5,
                tag_lines: 0,
            };
        };
        let known = self.shelves[self.tab]
            .tag_lines
            .borrow()
            .get(index)
            .copied()
            .flatten();
        let tag_lines = known.unwrap_or_else(|| {
            let lines = self.tag_lines(g, width, tags);
            if let Some(kept) = self.shelves[self.tab].tag_lines.borrow_mut().get_mut(index) {
                *kept = Some(lines);
            }
            lines
        });
        Measure {
            ratio: self.cover_ratio(g),
            tag_lines,
        }
    }

    fn open_index(&mut self) -> Option<usize> {
        let Some(url) = self.active.as_ref().map(|g| g.url.clone()) else {
            self.shelves[self.tab].opened = None;
            return None;
        };
        if let Some(opened) = &self.shelves[self.tab].opened
            && opened.url == url
        {
            return opened.index;
        }
        let holds = |index: &usize| self.book_at(*index).is_some_and(|g| g.url == url);
        let shelf = &self.shelves[self.tab];
        let index = Some(shelf.selected)
            .filter(holds)
            .or_else(|| (0..shelf.items.len()).find(holds));
        let shelf = &mut self.shelves[self.tab];
        if let Some(index) = index {
            shelf.selected = index;
        }
        shelf.opened = Some(Opened { url, index });
        index
    }

    fn wall_spec(&self) -> Spec {
        let layout = self.lib.view_mode(self.tab);
        let pad = self.pad();
        Spec {
            layout,
            left: pad,
            width: (self.available - 2. * pad).max(1.),
            cover: wall::cover_width(self.place().site().is_some(), self.lib.density, layout),
            columns: self.lib.shelf_options.waterfall_columns,
            titles: !self.lib.hide_titles,
            tags: self.lib.card_tags,
            days: self.tab == HISTORY,
            lead: if self.active.is_some() { LEAD } else { 4. },
        }
    }

    fn cover_shapes_changed(&self, spec: &Spec) -> bool {
        if spec.layout != Layout::Waterfall {
            return false;
        }
        let shelf = &self.shelves[self.tab];
        let y = shelf.y();
        shelf.plan.visible(y, y + self.viewport.1).any(|tile| {
            self.book_at(tile.index)
                .is_some_and(|g| (tile.width * self.cover_ratio(g) - tile.cover).abs() > 0.5)
        })
    }

    pub(in crate::ui) fn book_view(&self) -> f32 {
        self.viewport.1 - BAR - if self.tab == 0 { 0. } else { 48. }
    }

    pub(in crate::ui) fn reveal_book(&self) {
        let shelf = &self.shelves[self.tab];
        if let Some(y) = shelf.plan.show_book(self.book_view()) {
            shelf.scroll_to(y);
        }
    }

    fn plan_shelf(&mut self, open: Option<(usize, f32)>) {
        let spec = self.wall_spec();
        let planned = Planned {
            spec,
            locale: Locale::from_code(&self.lib.locale),
            open,
        };
        let shelf = &self.shelves[self.tab];
        let changed = shelf.changed;
        if !changed && shelf.planned == Some(planned) && !self.cover_shapes_changed(&spec) {
            return;
        }
        let known = shelf
            .planned
            .is_some_and(|old| old.spec == spec && old.locale == planned.locale);
        if changed || !known {
            *shelf.tag_lines.borrow_mut() = vec![None; shelf.items.len()];
        }
        let plan = if self.home_rows() {
            let sections: Vec<_> = shelf.sections.iter().map(home::Section::space).collect();
            wall::home(
                spec.left,
                spec.width,
                self.narrow(),
                shelf.reading,
                &sections,
                open,
            )
        } else {
            let groups: Vec<_> = if spec.days {
                shelf.days.iter().map(|(_, books)| *books).collect()
            } else {
                vec![shelf.items.len()]
            };
            let tags = if spec.layout == Layout::Detailed {
                CardTags::All
            } else {
                spec.tags
            };
            wall::wall(&spec, &groups, open, |index, width| {
                self.measure(index, width, tags)
            })
        };
        let view = self.book_view();
        let shelf = &mut self.shelves[self.tab];
        let y = shelf.y();
        let kept = shelf.kept.take();
        let was = shelf.planned.and_then(|planned| planned.open);
        let anchor = shelf
            .plan
            .first_at(y)
            .filter(|_| !changed)
            .map(|tile| (tile.index, tile.top - y));
        shelf.plan = Rc::new(plan);
        shelf.planned = Some(planned);
        shelf.changed = false;
        match (was.map(|(index, _)| index), open.map(|(index, _)| index)) {
            (None, Some(_)) => {
                shelf.before = Some(y);
                if let Some(y) = shelf.plan.show_book(view) {
                    shelf.scroll_to(y);
                }
            }
            (Some(old), Some(new)) if old != new => {
                let end = shelf.plan.band.map(|band| band.top + band.height);
                let beside = kept.zip(end).map(|(below, end)| (end - below).max(0.));
                if let Some(y) = beside.or_else(|| shelf.plan.show_book(view)) {
                    shelf.scroll_to(y);
                }
            }
            (Some(_), Some(_)) if was != open || !known => {
                if let Some(y) = shelf.plan.show_book(view) {
                    shelf.scroll_to(y);
                }
            }
            (Some(_), None) => {
                if let Some(y) = shelf.before.take() {
                    shelf.scroll_to(y);
                }
            }
            _ => {
                if let Some((index, above)) = anchor
                    && y > 0.
                    && let Some(tile) = shelf.plan.tile(index)
                {
                    shelf.scroll_to((tile.top - above).max(0.));
                }
            }
        }
    }

    pub(super) fn wall(&mut self, w: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let whole = self.available;
        let split = self
            .active
            .as_ref()
            .and_then(|_| self.lib.shelf_options.list_width(self.viewport));
        let beside = split.is_some();
        self.available = split.unwrap_or(whole);
        self.refresh_shelf();
        let index = self.open_index();
        if self.active.is_some() && index.is_none() && !beside {
            return self.lone_band(w, cx);
        }
        let open = index
            .filter(|_| !beside)
            .map(|index| (index, self.band_height()));
        self.plan_shelf(open);
        if open.is_some() && self.shelves[self.tab].plan.band.is_none() {
            return self.lone_band(w, cx);
        }
        let list = if self.shelves[self.tab].items.is_empty() {
            self.empty_wall(cx)
        } else {
            self.wall_body(w, cx)
        };
        if !beside {
            return list;
        }
        let list_width = self.available;
        self.available = whole - list_width;
        let band = self.lone_band(w, cx);
        let band_width = self.available;
        self.available = whole;
        div()
            .relative()
            .flex()
            .size_full()
            .min_h_0()
            .on_mouse_move(cx.listener(move |s, e: &MouseMoveEvent, _, c| {
                if let Some(origin) = s.collections.dragged
                    && e.dragging()
                {
                    s.share_list((f32::from(e.position.x) - origin) / whole * 100.);
                    c.notify();
                }
            }))
            .capture_any_mouse_up(cx.listener(Self::finish_sharing))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::finish_sharing))
            .child(div().w(px(list_width)).h_full().flex_shrink_0().child(list))
            .child(div().w(px(band_width)).h_full().flex_shrink_0().child(band))
            .child(self.divider(list_width, whole, cx))
            .into_any_element()
    }

    fn share_list(&mut self, percent: f32) {
        self.lib.shelf_options.split_percent = percent.round().clamp(25., 75.) as u8;
    }

    fn finish_sharing(&mut self, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.collections.dragged.take().is_some() {
            self.save();
            cx.notify();
        }
    }

    fn divider(&self, list_width: f32, whole: f32, cx: &Context<Self>) -> AnyElement {
        let t = self.theme();
        let percent = (list_width / whole * 100.).round();
        div()
            .id("split-divider")
            .accessibility_id("split-divider")
            .role(Role::Slider)
            .aria_label(self.tr("List width"))
            .aria_numeric_value(f64::from(percent))
            .aria_min_numeric_value(25.)
            .aria_max_numeric_value(75.)
            .aria_orientation(Orientation::Horizontal)
            .focusable()
            .tab_stop(true)
            .absolute()
            .left(px(list_width - DIVIDER / 2.))
            .top_0()
            .w(px(DIVIDER))
            .h_full()
            .cursor_col_resize()
            .border_2()
            .border_color(transparent_black())
            .focus_visible(move |d| d.border_color(rgb(t.accent)))
            .hover(move |d| d.bg(rgb(t.hover)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |s, e: &MouseDownEvent, _, c| {
                    s.collections.dragged = Some(f32::from(e.position.x) - list_width);
                    c.stop_propagation();
                }),
            )
            .on_key_down(cx.listener(move |s, e: &KeyDownEvent, _, c| {
                let step = match e.keystroke.key.as_str() {
                    "left" => -5.,
                    "right" => 5.,
                    _ => return,
                };
                s.share_list(percent + step);
                s.save();
                c.stop_propagation();
                c.notify();
            }))
            .into_any_element()
    }

    fn lone_band(&mut self, w: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let height = self.band_height();
        let band = self.book_band(w, cx);
        column()
            .id("lone-book")
            .size_full()
            .min_h_0()
            .pt(px(LEAD))
            .overflow_y_scroll()
            .child(div().flex_1().flex_shrink_0().min_h(px(height)).child(band))
            .into_any_element()
    }

    fn wall_body(&mut self, w: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        self.covers.drawn_again();
        let t = self.theme();
        let rows = self.home_rows();
        let layout = self.lib.view_mode(self.tab);
        let shelf = &self.shelves[self.tab];
        let plan = shelf.plan.clone();
        let handle = shelf.scroll.clone();
        let scrolls = handle.max_offset().y > px(0.);
        let shown = f32::from(handle.bounds().size.height);
        let view = if shown > 0. { shown } else { self.viewport.1 };
        let y = shelf.y().min((plan.height - view).max(0.));
        let (from, to) = (y - OVERSCAN, y + self.viewport.1 + OVERSCAN);
        let mut body = div().relative().w_full().flex_shrink_0().h(px(plan.height));
        for head in plan
            .heads
            .iter()
            .filter(|head| head.top + wall::HOME_HEAD > from && head.top < to)
        {
            body = body.child(
                div()
                    .absolute()
                    .left(px(head.left))
                    .top(px(head.top))
                    .w(px(head.width))
                    .child(if rows {
                        self.home_head(head.index, cx)
                    } else {
                        self.day_head(head.index)
                    }),
            );
        }
        for tile in plan.visible(from, to) {
            if let Some(g) = self.book_at(tile.index) {
                body = body.child(if rows {
                    self.home_tile(g, tile, cx)
                } else {
                    self.wall_tile(g, tile, layout, cx)
                });
                if !rows {
                    body = body.children(self.result_read(g, tile, layout, cx));
                }
            }
        }
        if self.lib.shelf_options.prefetch {
            for tile in plan.nearby(from, to, self.viewport.1) {
                if let Some(g) = self.book_at(tile.index) {
                    let width = match layout {
                        Layout::List => 46.,
                        Layout::Detailed => wall::DETAIL_COVER.0,
                        _ => tile.width.max(tile.cover / 1.5),
                    };
                    self.picture_at(g, 0, width);
                }
            }
        }
        if let Some(band) = plan
            .band
            .filter(|band| band.top + band.height > from && band.top - LEAD < to)
        {
            let book = self.book_band(w, cx);
            body = body
                .child(
                    div()
                        .absolute()
                        .left_0()
                        .top(px(band.top))
                        .w_full()
                        .h(px(band.height))
                        .block_mouse_except_scroll()
                        .bg(rgb(t.raised))
                        .child(book),
                )
                .child(
                    svg()
                        .data(b"<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 28 12'><path d='M0 12L14 0l14 12z'/></svg>")
                        .absolute()
                        .left(px(band.pointer - 14.))
                        .top(px(band.top - 12.))
                        .w(px(28.))
                        .h(px(12.))
                        .text_color(rgb(t.raised)),
                );
        }
        self.shelves[self.tab].scrolls = scrolls;
        let pad = self.pad();
        let far = wall::offers_top(
            self.lib.shelf_options.return_top,
            self.active.is_some(),
            y,
            view,
        );
        column()
            .relative()
            .size_full()
            .min_h_0()
            .capture_any_mouse_up(cx.listener(|s, _, _, _| s.collections.hold = None))
            .when(!rows && layout == Layout::List, |d| {
                d.child(self.list_head())
            })
            .child(
                div()
                    .id(("wall", self.tab))
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_y_scroll()
                    .track_scroll(&handle)
                    .on_scroll(self.wheel(handle.clone(), cx))
                    .child(body),
            )
            .when(far, |d| {
                d.child(
                    div()
                        .absolute()
                        .right(px(pad))
                        .bottom(px(16.))
                        .rounded(px(4.))
                        .bg(rgb(t.raised))
                        .child(self.icon_button(
                            cx,
                            "wall-top",
                            Icon::Up,
                            "Back to the top",
                            |s, w, c| {
                                let shelf = &mut s.shelves[s.tab];
                                shelf.scroll_to(0.);
                                shelf.selected = 0;
                                shelf.marked = false;
                                s.focus.focus(w, c);
                            },
                        )),
                )
            })
            .into_any_element()
    }

    fn wheel(
        &self,
        handle: ScrollHandle,
        cx: &Context<Self>,
    ) -> impl Fn(&ScrollEvent, &mut Window, &mut App) + use<> {
        let rate = self.lib.reader.wheel_scale();
        let desk = cx.weak_entity();
        move |e, w, cx| {
            let delta = e.delta.pixel_delta(w.line_height());
            let _ = desk.update(cx, |s, c| {
                s.collections.hold = None;
                if delta.y != px(0.) && delta.y.abs() >= delta.x.abs() {
                    let direction = if delta.y < px(0.) {
                        ShelfScroll::Down
                    } else {
                        ShelfScroll::Up
                    };
                    s.turn_bar(direction, w, c);
                }
            });
            if rate != 1. && !e.delta.precise() {
                let mut offset = handle.offset();
                offset.y += e.delta.pixel_delta(w.line_height()).y * (rate - 1.);
                handle.set_offset(offset);
            }
        }
    }

    fn empty_wall(&self, cx: &Context<Self>) -> AnyElement {
        let pad = self.pad();
        let around = |content: AnyElement| {
            column()
                .id("empty-wall")
                .size_full()
                .overflow_y_scroll()
                .px(px(pad))
                .pb(px(40.))
                .child(content)
                .into_any_element()
        };
        if let Some(site) = self.place().site() {
            if self.site_books(site).is_empty() {
                return div().size_full().into_any_element();
            }
            return around(self.message(
                cx,
                "Your rules hide every book here",
                "Go to the next page, or change what is blocked in Settings.",
                None,
                vec![
                    self.button(cx, "open-blocked", Primary, "Open Settings", |s, w, c| {
                        s.visit(Place::Settings.tab(), w, c)
                    }),
                ],
            ));
        }
        let shelf = &self.shelves[self.tab];
        let open = |id: &'static str, label: &'static str, tab: usize| {
            self.button(cx, id, Primary, label, move |s, w, c| s.visit(tab, w, c))
        };
        let sites = || {
            vec![
                open("empty-exhentai", "Open ExHentai", 1),
                open("empty-nhentai", "Open nhentai", 8),
            ]
        };
        if self.tab != 0 && shelf.facets.held > 0 {
            return around(self.message(
                cx,
                "No book fits these filters",
                "Take one away, or search for something else.",
                None,
                vec![self.button(
                    cx,
                    "clear-filters",
                    Primary,
                    "Show all books",
                    Self::clear_library_filters,
                )],
            ));
        }
        let import = |label: &'static str| {
            self.action(cx, "empty-import", Primary, Icon::Plus, label, |s, w, c| {
                s.visit(9, w, c)
            })
        };
        let (title, text, actions) = match (self.tab, self.shelf_view()) {
            (FOLDERS, _) => (
                "No folders yet",
                "Folders you import keep their name here, with every book in them.",
                vec![import("Import folders or ZIP files")],
            ),
            (_, LibraryView::Reading) => (
                "No book is open halfway",
                "Start any book and it waits here at the page you left.",
                vec![open("empty-library", "Open the library", 2)],
            ),
            (_, LibraryView::History) => (
                "Nothing read yet",
                "Every book you read is listed here by day.",
                sites(),
            ),
            (_, LibraryView::Favorites) => (
                "No favorites yet",
                "Choose Favorite on any book, or press V while a cover is selected.",
                sites(),
            ),
            (_, LibraryView::Later) => (
                "Nothing saved for later",
                "Choose Later on any book, or press L while a cover is selected.",
                sites(),
            ),
            _ => {
                let mut actions = vec![import("Import folders or ZIP files")];
                actions.extend(sites());
                (
                    "Your library is empty",
                    "Open a site, or add the books you already have.",
                    actions,
                )
            }
        };
        around(self.message(cx, title, text, None, actions))
    }

    fn open_card(&mut self, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.collections.held) {
            return;
        }
        let Some(g) = self.book_at(index).cloned() else {
            return;
        };
        let shelf = &mut self.shelves[self.tab];
        shelf.selected = index;
        shelf.marked = true;
        if self.active.as_ref().is_some_and(|open| open.url == g.url) {
            self.active = None;
            self.reset_detail();
            self.revealed = None;
            self.lift(&g);
            self.focus.focus(w, cx);
        } else {
            self.shelves[self.tab].opened = Some(Opened {
                url: g.url.clone(),
                index: Some(index),
            });
            self.details(g, w, cx);
            // With track_focus, the handle owns tab order instead of the card's trigger.
            let focus = cx.focus_handle().tab_stop(true);
            self.collections.return_card = Some((self.tab, index, focus.clone()));
            self.source_focus = Some(focus);
        }
    }

    fn read_card(&mut self, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(g) = self.book_at(index).cloned() {
            let page = self.page_of(&g).max(1);
            let shelf = &mut self.shelves[self.tab];
            shelf.selected = index;
            shelf.marked = true;
            self.open_reader(g, page, w, cx);
        }
    }

    fn card_menu(
        &mut self,
        index: usize,
        place: Option<Point<Pixels>>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(g) = self.book_at(index).cloned() else {
            return;
        };
        let shelf = &mut self.shelves[self.tab];
        shelf.selected = index;
        shelf.marked = true;
        let place = place.unwrap_or_else(|| {
            let origin = shelf.scroll.bounds().origin;
            let (left, top) = shelf
                .plan
                .tile(index)
                .map_or((0., 0.), |tile| (tile.left + 24., tile.top + 24.));
            point(
                origin.x + px(left),
                origin.y + px((top - shelf.y()).max(0.)),
            )
        });
        self.book_menu(g, place, w, cx);
    }

    fn keep_card(&mut self, g: &Gallery, favorite: bool) {
        self.lib.keep(g);
        let list = if favorite {
            &mut self.lib.favorites
        } else {
            &mut self.lib.later
        };
        toggle(list, g.url.clone());
        self.invalidate();
        self.save();
    }

    /// Picks books for enhancing together: one, or with `run` all from the last one picked.
    fn pick_cards(&mut self, index: usize, run: bool) {
        let (from, add) = match self.pick_anchor().filter(|_| run) {
            Some(anchor) => (anchor.min(index), true),
            None => (index, false),
        };
        let to = if run {
            self.pick_anchor().unwrap_or(index).max(index)
        } else {
            index
        };
        let books = (from..=to)
            .filter_map(|i| self.book_at(i).map(|g| g.url.clone()))
            .collect();
        self.pick_books(index, books, add);
    }

    fn card_key(
        &mut self,
        index: usize,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = e.keystroke.key.as_str();
        let mods = e.keystroke.modifiers;
        let menu = key == "f10" && mods.shift || key == "menu";
        let copy = key == "c" && (mods.control || mods.platform);
        let plain = mods == Modifiers::default();
        if e.is_held || !(menu || copy || plain && matches!(key, "v" | "l" | "x")) {
            return false;
        }
        if key == "x" {
            self.pick_cards(index, false);
            return true;
        }
        if menu {
            self.card_menu(index, None, w, cx);
            return true;
        }
        let Some(g) = self.book_at(index).cloned() else {
            return false;
        };
        if copy {
            if g.site == Site::Local {
                return false;
            }
            self.status = if copy_text(&g.url, cx) {
                "Gallery link copied."
            } else {
                CLIPBOARD_BUSY
            }
            .into();
        } else {
            self.keep_card(&g, key == "v");
        }
        true
    }

    pub(super) fn shelf_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let shelf = &self.shelves[self.tab];
        if !self.focus.is_focused(w) || shelf.items.is_empty() {
            return false;
        }
        let opened = shelf.opened.as_ref().and_then(|opened| opened.index);
        let selected = opened
            .filter(|_| self.active.is_some())
            .unwrap_or(shelf.selected);
        let chosen = shelf.marked || self.active.is_some();
        if chosen && self.card_key(selected, e, w, cx) {
            return true;
        }
        if e.keystroke.modifiers != Modifiers::default() {
            return false;
        }
        let key = e.keystroke.key.as_str();
        match key {
            "enter" | "space" if chosen && !e.is_held => {
                if key == "space" {
                    self.read_card(selected, w, cx);
                } else {
                    self.open_card(selected, w, cx);
                }
                return true;
            }
            "left" | "right" | "up" | "down" | "home" | "end" | "pageup" | "pagedown" => (),
            _ => return false,
        }
        let next = if chosen {
            self.shelves[self.tab].plan.step(selected, key)
        } else {
            let shelf = &self.shelves[self.tab];
            shelf.plan.first_at(shelf.y()).map(|tile| tile.index)
        };
        let Some(next) = next else {
            return true;
        };
        if self.active.is_some() {
            self.open_card(next, w, cx);
        } else {
            self.shelves[self.tab].select(next);
            if next != selected {
                let direction = if next > selected {
                    ShelfScroll::Down
                } else {
                    ShelfScroll::Up
                };
                self.turn_bar(direction, w, cx);
            }
        }
        true
    }

    fn day_text(&self, day: Day) -> String {
        const MONTHS: [&str; 12] = [
            "January",
            "February",
            "March",
            "April",
            "May",
            "June",
            "July",
            "August",
            "September",
            "October",
            "November",
            "December",
        ];
        match day {
            Day::Today => self.tr("Today").to_owned(),
            Day::Yesterday => self.tr("Yesterday").to_owned(),
            Day::Earlier => self.tr("Earlier").to_owned(),
            Day::Date { day, month, year } => {
                let pattern = if year.is_some() {
                    "{day} {month} {year}"
                } else {
                    "{day} {month}"
                };
                let month = MONTHS[usize::from(month.clamp(1, 12)) - 1];
                self.tr(pattern)
                    .replace("{day}", &day.to_string())
                    .replace("{month}", self.tr(month))
                    .replace("{year}", &year.unwrap_or_default().to_string())
            }
        }
    }

    fn day_head(&self, index: usize) -> AnyElement {
        let day = self.shelves[self.tab]
            .days
            .get(index)
            .map_or(Day::Earlier, |(day, _)| *day);
        heading(self.day_text(day), 18.)
            .mt(px(18.))
            .truncate()
            .into_any_element()
    }
}
