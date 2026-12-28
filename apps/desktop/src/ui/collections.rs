mod browse;
mod home;
mod menu;
mod style;

use super::*;
use ButtonKind::*;
use std::{cell::Cell, rc::Rc, sync::OnceLock};

#[derive(Default)]
pub(super) struct Shelf {
    pub(super) dirty: bool,
    pub(super) scroll: UniformListScrollHandle,
    home: ScrollHandle,
    direction: Option<ShelfScroll>,
    bar_focus: Option<FocusHandle>,
    sections: HashMap<usize, Vec<usize>>,
    home_count: usize,
    from_home: bool,
    local: Option<browse::LocalBrowser>,
    has_local: bool,
    history: HistoryPage,
    overlay: Option<menu::Overlay>,
    press: Option<Task<()>>,
    preview: Option<Layout>,
    drag: Option<f32>,
    panel_width: f32,
    tags: bool,
    mode: Option<Layout>,
    pub(super) items: Vec<usize>,
    pub(super) columns: usize,
    pub(super) selected: usize,
    highlight: bool,
    flow: Vec<Vec<Tile>>,
    extent: f32,
    cell_width: f32,
    anchor: Option<usize>,
}
#[derive(Clone, Copy)]
struct Tile {
    index: usize,
    top: f32,
    height: f32,
}

impl Shelf {
    pub(super) fn top_index(&self) -> usize {
        let columns = self.columns.max(1);
        let rows = self.items.len().div_ceil(columns);
        if rows == 0 {
            return 0;
        }
        let state = self.scroll.0.borrow();
        let y = -f32::from(state.base_handle.offset().y);
        match self.mode {
            Some(Layout::Gallery) => self.selected,
            Some(Layout::Waterfall) => self
                .flow
                .iter()
                .filter_map(|lane| {
                    let i = lane.partition_point(|tile| tile.top <= y);
                    lane.get(i.saturating_sub(1))
                        .filter(|tile| tile.top + tile.height + 128. > y)
                        .map(|tile| tile.index / columns)
                })
                .min()
                .unwrap_or(0),
            _ => {
                if let Some(request) = state.deferred_scroll_to_item {
                    return request.item_index.min(rows - 1);
                }
                let height = state
                    .last_item_size
                    .map_or(0., |size| f32::from(size.contents.height) / rows as f32);
                if height > 0. {
                    ((y / height).floor() as usize).min(rows - 1)
                } else {
                    0
                }
            }
        }
    }
    fn current_item(&self) -> usize {
        if self.mode == Some(Layout::Gallery) {
            return self.selected;
        }
        let state = self.scroll.0.borrow();
        let y = -f32::from(state.base_handle.offset().y);
        let top = self.top_index();
        if self.mode == Some(Layout::Waterfall) {
            let bottom = y + f32::from(state.base_handle.bounds().size.height);
            if self.highlight
                && self
                    .flow
                    .iter()
                    .flatten()
                    .any(|tile| tile.index == self.selected && tile.top >= y && tile.top < bottom)
            {
                return self.selected;
            }
            return self
                .flow
                .iter()
                .filter_map(|lane| {
                    lane.get(lane.partition_point(|tile| tile.top + tile.height < y))
                })
                .map(|tile| tile.index)
                .min()
                .unwrap_or_default();
        }
        let columns = self.columns.max(1);
        let rows = self.items.len().div_ceil(columns);
        let visible = state.last_item_size.map_or(1, |size| {
            (f32::from(size.item.height) * rows as f32 / f32::from(size.contents.height).max(1.))
                .ceil() as usize
        });
        if self.highlight && (top..top + visible).contains(&(self.selected / columns)) {
            self.selected
        } else {
            top * columns
        }
    }
    pub(super) fn reset(&mut self) {
        self.direction = None;
        self.history = HistoryPage::default();
        self.press = None;
        self.overlay = None;
        self.preview = None;
        self.mode = None;
        self.items.clear();
        self.dirty = true;
        self.highlight = false;
        self.selected = 0;
        self.anchor = None;
        self.scroll = UniformListScrollHandle::new();
        self.home = ScrollHandle::new();
    }
    pub(super) fn jump(&mut self, index: usize) {
        self.selected = index.min(self.items.len().saturating_sub(1));
        self.highlight = true;
        if self.mode == Some(Layout::Waterfall) {
            if let Some(tile) = self
                .flow
                .iter()
                .flatten()
                .find(|tile| tile.index == self.selected)
            {
                self.scroll
                    .0
                    .borrow()
                    .base_handle
                    .set_offset(point(px(0.), px(-tile.top)));
            }
        } else if self.mode == Some(Layout::Gallery) {
            self.scroll
                .0
                .borrow()
                .base_handle
                .set_offset(Point::default());
        } else if self.selected == 0 {
            self.scroll.scroll_to_item_strict(0, ScrollStrategy::Top);
        } else {
            self.scroll
                .scroll_to_item(self.selected / self.columns.max(1), ScrollStrategy::Nearest);
        }
    }
}

fn site_short(site: Site) -> &'static str {
    match site {
        Site::Eh => "EH",
        Site::Ex => "ExH",
        Site::Nh => "NH",
        Site::Local => "LOC",
    }
}

fn sort_items(items: &mut [usize], data: &[Gallery], order: SortOrder) {
    match order {
        SortOrder::Recent => {}
        SortOrder::TitleAsc => items.sort_by_cached_key(|i| data[*i].title.to_lowercase()),
        SortOrder::PagesDesc => items.sort_by(|a, b| {
            data[*b]
                .pages
                .cmp(&data[*a].pages)
                .then_with(|| data[*a].title.cmp(&data[*b].title))
        }),
    }
}

impl Desk {
    pub(super) fn first_visit(&self, cx: &Context<Self>) -> AnyElement {
        static DAY: OnceLock<Arc<Image>> = OnceLock::new();
        static NIGHT: OnceLock<Arc<Image>> = OnceLock::new();
        let picture = if self.lib.dark {
            art(include_bytes!("../../assets/desk-dark.png"), &NIGHT)
        } else {
            art(include_bytes!("../../assets/desk.png"), &DAY)
        };
        let compact = self.viewport.1 < 480.;
        let width = if compact {
            154.
        } else {
            (self.viewport.1 * 0.36).min(320.)
        };
        let group = column()
            .items_center()
            .gap(px(if compact { 12. } else { 20. }))
            .child(mark(self.lib.dark, 104., false))
            .child(heading(
                self.tr("Find your first book"),
                if compact { 24. } else { 32. },
            ))
            .child(
                row()
                    .flex_wrap()
                    .justify_center()
                    .child(self.button(
                        cx,
                        "begin-discover",
                        Primary,
                        "Discover galleries",
                        |s, w, c| {
                            s.navigate(1);
                            s.input.focus_handle(c).focus(w, c);
                        },
                    ))
                    .child(self.button(cx, "begin-sources", Quiet, "Set up sources", Self::setup)),
            );
        column()
            .id("first-visit")
            .size_full()
            .overflow_y_scroll()
            .child(
                div()
                    .min_h_full()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(!compact || self.available < 505., |d| d.flex_col())
                    .gap(px(16.))
                    .pb(px(if compact { 12. } else { 56. }))
                    .child(
                        img(picture)
                            .flex_shrink_0()
                            .w(px(width))
                            .h(px(width * 0.76))
                            .object_fit(ObjectFit::Contain),
                    )
                    .child(group),
            )
            .into_any_element()
    }
    pub(super) fn set_layout(&mut self, mode: Layout) {
        self.lib.layouts.insert(self.tab, mode);
        self.search_tools = discover::Tools::Closed;
        self.save();
    }
    fn cycle_sort(&mut self) {
        self.lib.sort = self.lib.sort.next();
        for shelf in &mut self.shelves {
            shelf.dirty = true;
        }
        if !self.dashboard() {
            self.shelves[self.tab].reset();
        }
        self.save();
    }
    pub(super) fn view_options(&self, cx: &Context<Self>) -> AnyElement {
        column()
            .gap_2()
            .child(self.style_picker(cx))
            .child(
                row()
                    .flex_wrap()
                    .child(self.button(
                        cx,
                        "mode-sort",
                        Secondary,
                        self.lib.sort.label(),
                        |s, _, _| s.cycle_sort(),
                    ))
                    .child(self.button(
                        cx,
                        "mode-density",
                        Secondary,
                        format!("Covers · {}", self.lib.density.label()),
                        |s, _, _| {
                            s.lib.density = s.lib.density.next();
                            s.invalidate();
                            s.save();
                        },
                    ))
                    .child(self.button(
                        cx,
                        "mode-tags",
                        if self.lib.show_tags {
                            Selected
                        } else {
                            Secondary
                        },
                        "Show tags",
                        |s, _, _| {
                            s.lib.show_tags = !s.lib.show_tags;
                            s.invalidate();
                            s.save();
                        },
                    ))
                    .child(self.button(
                        cx,
                        "mode-side",
                        Secondary,
                        if self.lib.right_cover {
                            "Cover · Right"
                        } else {
                            "Cover · Left"
                        },
                        |s, _, _| {
                            s.lib.right_cover = !s.lib.right_cover;
                            s.save();
                        },
                    ))
                    .child(self.button(
                        cx,
                        "mode-hide-title",
                        if self.lib.hide_titles {
                            Selected
                        } else {
                            Secondary
                        },
                        "Hide titles",
                        |s, _, _| {
                            s.lib.hide_titles = !s.lib.hide_titles;
                            s.invalidate();
                            s.save();
                        },
                    )),
            )
            .into_any_element()
    }
    fn collection_info(&self, cx: &Context<Self>) -> AnyElement {
        let t = self.theme();
        let total = self.shelves[self.tab].items.len();
        let mut strip = row().w_full().flex_shrink_0().gap_1().child(meta(
            format!("{total} {}", if total == 1 { "book" } else { "books" }),
            t,
        ));
        if self.available >= 488. {
            strip =
                strip.child(
                    self.button(cx, "sort", Quiet, self.lib.sort.label(), |s, _, _| {
                        s.cycle_sort()
                    }),
                );
        }
        strip = strip.child(div().flex_1());
        let mut switcher = row()
            .gap(px(2.))
            .p(px(2.))
            .rounded(px(6.))
            .bg(rgb(t.surface_1))
            .border_1()
            .border_color(rgb(t.rule));
        for mode in [
            Layout::List,
            Layout::Gallery,
            Layout::Grid,
            Layout::Waterfall,
        ] {
            let selected = self.shelf_layout() == mode;
            let id = format!("view-{mode:?}");
            switcher = switcher.child(
                self.trigger(id, mode.label(), cx, move |s, _, _| s.set_layout(mode))
                    .h(px(28.))
                    .min_w(px(28.))
                    .px(px(6.))
                    .gap_1()
                    .flex()
                    .justify_center()
                    .items_center()
                    .aria_selected(selected)
                    .rounded(px(4.))
                    .text_color(rgb(if selected { t.ink } else { t.muted }))
                    .hover(move |h| h.bg(rgb(t.surface_2)).text_color(rgb(t.ink)))
                    .when(selected, |d| {
                        d.bg(rgb(t.selection)).font_weight(FontWeight::SEMIBOLD)
                    })
                    .child(
                        shell::layout_icon(mode)
                            .draw(15., if selected { t.primary } else { t.muted }),
                    )
                    .when(self.available >= 740., |d| d.child(self.tr(mode.label()))),
            );
        }
        strip = strip.child(switcher);
        strip.into_any_element()
    }
    fn data(&self) -> &[Gallery] {
        if self.tab == 1 {
            self.catalog.items()
        } else {
            &self.lib.entries
        }
    }
    fn book_at(&self, index: usize) -> Option<&Gallery> {
        self.data().get(*self.shelves[self.tab].items.get(index)?)
    }
    fn position(&self, g: &Gallery) -> usize {
        self.lib
            .progress
            .get(&g.url)
            .copied()
            .unwrap_or(0)
            .min(g.pages)
    }
    fn book_title(&self, g: &Gallery) -> String {
        if self.lib.hide_titles {
            g.artist().unwrap_or(g.site.name()).to_owned()
        } else {
            g.title.clone()
        }
    }
    fn prepare_shelf(&mut self) {
        let mode = self.shelf_layout();
        let target = match self.lib.density {
            Density::Small => 116.,
            Density::Medium => 152.,
            Density::Large => 208.,
        };
        let cols = if matches!(mode, Layout::Flat | Layout::List | Layout::Gallery) {
            1
        } else {
            let fitting = theme::columns(self.available, target);
            if mode == Layout::Waterfall {
                self.lib.shelf_options.columns(fitting)
            } else {
                fitting
            }
        };
        let width = ((self.available + theme::GUTTER) / cols as f32 - theme::GUTTER)
            .floor()
            .min(320.);
        let shelf = &mut self.shelves[self.tab];
        shelf.panel_width = self.available;
        let refresh = shelf.dirty || shelf.mode.is_none();
        let changed = shelf.mode != Some(mode)
            || shelf.columns != cols
            || shelf.cell_width != width
            || shelf.tags != self.lib.show_tags;
        if !refresh && !changed {
            return;
        }
        if changed && shelf.mode.is_some() && shelf.anchor.is_none() {
            shelf.anchor = Some(shelf.current_item());
        }
        if refresh && self.tab == 2 {
            shelf.has_local = self
                .lib
                .entries
                .iter()
                .any(|g| g.site == Site::Local && !self.lib.blocking.gallery(g));
            if let Some(local) = &mut shelf.local
                && local.selected.is_none()
            {
                local.groups = self.lib.local_groups(&self.query);
            }
        }
        let items = if refresh {
            if self.tab == 1 {
                let data = self.catalog.items();
                let mut indices: Vec<_> = data
                    .iter()
                    .enumerate()
                    .filter(|(_, g)| !self.lib.blocking.gallery(g))
                    .map(|(i, _)| i)
                    .collect();
                sort_items(&mut indices, data, self.lib.sort);
                indices
            } else if self.tab == 4 {
                shelf.history = self.lib.history_page(&self.query, shelf.history.page);
                std::mem::take(&mut shelf.history.items)
                    .into_iter()
                    .filter(|i| {
                        self.lib
                            .entries
                            .get(*i)
                            .is_some_and(|g| self.matches_shelf_language(g))
                    })
                    .collect()
            } else if shelf.browsing_groups() {
                Vec::new()
            } else {
                let group = shelf
                    .local
                    .as_ref()
                    .and_then(|browser| browser.selected.clone());
                let view = match self.tab {
                    0 => LibraryView::Home,
                    5 => LibraryView::Favorites,
                    6 => LibraryView::Later,
                    _ => LibraryView::Library,
                };
                let by_url: HashMap<_, _> = self
                    .lib
                    .entries
                    .iter()
                    .enumerate()
                    .map(|(i, g)| (g.url.as_str(), i))
                    .collect();
                self.lib
                    .filtered(view, &self.query, self.lib.sort)
                    .into_iter()
                    .filter(|g| self.matches_shelf_language(g))
                    .filter(|g| {
                        group
                            .as_deref()
                            .is_none_or(|name| g.local_group() == Some(name))
                    })
                    .filter_map(|g| by_url.get(g.url.as_str()).copied())
                    .collect()
            }
        } else {
            std::mem::take(&mut self.shelves[self.tab].items)
        };
        let mut lanes = Vec::new();
        let mut extent = 0f32;
        if mode == Layout::Waterfall {
            lanes = vec![vec![]; cols];
            let mut heights = vec![0f32; cols];
            for (index, i) in items.iter().copied().enumerate() {
                let Some(g) = self.data().get(i) else {
                    continue;
                };
                let (lane, top) = heights
                    .iter()
                    .copied()
                    .enumerate()
                    .min_by(|a, b| a.1.total_cmp(&b.1))
                    .unwrap_or((0, 0.));
                let ratio = self
                    .image_size(g, 0)
                    .filter(|(w, _)| *w != 0)
                    .map_or(1.5, |(w, h)| (h as f32 / w as f32).clamp(0.5, 2.2));
                let height = (width * ratio).round();
                lanes[lane].push(Tile { index, top, height });
                let label = if self.lib.hide_titles {
                    g.artist().unwrap_or(g.site.name())
                } else {
                    g.title.as_str()
                };
                let title_height = if label.chars().count() as f32 * 8. > width {
                    40.
                } else {
                    20.
                };
                heights[lane] =
                    top + height + title_height + 64. + if self.lib.show_tags { 28. } else { 0. };
                extent = extent.max(heights[lane]);
            }
        }
        let shelf = &mut self.shelves[self.tab];
        if changed {
            shelf.scroll = UniformListScrollHandle::new();
        }
        shelf.dirty = false;
        shelf.mode = Some(mode);
        shelf.tags = self.lib.show_tags;
        shelf.items = items;
        shelf.columns = cols;
        shelf.cell_width = width;
        shelf.flow = lanes;
        shelf.extent = extent;
        shelf.selected = shelf.selected.min(shelf.items.len().saturating_sub(1));
        if !shelf.items.is_empty()
            && let Some(i) = shelf.anchor.take()
        {
            shelf.jump(i);
            if !matches!(mode, Layout::Waterfall | Layout::Gallery) {
                shelf
                    .scroll
                    .scroll_to_item_strict(shelf.selected / cols, ScrollStrategy::Top);
            }
        }
    }
    fn empty_shelf(&self, cx: &Context<Self>) -> AnyElement {
        let t = self.theme();
        let has_books = match self.tab {
            4 => !self.lib.history.is_empty(),
            5 => !self.lib.favorites.is_empty(),
            6 => !self.lib.later.is_empty(),
            _ => !self.lib.entries.is_empty(),
        };
        let filtered = has_books
            && (!self.query.is_empty()
                || self.query.source.is_some()
                || self.shelves[self.tab].local.is_some());
        let mut out = column()
            .id("empty-shelf")
            .size_full()
            .gap_3()
            .overflow_y_scroll()
            .pt_3();
        if self.tab == 1 {
            let searching = Site::ALL
                .iter()
                .any(|s| matches!(self.catalog.state(*s), Some(SourceState::Loading)));
            let started = Site::ALL.iter().any(|s| self.catalog.state(*s).is_some());
            let label = if self.catalog.no_hits() {
                "No results"
            } else if searching {
                "Searching…"
            } else if !self.catalog.items().is_empty() {
                "Results hidden by your rules"
            } else if started {
                "Check source status"
            } else {
                "Browse galleries"
            };
            out = out.child(heading(self.tr(label), 18.));
            if !started {
                out=out.child(self.feeds(cx)).child(meta("Type a title or choose a tag. Use ↑ ↓, Enter to include and Shift+Enter to exclude.",t));
                if !self.lib.searches.is_empty() {
                    out = out.child(self.saved_panel(cx));
                }
            } else if Site::ALL
                .into_iter()
                .any(|site| self.catalog.has_more(site))
            {
                let mut choices = row().flex_wrap();
                for site in Site::ALL
                    .into_iter()
                    .filter(|site| self.catalog.has_more(*site))
                {
                    choices = choices.child(self.button(
                        cx,
                        format!("empty-next-{site:?}"),
                        Secondary,
                        format!("{} · {}", self.tr("More"), site.name()),
                        move |s, _, _| {
                            if let Some(request) = s.catalog.more(site) {
                                s.send_request(request);
                            }
                        },
                    ));
                }
                out = out.child(choices);
            } else if !searching {
                out = out.child(meta(
                    "Change the terms or source, or clear the filters to start again.",
                    t,
                ));
            }
        } else if self.tab == 4 && self.shelves[4].history.unavailable > 0 {
            out = out
                .child(heading("History page unavailable", 18.))
                .child(meta(
                    "These books are missing from Library. Restore them and retry this page.",
                    t,
                ));
        } else {
            let label = if filtered {
                "No matching books"
            } else {
                match self.tab {
                    4 => "No reading history",
                    5 => "No favorites yet",
                    6 => "Nothing saved for later",
                    _ => "No books here yet",
                }
            };
            out = out
                .child(heading(self.tr(label), 24.))
                .child(meta(
                    if filtered {
                        "Clear your filters or find a new book in Discover."
                    } else {
                        match self.tab {
                            4 => "Open a page to keep your place here.",
                            5 => "Use Favorite on a book to keep it here.",
                            6 => "Choose Read later on a book to save it for another day.",
                            _ => "Find a gallery or open a local folder or archive.",
                        }
                    },
                    t,
                ))
                .child(
                    row()
                        .flex_wrap()
                        .child(self.button(
                            cx,
                            "explore-books",
                            Primary,
                            "Discover galleries",
                            |s, w, c| {
                                s.navigate(1);
                                s.input.focus_handle(c).focus(w, c);
                            },
                        ))
                        .child(self.button(
                            cx,
                            "import-books",
                            Quiet,
                            "Add local books",
                            |s, _, _| {
                                s.navigate(7);
                                s.settings.section = settings::Section::Storage;
                            },
                        )),
                );
        }
        out.into_any_element()
    }
    fn dashboard(&self) -> bool {
        self.tab == 0
            && !self.lib.simple_home
            && self.query.is_empty()
            && self.query.source.is_none()
    }
    pub(super) fn render_collection(
        &mut self,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if self.search_tools != discover::Tools::View {
            self.shelves[self.tab].preview = None;
        }
        if self.dashboard() {
            self.prepare_home(None);
        } else {
            self.prepare_shelf();
        }
        let mut out = column()
            .relative()
            .size_full()
            .gap(px(8.))
            .overflow_hidden()
            .capture_any_mouse_up(cx.listener(|s, _, _, _| {
                s.shelves[s.tab].press = None;
            }))
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|s, _, _, _| s.shelves[s.tab].press = None),
            );
        if self.active.is_none() {
            let mut tools = row()
                .w_full()
                .flex_shrink_0()
                .gap_1()
                .child(div().min_w_0().flex_1().child(self.toolbar(cx)));
            if self.lib.shelf_options.return_top {
                tools = tools.child(self.icon_button(
                    cx,
                    "shelf-top",
                    Icon::Up,
                    "Return to top",
                    |s, _, _| s.return_top(),
                ));
            }
            out = out.child(tools);
            if self.tab == 1 {
                out = out
                    .child(self.render_advanced(cx))
                    .children(self.source_status(cx));
            }
            out = out.children(self.browse_controls(cx));
        }
        let body = if self.dashboard() {
            self.home(cx)
        } else if let Some(groups) = self.group_rows(cx) {
            groups
        } else if self.shelves[self.tab].items.is_empty() {
            self.empty_shelf(cx)
        } else {
            if self.viewport.1 >= 510. {
                out = out.child(self.collection_info(cx));
            }
            self.shelf_body(cx)
        };
        out.child(body)
            .children(self.shelf_navigation(cx))
            .children(self.shelf_overlay(cx))
            .into_any_element()
    }
    fn prefetch(&self, indices: impl Iterator<Item = usize>) {
        if !self.lib.shelf_options.prefetch || self.lib.no_images || self.lib.hide_covers {
            return;
        }
        for g in indices.take(4).filter_map(|i| self.book_at(i)) {
            self.image(g, 0);
        }
    }
    fn shelf_navigation(&mut self, cx: &Context<Self>) -> Option<AnyElement> {
        if self.active.is_some() {
            return None;
        }
        let shelf = &mut self.shelves[self.tab];
        if !self.lib.shelf_options.bar.visible_after(shelf.direction) {
            return None;
        }
        let focus = shelf.bar_focus.get_or_insert_with(|| cx.focus_handle());
        let mut bar = row()
            .id("shelf-navigation")
            .role(Role::Navigation)
            .aria_label("Bottom navigation")
            .track_focus(focus)
            .tab_stop(false)
            .w_full()
            .h(px(40.))
            .flex_shrink_0()
            .gap_1()
            .justify_center();
        let t = self.theme();
        let show_names = self.available >= 896.;
        for tab in self.ordered_tabs().into_iter().chain([7]) {
            let (name, icon) = NAV[tab];
            let name = self.tr(name);
            let selected = self.tab == tab;
            let item = self
                .trigger(
                    format!("bottom-nav-{tab}"),
                    format!("{name} · Ctrl+{}", tab + 1),
                    cx,
                    move |s, w, c| {
                        if s.tab != tab {
                            s.navigate(tab);
                        }
                        s.focus.focus(w, c);
                    },
                )
                .aria_selected(selected)
                .aria_keyshortcuts(format!("Control+{}", tab + 1))
                .flex()
                .items_center()
                .justify_center()
                .gap_1()
                .h(px(40.))
                .min_w(px(32.))
                .flex_1()
                .max_w(px(if show_names { 144. } else { 64. }))
                .rounded(px(6.))
                .text_color(rgb(t.muted))
                .when(selected, |d| {
                    d.bg(rgb(t.selection))
                        .text_color(rgb(t.ink))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(div().w(px(3.)).h(px(18.)).rounded_full().bg(rgb(t.primary)))
                })
                .hover(move |d| d.bg(rgb(t.surface_2)).text_color(rgb(t.ink)))
                .child(icon.draw(16., if selected { t.primary } else { t.muted }))
                .when(show_names, |d| {
                    d.child(div().min_w_0().truncate().child(name))
                });
            bar = bar.child(item);
        }
        Some(bar.into_any_element())
    }
    fn shelf_scroll(
        &self,
        handle: ScrollHandle,
        cx: &Context<Self>,
    ) -> impl Fn(&ScrollEvent, &mut Window, &mut App) + 'static {
        let rate = self.lib.reader.wheel_scale();
        cx.listener(move |s, e: &ScrollEvent, w, c| {
            let delta = e.delta.pixel_delta(w.line_height());
            if delta.y == px(0.) {
                return;
            }
            if rate != 1. && !e.delta.precise() {
                let mut offset = handle.offset();
                offset.y += delta.y * (rate - 1.);
                handle.set_offset(offset);
            }
            if handle.max_offset().y <= px(0.) || delta.x.abs() > delta.y.abs() {
                return;
            }
            let mode = s.lib.shelf_options.bar;
            let shelf = &mut s.shelves[s.tab];
            let was_visible = mode.visible_after(shelf.direction);
            shelf.direction = Some(if delta.y < px(0.) {
                ShelfScroll::Down
            } else {
                ShelfScroll::Up
            });
            if mode.visible_after(shelf.direction) != was_visible {
                if was_visible
                    && shelf
                        .bar_focus
                        .as_ref()
                        .is_some_and(|focus| focus.contains_focused(w, c))
                {
                    s.focus.focus(w, c);
                }
                c.notify();
            }
        })
    }
    fn shelf_body(&self, cx: &Context<Self>) -> AnyElement {
        let mode = self.shelf_layout();
        let shelf = &self.shelves[self.tab];
        match mode {
            Layout::Gallery => self.gallery_view(cx),
            Layout::Waterfall => self.waterfall(cx),
            _ => {
                let count = shelf.items.len().div_ceil(shelf.columns);
                uniform_list(
                    ("shelf", self.tab),
                    count,
                    cx.processor(move |s, range: std::ops::Range<usize>, _, c| {
                        let end = range.end * s.shelves[s.tab].columns;
                        let rows = range.map(|idx| s.shelf_row(idx, mode, c)).collect();
                        if mode != Layout::Flat {
                            s.prefetch(end..end + 4);
                        }
                        rows
                    }),
                )
                .with_width_from_item(Some(shelf.top_index()))
                .on_scroll(self.shelf_scroll(shelf.scroll.0.borrow().base_handle.clone(), cx))
                .track_scroll(&shelf.scroll)
                .flex_1()
                .min_h_0()
                .w_full()
                .into_any_element()
            }
        }
    }
    pub(super) fn shelf_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let mods = e.keystroke.modifiers;
        if !self.focus.is_focused(w)
            || mods.alt
            || mods.control
            || mods.platform
            || mods.shift
            || self.dashboard()
            || self.shelves[self.tab].browsing_groups()
        {
            return false;
        }
        let shelf = &mut self.shelves[self.tab];
        let n = shelf.items.len();
        if n == 0 {
            return false;
        }
        let i = shelf.selected;
        let k = shelf.columns.max(1);
        let next = match e.keystroke.key.as_str() {
            "left" if i > 0 => i - 1,
            "right" if i + 1 < n => i + 1,
            "up" => i.saturating_sub(k),
            "down" => i + k,
            "home" => 0,
            "end" => n - 1,
            "pageup" => i.saturating_sub(k * 3),
            "pagedown" => i + k * 3,
            "enter" | "space" => {
                if let Some(g) = self.book_at(i).cloned() {
                    if e.keystroke.key == "space" && g.pages > 0 {
                        let p = self.position(&g);
                        self.open_reader(g, p, w, cx);
                    } else {
                        self.details(g, w, cx);
                    }
                }
                return true;
            }
            _ => return false,
        };
        shelf.jump(next);
        if shelf.selected != i
            && matches!(
                e.keystroke.key.as_str(),
                "up" | "down" | "home" | "end" | "pageup" | "pagedown"
            )
        {
            shelf.direction = Some(if shelf.selected > i {
                ShelfScroll::Down
            } else {
                ShelfScroll::Up
            });
        }
        true
    }
    fn measured_cover(
        &self,
        g: &Gallery,
        width: f32,
        height: f32,
        origin: Rc<Cell<Option<Bounds<Pixels>>>>,
    ) -> Div {
        div()
            .flex_shrink_0()
            .w(px(width))
            .h(px(height))
            .on_children_prepainted(move |bounds, _, _| origin.set(bounds.first().copied()))
            .child(self.cover(g, width, height))
    }
    pub(super) fn cover_frame(
        &self,
        g: &Gallery,
        width: f32,
        height: f32,
        origin: Rc<Cell<Option<Bounds<Pixels>>>>,
    ) -> Div {
        let t = self.theme();
        let p = self.position(g);
        let scrim = 0x110f0d;
        let ink = 0xf5f0e6;
        let offline = self.offline(g);
        let mut frame = div()
            .relative()
            .flex_shrink_0()
            .w(px(width))
            .h(px(height))
            .rounded(px(6.))
            .overflow_hidden()
            .border_1()
            .border_color(rgb(t.rule))
            .bg(rgb(t.surface_1))
            .child(self.measured_cover(g, width, height, origin));
        if self.tab == 1 {
            let mut tl = row()
                .absolute()
                .top(px(6.))
                .left(px(6.))
                .gap(px(4.))
                .child(cover_badge(site_short(g.site), scrim, ink));
            if offline {
                tl = tl.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .px(px(4.))
                        .py(px(2.))
                        .rounded(px(4.))
                        .bg(rgb(scrim))
                        .child(Icon::Check.draw(11., 0xe86b56)),
                );
            }
            frame = frame.child(tl);
        } else if offline {
            frame = frame.child(
                div()
                    .absolute()
                    .top(px(6.))
                    .left(px(6.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .px(px(4.))
                    .py(px(2.))
                    .rounded(px(4.))
                    .bg(rgb(scrim))
                    .child(Icon::Check.draw(11., 0xe86b56)),
            );
        }
        frame = frame.child(
            div()
                .absolute()
                .top(px(6.))
                .right(px(6.))
                .child(cover_badge(g.language_code(), scrim, ink)),
        );
        if g.pages > 0 {
            frame = frame.child(
                div()
                    .absolute()
                    .bottom(px(if p > 0 { 7. } else { 6. }))
                    .right(px(6.))
                    .child(cover_badge(format!("{}p", g.pages), scrim, ink)),
            );
        }
        if p > 0 && g.pages > 0 {
            let fraction = p.min(g.pages) as f32 / g.pages as f32;
            frame = frame.child(
                div()
                    .absolute()
                    .bottom_0()
                    .left_0()
                    .right_0()
                    .h(px(3.))
                    .bg(rgba(0x110f0dcc))
                    .child(div().h_full().w(relative(fraction)).bg(rgb(t.primary))),
            );
        }
        frame
    }
    pub(super) fn card_tags(
        &self,
        g: &Gallery,
        scope: &str,
        limit: usize,
        cx: &Context<Self>,
    ) -> Div {
        let t = self.theme();
        let (tags, rest) = g.curated_tags(limit);
        let wrap = scope.starts_with("home-") || scope == "feature";
        let mut strip = row()
            .gap(px(4.))
            .w_full()
            .overflow_hidden()
            .when(wrap, |d| d.flex_wrap());
        for tag in tags {
            let picked = tag.clone();
            let label = self.tag_label(tag);
            strip = strip.child(self.tag_chip(
                cx,
                format!("{scope}-tag-{}-{}:{}", g.url, tag.kind, tag.name),
                tag,
                label,
                TagTone::Normal,
                move |s, w, c| s.follow_tag(picked.clone(), w, c),
            ));
        }
        if rest > 0 {
            strip = strip.child(
                div()
                    .px(px(5.))
                    .py(px(2.))
                    .rounded(px(5.))
                    .bg(rgb(t.surface_2))
                    .text_color(rgb(t.muted))
                    .text_size(px(10.))
                    .line_height(px(14.))
                    .flex_shrink_0()
                    .child(format!("+{rest}")),
            );
        }
        strip
    }
    fn remember_card(&mut self, url: &str) {
        if !self.dashboard()
            && let Some(index) = self.shelves[self.tab]
                .items
                .iter()
                .position(|i| self.data().get(*i).is_some_and(|g| g.url == url))
        {
            let shelf = &mut self.shelves[self.tab];
            shelf.selected = index;
            shelf.highlight = true;
        }
    }
    fn item_action(
        &self,
        g: &Gallery,
        scope: &str,
        origin: Rc<Cell<Option<Bounds<Pixels>>>>,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let item = g.clone();
        let caption = self.book_title(g);
        let t = self.theme();
        let card = self
            .trigger(format!("{scope}-{}", g.url), caption, cx, move |s, w, c| {
                if s.shelves[s.tab].overlay.is_some() {
                    return;
                }
                s.remember_card(&item.url);
                s.cover_origin = origin.get();
                s.details(item.clone(), w, c);
            })
            .hover(move |h| h.bg(rgb(t.surface_1)))
            .active(move |h| h.bg(rgb(t.selection)));
        self.card_menu(card, g, cx)
    }
    fn read_action(&self, g: &Gallery, scope: &str, cx: &Context<Self>) -> AnyElement {
        if g.pages == 0 {
            return meta("Pages unavailable", self.theme()).into_any_element();
        }
        let p = self.position(g);
        let book = g.clone();
        self.button(
            cx,
            format!("read-{scope}-{}", g.url),
            if p > 0 { Primary } else { Secondary },
            if p > 0 { "Resume" } else { "Read" },
            move |s, w, c| {
                s.remember_card(&book.url);
                s.open_reader(book.clone(), p.max(1), w, c);
            },
        )
    }
    fn folio(&self, g: &Gallery) -> String {
        let p = self.position(g);
        if g.pages == 0 {
            "Unknown length".into()
        } else if p == 0 {
            format!("{} pp", g.pages)
        } else {
            format!("{p} / {}", g.pages)
        }
    }
    fn grid_tile(
        &self,
        g: &Gallery,
        scope: &str,
        width: f32,
        height: f32,
        selected: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = self.theme();
        let origin = Rc::new(Cell::new(None));
        let mut tile = self
            .item_action(g, scope, origin.clone(), cx)
            .w(px(width))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap(px(5.))
            .rounded(px(8.))
            .aria_selected(selected)
            .when(selected, |d| d.bg(rgb(t.selection)))
            .child(self.cover_frame(g, width - 4., height, origin));
        let caption = self.book_title(g);
        tile = tile.child(
            title(caption)
                .line_clamp(2)
                .when(scope != "flow", |d| d.h(px(40.))),
        );
        let author = g
            .artist()
            .or_else(|| {
                g.tags
                    .iter()
                    .find(|tag| tag.kind == "group")
                    .map(|tag| tag.name.as_str())
            })
            .unwrap_or(g.site.name());
        let labels = row()
            .w_full()
            .gap_1()
            .child(meta(author.to_owned(), t).truncate().min_w_0().flex_1())
            .child(
                folio_num(self.folio(g), 12.)
                    .text_color(rgb(t.muted))
                    .flex_shrink_0(),
            );
        tile = tile.child(labels);
        if self.lib.show_tags && !g.tags.is_empty() {
            tile = tile.child(self.card_tags(g, scope, 3, cx));
        }
        tile.into_any_element()
    }
    fn shelf_row(&self, row_index: usize, mode: Layout, cx: &Context<Self>) -> AnyElement {
        let shelf = &self.shelves[self.tab];
        let width = shelf.cell_width;
        let first = row_index * shelf.columns;
        if mode == Layout::Grid {
            let height = (width - 4.) * 1.5;
            let mut tiles = row()
                .items_start()
                .w_full()
                .gap(px(theme::GUTTER))
                .h(px(height + 88. + if self.lib.show_tags { 28. } else { 0. }));
            for i in first..first + shelf.columns {
                if let Some(g) = self.book_at(i) {
                    tiles = tiles.child(self.grid_tile(
                        g,
                        "grid",
                        width,
                        height,
                        shelf.highlight && shelf.selected == i,
                        cx,
                    ));
                }
            }
            return tiles.into_any_element();
        }
        let Some(g) = self.book_at(first) else {
            return div().into_any_element();
        };
        let flat = mode == Layout::Flat;
        let t = self.theme();
        let origin = Rc::new(Cell::new(None));
        let selected = shelf.highlight && shelf.selected == first;
        let preview = || {
            div()
                .rounded(px(4.))
                .overflow_hidden()
                .border_1()
                .border_color(rgb(t.rule))
                .flex_shrink_0()
                .child(self.measured_cover(g, 40., 60., origin.clone()))
        };
        let mut content = column().flex_1().gap(px(2.)).child(
            title(self.book_title(g)).line_clamp(if flat || self.lib.show_tags { 1 } else { 2 }),
        );
        let detail = [g.artist(), g.effective_language()]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" · ");
        if shelf.panel_width < 480. && !flat {
            content = content.child(meta(g.site.name(), t).truncate());
        } else if !flat && !detail.is_empty() {
            content = content.child(meta(detail, t).truncate());
        }
        if self.lib.show_tags && !g.tags.is_empty() {
            content = content.child(self.card_tags(g, "list", 4, cx));
        }
        let mut line = self
            .item_action(g, "list", origin.clone(), cx)
            .aria_selected(selected)
            .flex()
            .items_center()
            .flex_1()
            .min_w_0()
            .h_full()
            .px(px(6.))
            .rounded(px(6.))
            .gap_3()
            .when(selected, |d| d.bg(rgb(t.selection)));
        if !flat && !self.lib.right_cover {
            line = line.child(preview());
        } else if !flat {
            line = line.child(content).child(preview());
            content = column();
        }
        if flat || !self.lib.right_cover {
            line = line.child(content);
        }
        let progress = column()
            .w(px(if shelf.panel_width < 600. { 72. } else { 114. }))
            .gap_1()
            .child(folio_num(self.folio(g), 13.))
            .child(meter(self.position(g), g.pages, t));
        line = line
            .when(flat || shelf.panel_width >= 480., |d| {
                d.child(meta(g.site.name(), t).w(px(80.)))
            })
            .child(progress)
            .when(shelf.panel_width > 550., |d| {
                d.child(
                    meta(
                        if self.offline(g) {
                            "Offline"
                        } else if g.site == Site::Local {
                            "Missing"
                        } else {
                            "Online"
                        },
                        t,
                    )
                    .w(px(58.)),
                )
            });
        let mut full = row()
            .w_full()
            .h(px(if flat {
                if self.lib.show_tags { 62. } else { 44. }
            } else if self.lib.show_tags {
                88.
            } else {
                76.
            }))
            .child(line)
            .child(
                row()
                    .w(px(if shelf.panel_width < 500. { 96. } else { 120. }))
                    .justify_end()
                    .flex_shrink_0()
                    .child(self.read_action(g, "list", cx)),
            );
        if matches!(self.tab, 4..=6) {
            let url = g.url.clone();
            full = full.child(self.icon_button(
                cx,
                format!("off-shelf-{url}"),
                Icon::Close,
                format!("Remove from {}", NAV[self.tab].0),
                move |s, _, _| {
                    let items = match s.tab {
                        4 => &mut s.lib.history,
                        5 => &mut s.lib.favorites,
                        _ => &mut s.lib.later,
                    };
                    items.retain(|u| u != &url);
                    s.invalidate();
                    s.save();
                },
            ));
        }
        full.into_any_element()
    }
    fn featured(&self, g: &Gallery, width: f32, cx: &Context<Self>) -> AnyElement {
        let t = self.theme();
        let origin = Rc::new(Cell::new(None));
        let cover = self
            .item_action(g, "feature", origin.clone(), cx)
            .flex_shrink_0()
            .rounded(px(6.))
            .child(self.cover_frame(g, width, width * 1.5, origin));
        let book = g.clone();
        let p = self.position(g);
        let detail = [Some(g.site.name()), g.artist(), g.effective_language()]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join("  ·  ");
        let tags = self.card_tags(g, "feature", 5, cx);
        let info = column()
            .flex_1()
            .max_w(px(492.))
            .gap(px(if self.viewport.1 < 550. { 4. } else { 10. }))
            .child(
                heading(
                    self.book_title(g),
                    if self.available > 800. { 26. } else { 20. },
                )
                .line_clamp(2),
            )
            .child(meta(detail, t).truncate())
            .when(!g.tags.is_empty(), |d| d.child(tags))
            .child(
                row()
                    .child(folio_num(self.folio(g), 14.))
                    .child(div().flex_1().max_w(px(180.)).child(meter(p, g.pages, t)))
                    .when(self.offline(g), |d| {
                        d.child(meta("Offline", t).text_color(rgb(t.primary)))
                    }),
            )
            .child(
                row()
                    .flex_wrap()
                    .child(self.read_action(g, "feature", cx))
                    .child(self.button(
                        cx,
                        "featured-details",
                        Secondary,
                        "Details",
                        move |s, w, c| s.details(book.clone(), w, c),
                    )),
            );
        row()
            .gap(px(24.))
            .w_full()
            .flex_shrink_0()
            .child(cover)
            .child(info)
            .into_any_element()
    }
    fn gallery_view(&self, cx: &Context<Self>) -> AnyElement {
        let t = self.theme();
        let shelf = &self.shelves[self.tab];
        let Some(book) = self.book_at(shelf.selected) else {
            return self.empty_shelf(cx);
        };
        let compact = self.viewport.1 < 550.;
        let width = if compact {
            ((self.viewport.1 - 234.) / 1.5).clamp(80., 156.)
        } else {
            ((self.viewport.1 - 355.) / 1.5).clamp(126., 300.)
        }
        .min(self.available * 0.38);
        let thumb = if compact { 40. } else { 72. };
        let total = shelf.items.len();
        let selected = shelf.selected;
        let count = ((self.available - 90.) / (thumb + 12.))
            .floor()
            .clamp(2., 24.) as usize;
        let start = selected
            .saturating_sub(count / 2)
            .min(total.saturating_sub(count));
        let mut strip = row().flex_shrink_0().gap_2().child(self.icon_button(
            cx,
            "gallery-prev",
            Icon::Left,
            "Previous book",
            move |s, _, _| {
                s.shelves[s.tab].jump(if selected == 0 {
                    total - 1
                } else {
                    selected - 1
                })
            },
        ));
        for i in start..(start + count).min(total) {
            if let Some(g) = self.book_at(i) {
                strip = strip.child(
                    self.card_menu(
                        self.trigger(
                            format!("film-{}", g.url),
                            self.book_title(g),
                            cx,
                            move |s, _, _| {
                                if s.shelves[s.tab].overlay.is_none() {
                                    s.shelves[s.tab].jump(i);
                                }
                            },
                        ),
                        g,
                        cx,
                    )
                    .flex()
                    .flex_col()
                    .gap_1()
                    .w(px(thumb + 4.))
                    .rounded(px(6.))
                    .aria_selected(selected == i)
                    .when(selected == i, |d| d.border_color(rgb(t.focus)))
                    .hover(move |h| h.bg(rgb(t.surface_2)))
                    .child(
                        div()
                            .rounded(px(4.))
                            .overflow_hidden()
                            .border_1()
                            .border_color(rgb(t.rule))
                            .child(self.cover(g, thumb, thumb * 1.5)),
                    )
                    .when(!compact, |d| {
                        d.child(meta(self.book_title(g), t).truncate())
                    }),
                );
            }
        }
        self.prefetch(start + count..total);
        strip = strip.child(self.icon_button(
            cx,
            "gallery-next",
            Icon::Right,
            "Next book",
            move |s, _, _| s.shelves[s.tab].jump((selected + 1) % total),
        ));
        column()
            .id("gallery-view")
            .on_scroll(self.shelf_scroll(shelf.scroll.0.borrow().base_handle.clone(), cx))
            .track_scroll(&shelf.scroll.0.borrow().base_handle)
            .flex_1()
            .w_full()
            .min_h_0()
            .overflow_y_scroll()
            .gap(px(if compact { 8. } else { 16. }))
            .child(
                div()
                    .flex_1()
                    .min_h(px(width * 1.5 + 8.))
                    .flex()
                    .items_center()
                    .child(self.featured(book, width, cx)),
            )
            .child(strip)
            .into_any_element()
    }
    fn waterfall(&self, cx: &Context<Self>) -> AnyElement {
        let shelf = &self.shelves[self.tab];
        let handle = shelf.scroll.0.borrow().base_handle.clone();
        let y = -f32::from(handle.offset().y);
        let mut body = div()
            .relative()
            .w_full()
            .flex_shrink_0()
            .h(px(shelf.extent));
        for (lane, tiles) in shelf.flow.iter().enumerate() {
            let start = tiles.partition_point(|it| it.top + it.height + 160. < y);
            for tile in tiles
                .iter()
                .skip(start)
                .take_while(|it| it.top <= y + self.viewport.1 + 160.)
            {
                if let Some(g) = self.book_at(tile.index) {
                    body = body.child(
                        div()
                            .absolute()
                            .top(px(tile.top))
                            .left(px(lane as f32 * (shelf.cell_width + theme::GUTTER)))
                            .child(self.grid_tile(
                                g,
                                "flow",
                                shelf.cell_width,
                                tile.height,
                                shelf.highlight && shelf.selected == tile.index,
                                cx,
                            )),
                    );
                }
            }
        }
        self.prefetch(shelf.flow.iter().filter_map(|tiles| {
            tiles
                .get(tiles.partition_point(|tile| tile.top <= y + self.viewport.1 + 160.))
                .map(|tile| tile.index)
        }));
        column()
            .id("waterfall")
            .on_scroll(self.shelf_scroll(handle.clone(), cx))
            .track_scroll(&handle)
            .overflow_y_scroll()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(body)
            .into_any_element()
    }
}
