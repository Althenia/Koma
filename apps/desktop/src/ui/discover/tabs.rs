//! Chrome-like tabs inside ExHentai and nhentai. The catalog keeps each tab's search,
//! page and history; this keeps what the window showed for it.
use super::*;
use crate::ui::shell::SAVED;
use koma_desktop::catalog::{CLOSED_TABS, Tab, TabTitle, is_blank_saved_tab};

const TAB_WIDTH: f32 = 208.;
const TAB_LEAST: f32 = 96.;
pub(super) const STRIP: f32 = 42.;
const CLOSE_MS: u64 = 165;
const OPEN_MS: u64 = 160;

/// Ghost snapshot of a closing tab so its width, opacity and offset animate out
/// cleanly — including while a book detail view is open.
pub(super) struct ClosingTab {
    id: u64,
    site: Site,
    title: String,
    active: bool,
    index: usize,
    started: Instant,
}

/// Newly opened or reopened tab fading and rising into the strip.
pub(super) struct OpeningTab {
    id: u64,
    site: Site,
    started: Instant,
}

fn ease_out(t: f32) -> f32 {
    let inv = 1. - t.clamp(0., 1.);
    1. - inv * inv * inv
}

/// What a provider tab showed while another tab is in front.
#[derive(Default)]
pub(super) struct Memo {
    draft: Query,
    shelf: collections::Shelf,
    book: Option<Gallery>,
    detail: Option<reader::DetailMemo>,
    opened: Option<String>,
    related: Option<(u64, Gallery)>,
}

impl Memo {
    /// A hidden tab got its page; it opens at the top like a shown one does.
    pub(super) fn page_arrived(&mut self) {
        self.shelf.reset();
    }
}

/// A provider tab on its way to another place in the strip.
pub(in crate::ui) struct DraggedTab {
    site: Site,
    from: usize,
    title: String,
    theme: Theme,
}

struct TabGhost(String, Theme);

impl Render for TabGhost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let t = self.1;
        div()
            .flex()
            .items_center()
            .h(px(30.))
            .max_w(px(TAB_WIDTH))
            .px(px(12.))
            .rounded(px(6.))
            .bg(rgb(t.raised))
            .border_1()
            .border_color(rgb(t.accent))
            .shadow(vec![
                BoxShadow::new(px(0.), px(8.), rgba(0x04060b66).into()).blur_radius(px(20.)),
            ])
            .text_size(px(13.))
            .text_color(rgb(t.ink))
            .child(div().truncate().child(self.0.clone()))
    }
}

fn site_key(site: Site) -> &'static str {
    if site == Site::Nh { "nh" } else { "ex" }
}

fn strip_of(site: Site) -> usize {
    usize::from(site == Site::Nh)
}

impl Desk {
    /// Put the shown tab of this site aside with its query, scroll, open book and details.
    fn hold_tab(&mut self, site: Site) {
        if self.sites.timer.take().is_some() {
            let search = &mut self.catalog.list_mut(site).search;
            search.query = self.query.clone();
            search.settle(site);
            self.catalog.forget(site);
        }
        let id = self.catalog.active_id(site);
        let book = self.active.take();
        let detail = book.as_ref().map(|_| self.keep_detail());
        if book.is_none() {
            self.reset_detail();
        }
        let memo = Memo {
            draft: std::mem::take(&mut self.query),
            shelf: std::mem::take(&mut self.shelves[site_tab(site)]),
            book,
            detail,
            opened: self.sites.opened.remove(&site),
            related: if site == Site::Nh {
                self.sites.related.take()
            } else {
                None
            },
        };
        self.sites.memos.insert(id, memo);
        self.sites.without = None;
        self.sites.directory.open = false;
        self.covers.land();
        self.revealed = None;
        self.source_focus = None;
        if !self.filters_open() {
            self.layer = None;
        }
        self.status.clear();
    }

    /// Show the site's active tab as it was left, or fresh when it never was shown.
    fn show_held(&mut self, site: Site, w: &mut Window, cx: &mut Context<Self>) {
        let id = self.catalog.active_id(site);
        let memo = self.sites.memos.remove(&id).unwrap_or_else(|| {
            let mut shelf = collections::Shelf::default();
            shelf.reset();
            Memo {
                draft: self.search_of(site).query.clone(),
                shelf,
                ..Memo::default()
            }
        });
        self.shelves[site_tab(site)] = memo.shelf;
        self.restore_query(memo.draft, w, cx);
        if let Some(name) = memo.opened {
            self.sites.opened.insert(site, name);
        }
        if site == Site::Nh {
            self.sites.related = memo.related;
        }
        self.active = memo.book;
        match memo.detail {
            Some(detail) if self.active.is_some() => self.bring_detail(detail, w, cx),
            _ => self.reset_detail(),
        }
        let at = self.catalog.active_tab(site);
        self.sites.strip[strip_of(site)].scroll_to_item(at);
    }

    /// Stop reads for tabs that no longer wait for them, forget what hidden tabs showed
    /// once their books are gone, and keep the strip for the next start.
    pub(super) fn tabs_changed(&mut self, site: Site) {
        let catalog = &self.catalog;
        let waiting: HashSet<u64> = [Site::Ex, Site::Nh]
            .into_iter()
            .flat_map(|site| catalog.tabs(site))
            .filter(|tab| tab.list().loading())
            .map(Tab::id)
            .collect();
        self.search_pool.running.retain(|id, read| {
            let keep = waiting.contains(id);
            if !keep {
                read.cancel();
            }
            keep
        });
        let tabs: HashMap<u64, bool> = [Site::Ex, Site::Nh]
            .into_iter()
            .flat_map(|site| catalog.tabs(site))
            .map(|tab| (tab.id(), tab.resident()))
            .collect();
        self.sites.memos.retain(|id, memo| {
            let Some(resident) = tabs.get(id) else {
                return false;
            };
            if !resident {
                memo.detail = None;
                if !memo.shelf.dirty {
                    memo.shelf.reset();
                }
            }
            true
        });
        self.sites.tab_used.retain(|id, _| tabs.contains_key(id));
        self.remember_tabs(site);
    }

    fn mark_tab_used(&mut self, id: u64) {
        self.sites.tab_clock = self.sites.tab_clock.wrapping_add(1);
        self.sites.tab_used.insert(id, self.sites.tab_clock);
    }

    pub(in crate::ui) fn has_closed_tabs(&self, site: Site) -> bool {
        !self.sites.closed[strip_of(site)].is_empty()
    }

    pub(super) fn remember_tabs(&mut self, site: Site) {
        let tabs = self.catalog.saved_tabs(site);
        if self.lib.discovery.tabs(site) != &tabs {
            self.lib.discovery.set_tabs(site, tabs);
            self.save();
        }
    }

    /// Fill each site's search field with its active tab after a relaunch.
    pub(in crate::ui) fn restore_tab_queries(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        for site in [Site::Ex, Site::Nh] {
            let active_id = self.catalog.active_id(site);
            self.mark_tab_used(active_id);
            let query = self.search_of(site).query.clone();
            let place = Place::of(site_tab(site));
            self.fields[place as usize].update(cx, |input, c| input.set(&query.text, w, c));
            if self.place() == place {
                self.query = query;
            } else {
                self.queries[place as usize] = query;
            }
        }
    }

    fn start_hidden(&mut self, site: Site, id: u64) {
        let public = self.catalog.tab_list(site, id).is_some_and(|list| {
            list.search.query.public_terms() && list.search.filters.scope != SearchScope::Notes
        });
        if !public || self.search_pool.requests.is_full() || self.settings.changing_account() {
            return;
        }
        if let Some(request) = self.catalog.begin_tab(site, id) {
            self.send_request(request);
        }
    }

    /// Open a search from a book or another page in a new tab right of the shown one.
    /// With Ctrl or Command held, or a middle click, the tab opens behind.
    pub(super) fn open_search(
        &mut self,
        site: Site,
        mut search: Search,
        related: Option<(u64, Gallery)>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.lock.locked() {
            return;
        }
        let held = w.modifiers();
        let behind = std::mem::take(&mut self.sites.behind) || held.platform || held.control;
        search.query.source = Some(site);
        if behind {
            let id = self.catalog.open_tab(site, search, false);
            if related.is_some() {
                self.sites.memos.insert(
                    id,
                    Memo {
                        related,
                        draft: self
                            .catalog
                            .tab_list(site, id)
                            .map_or_else(Query::default, |list| list.search.query.clone()),
                        ..Memo::default()
                    },
                );
            }
            self.start_hidden(site, id);
            if self.place().site() != Some(site) || self.page > 0 {
                self.status = format!("Opened in a new {} tab.", site.name());
            }
            self.tabs_changed(site);
            cx.notify();
            return;
        }
        if self.place().site() == Some(site) {
            if self.page > 0 {
                self.leave_reader(cx);
                self.page = 0;
            }
        } else {
            self.navigate(site_tab(site), cx);
        }
        self.cancel_link();
        let prev = self.catalog.active_id(site);
        self.mark_tab_used(prev);
        self.hold_tab(site);
        let id = self.catalog.open_tab(site, search, true);
        self.mark_tab_used(id);
        if self.motion {
            self.sites.opening.retain(|o| o.id != id);
            self.sites.opening.push(OpeningTab {
                id,
                site,
                started: Instant::now(),
            });
            self.animation_frame(w, cx);
        }
        self.show_held(site, w, cx);
        if site == Site::Nh {
            self.sites.related = related;
        }
        self.submit(site);
        self.tabs_changed(site);
        self.focus.focus(w, cx);
        cx.notify();
    }

    /// Follow a tag in a new tab behind the shown one, as a middle click does.
    pub(in crate::ui) fn search_tag_behind(
        &mut self,
        tag: Tag,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sites.behind = true;
        self.search_tag(tag, w, cx);
        self.sites.behind = false;
    }

    pub(super) fn switch_tab(
        &mut self,
        site: Site,
        index: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if index >= self.catalog.tabs(site).len() || index == self.catalog.active_tab(site) {
            return;
        }
        let prev = self.catalog.active_id(site);
        self.mark_tab_used(prev);
        self.hold_tab(site);
        self.catalog.select_tab(site, index);
        let next = self.catalog.active_id(site);
        self.mark_tab_used(next);
        self.show_held(site, w, cx);
        self.tabs_changed(site);
        cx.notify();
    }

    fn cycle_tab(&mut self, site: Site, forward: bool, w: &mut Window, cx: &mut Context<Self>) {
        let count = self.catalog.tabs(site).len();
        if count > 1 {
            let at = self.catalog.active_tab(site);
            let to = (at + if forward { 1 } else { count - 1 }) % count;
            self.switch_tab(site, to, w, cx);
        }
    }

    pub(super) fn new_tab(&mut self, site: Site, w: &mut Window, cx: &mut Context<Self>) {
        let prev = self.catalog.active_id(site);
        self.mark_tab_used(prev);
        self.hold_tab(site);
        let id = self.catalog.new_tab(site);
        self.mark_tab_used(id);
        if self.motion {
            self.sites.opening.retain(|o| o.id != id);
            self.sites.opening.push(OpeningTab {
                id,
                site,
                started: Instant::now(),
            });
            self.animation_frame(w, cx);
        }
        self.show_held(site, w, cx);
        self.tabs_changed(site);
        self.layer = None;
        self.input.focus_handle(cx).focus(w, cx);
        cx.notify();
    }

    /// Close a tab. The last tab is emptied instead and stays. When closing the
    /// active tab, restores the most recently active remaining tab (and its open
    /// book detail if any). Animates the closing tab ghost when motion is enabled.
    pub(super) fn close_tab(
        &mut self,
        site: Site,
        index: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let active_idx = self.catalog.active_tab(site);
        let active_id = self.catalog.active_id(site);
        let (id, title, restore_id, multiple) = {
            let tabs = self.catalog.tabs(site);
            let Some(tab) = tabs.get(index) else {
                return;
            };
            let title = self.shown_tab_title(site, tab, active_id);
            let multiple = tabs.len() > 1;
            let restore_id = if index == active_idx && multiple {
                let remaining: Vec<u64> = tabs
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| *i != index)
                    .map(|(_, t)| t.id())
                    .collect();
                let mut best_idx = index.min(remaining.len() - 1);
                let mut best_used = self
                    .sites
                    .tab_used
                    .get(&remaining[best_idx])
                    .copied()
                    .unwrap_or(0);
                for (i, &cand) in remaining.iter().enumerate() {
                    let used = self.sites.tab_used.get(&cand).copied().unwrap_or(0);
                    if used > best_used {
                        best_used = used;
                        best_idx = i;
                    }
                }
                Some(remaining[best_idx])
            } else {
                None
            };
            (tab.id(), title, restore_id, multiple)
        };
        let shown = index == active_idx;
        let saved = self.catalog.saved_tabs(site);
        let non_blank = saved
            .tabs
            .get(index)
            .is_some_and(|entry| !is_blank_saved_tab(site, entry));
        let has_book = if shown {
            self.active.is_some()
        } else {
            self.sites.memos.get(&id).is_some_and(|m| m.book.is_some())
        };
        if self.motion && (multiple || non_blank || has_book) {
            self.sites.closing.retain(|c| c.id != id);
            self.sites.closing.push(ClosingTab {
                id,
                site,
                title,
                active: shown,
                index,
                started: Instant::now(),
            });
            self.animation_frame(w, cx);
        }
        self.sites.opening.retain(|o| o.id != id);
        self.sites.tab_used.remove(&id);
        self.search_pool.stop(id);
        if shown {
            self.sites.timer = None;
            self.hold_tab(site);
        }
        let memo = self.sites.memos.remove(&id);
        // Mirror the catalog's bounded history. An unseen background tab also
        // needs a slot so restoring it cannot consume another tab's draft.
        if non_blank {
            let closed = &mut self.sites.closed[strip_of(site)];
            closed.push(memo);
            if closed.len() > CLOSED_TABS {
                closed.remove(0);
            }
        }
        self.catalog.close_tab(site, index);
        if shown {
            if let Some(to) = restore_id.and_then(|rid| self.catalog.tab_index(site, rid)) {
                self.catalog.select_tab(site, to);
            }
            let next_id = self.catalog.active_id(site);
            self.mark_tab_used(next_id);
            self.show_held(site, w, cx);
            self.focus.focus(w, cx);
        }
        self.tabs_changed(site);
        cx.notify();
    }

    fn reopen_tab(&mut self, site: Site, w: &mut Window, cx: &mut Context<Self>) {
        let prev = self.catalog.active_id(site);
        self.mark_tab_used(prev);
        self.hold_tab(site);
        // With nothing closed, the shown tab comes back exactly as it was put aside.
        match self.catalog.reopen_tab(site) {
            Some(id) => {
                let slot = strip_of(site);
                if let Some(Some(memo)) = self.sites.closed[slot].pop() {
                    self.sites.memos.insert(id, memo);
                }
                self.mark_tab_used(id);
                if self.motion {
                    self.sites.opening.retain(|o| o.id != id);
                    self.sites.opening.push(OpeningTab {
                        id,
                        site,
                        started: Instant::now(),
                    });
                    self.animation_frame(w, cx);
                }
            }
            None => {
                self.sites.closed[strip_of(site)].clear();
            }
        }
        self.show_held(site, w, cx);
        self.tabs_changed(site);
        cx.notify();
    }

    fn drop_tab(&mut self, drag: &DraggedTab, to: usize) {
        if self.catalog.move_tab(drag.site, drag.from, to) {
            self.remember_tabs(drag.site);
        }
    }

    /// Ctrl+T, Ctrl+Shift+T, Ctrl+W and Ctrl+Tab on ExHentai and nhentai. Command works
    /// for Ctrl on macOS, except Ctrl+Tab, which is Control there too.
    pub(in crate::ui) fn site_tab_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(site) = self.place().site() else {
            return false;
        };
        if self.page > 0 || self.palette || self.lock.locked() {
            return false;
        }
        let key = e.keystroke.key.as_str();
        let mods = e.keystroke.modifiers;
        let primary = mods.control || (cfg!(target_os = "macos") && mods.platform);
        let once = !e.is_held && !mods.alt;
        match key {
            "tab" if mods.control && !mods.alt => self.cycle_tab(site, !mods.shift, w, cx),
            "t" if primary && once && mods.shift => self.reopen_tab(site, w, cx),
            "t" if primary && once => self.new_tab(site, w, cx),
            "w" if primary && once && !mods.shift => {
                let at = self.catalog.active_tab(site);
                self.close_tab(site, at, w, cx);
            }
            _ => return false,
        }
        true
    }

    fn feed_title(&self, site: Site, feed: Feed) -> String {
        let key = match feed {
            Feed::Newest => "Newest",
            Feed::Popular => "Popular",
            Feed::Watched => "Watched",
            Feed::Favorites if site == Site::Nh => "nhentai favorites",
            Feed::Favorites => "Favorites",
            Feed::Random => "Random",
            Feed::Related(_) => "Related books",
            Feed::Tagged(_) => "Tag",
            ranked => page::board_label(ranked),
        };
        self.tr(key).to_owned()
    }

    fn tab_title(&self, site: Site, tab: &Tab) -> String {
        match tab.title() {
            TabTitle::Query(query) => {
                let mut words: Vec<String> = query
                    .chips
                    .iter()
                    .map(|(tag, out)| format!("{}{}", if *out { "-" } else { "" }, tag.name))
                    .collect();
                let text = query.text.trim();
                if !text.is_empty() {
                    words.push(text.to_owned());
                }
                words.join(" ")
            }
            TabTitle::Picture => self.tr("Picture search").to_owned(),
            TabTitle::Feed(feed) => self.feed_title(site, feed),
        }
    }

    fn shown_tab_title(&self, site: Site, tab: &Tab, active_id: u64) -> String {
        let book = if tab.id() == active_id {
            self.active.as_ref()
        } else {
            self.sites
                .memos
                .get(&tab.id())
                .and_then(|m| m.book.as_ref())
        };
        if let Some(book) = book {
            return self.book_title(book);
        }
        self.tab_title(site, tab)
    }

    fn tab_mark(&self, tab: &Tab) -> Option<Svg> {
        let t = self.theme();
        match tab.list().state() {
            SourceState::Loading => Some(Icon::Refresh.draw(13., t.accent)),
            SourceState::Failed(_) | SourceState::SignIn | SourceState::NoAccess => {
                Some(Icon::Info.draw(13., t.coral))
            }
            _ => None,
        }
    }

    fn strip_button(
        &self,
        cx: &Context<Self>,
        id: String,
        icon: Icon,
        label: &'static str,
        f: impl Fn(&mut Desk, &mut Window, &mut Context<Desk>) + 'static,
    ) -> Stateful<Div> {
        let t = self.theme();
        self.trigger(id, label, cx, f)
            .flex()
            .flex_shrink_0()
            .items_center()
            .justify_center()
            .size(px(34.))
            .mb(px(2.))
            .rounded(px(8.))
            .hover(move |d| d.bg(rgb(t.hover)))
            .child(icon.draw(16., t.second))
    }

    /// Provider search tab strip, exposed to book detail so tabs and animated
    /// closing × remain available across results and open books alike.
    pub(in crate::ui) fn tab_strip(
        &mut self,
        site: Site,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let close_dur = Duration::from_millis(CLOSE_MS);
        let open_dur = Duration::from_millis(OPEN_MS);
        if self.motion {
            self.sites
                .closing
                .retain(|c| c.started.elapsed() < close_dur);
            self.sites
                .opening
                .retain(|o| o.started.elapsed() < open_dur);
        } else {
            self.sites.closing.clear();
            self.sites.opening.clear();
        }
        let animating = self.motion
            && (self.sites.closing.iter().any(|c| c.site == site)
                || self.sites.opening.iter().any(|o| o.site == site));
        if animating {
            self.animation_frame(w, cx);
        }
        let cx: &Context<Self> = cx;
        let t = self.theme();
        let key = site_key(site);
        let tabs = self.catalog.tabs(site);
        let active = self.catalog.active_tab(site);
        let active_id = self.catalog.active_id(site);
        let count = tabs.len();
        let roomy = self.viewport.0 >= koma_desktop::frame::TIGHT;
        let closing_here: Vec<(usize, String, bool, f32)> = self
            .sites
            .closing
            .iter()
            .filter(|c| c.site == site)
            .map(|c| {
                let raw = (c.started.elapsed().as_secs_f32() / close_dur.as_secs_f32()).min(1.);
                (c.index, c.title.clone(), c.active, ease_out(raw))
            })
            .collect();
        let ghost = |title: String, was_active: bool, p: f32| -> AnyElement {
            let width = (TAB_WIDTH * (1. - 0.85 * p)).max(0.);
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .h(px(34.))
                .w(px(width))
                .max_w(px(width))
                .min_w(px(0.))
                .flex_shrink_0()
                .overflow_hidden()
                .pl(px(12. * (1. - p)))
                .pr(px(6. * (1. - p)))
                .mt(px(5. * p))
                .relative()
                .rounded_t(px(10.))
                .text_size(px(13.))
                .opacity((1. - p).max(0.))
                .bg(rgb(if was_active { t.hover } else { t.raised }))
                .text_color(rgb(if was_active { t.accent } else { t.second }))
                .when(was_active, |d| {
                    d.font_weight(FontWeight::SEMIBOLD).child(
                        div()
                            .absolute()
                            .bottom_0()
                            .left_0()
                            .right_0()
                            .h(px(2.))
                            .bg(rgb(t.accent)),
                    )
                })
                .child(div().flex_1().min_w_0().truncate().child(title))
                .into_any_element()
        };

        let mut items: Vec<AnyElement> = Vec::with_capacity(count + closing_here.len());
        for (index, tab) in tabs.iter().enumerate() {
            for (_, title, was_active, p) in
                closing_here.iter().filter(|(at, _, _, _)| *at == index)
            {
                items.push(ghost(title.clone(), *was_active, *p));
            }
            let on = index == active;
            let title = self.shown_tab_title(site, tab, active_id);
            let sentence = self.sentence(&tab.list().search);
            let mut said = if sentence.is_empty() || sentence == title {
                title.to_string()
            } else {
                format!("{title}, {sentence}")
            };
            if tab.list().loading() {
                said = format!("{said} · {}", self.tr("Loading…"));
            }
            let open_progress = self
                .sites
                .opening
                .iter()
                .find(|o| o.id == tab.id())
                .map(|o| {
                    let raw = (o.started.elapsed().as_secs_f32() / open_dur.as_secs_f32()).min(1.);
                    ease_out(raw)
                });
            let drag = DraggedTab {
                site,
                from: index,
                title: title.clone(),
                theme: t,
            };
            let close = self
                .trigger(
                    format!("{key}-tab-close-{}", tab.id()),
                    format!("{} {title}", self.tr("Close tab")),
                    cx,
                    move |s, w, c| s.close_tab(site, index, w, c),
                )
                .accessibility_id(format!("{key}-tab-close-{index}"))
                .tab_stop(false)
                .flex()
                .flex_shrink_0()
                .items_center()
                .justify_center()
                .size(px(22.))
                .rounded(px(6.))
                .hover(move |d| d.bg(rgb(t.selected)))
                .child(Icon::Close.draw(12., if on { t.accent } else { t.second }));
            let mut el = self
                .trigger(
                    format!("{key}-tab-{}", tab.id()),
                    said,
                    cx,
                    move |s, w, c| s.switch_tab(site, index, w, c),
                )
                .accessibility_id(format!("{key}-tab-{index}"))
                .role(Role::Tab)
                .aria_selected(on)
                .aria_position_in_set(index + 1)
                .aria_size_of_set(count)
                .flex()
                .items_center()
                .gap(px(6.))
                .h(px(34.))
                .flex_basis(px(TAB_WIDTH))
                .flex_shrink(1.)
                .min_w(px(TAB_LEAST))
                .max_w(px(TAB_WIDTH))
                .pl(px(12.))
                .pr(px(5.))
                .relative()
                .rounded_t(px(10.))
                .text_size(px(13.))
                .overflow_hidden()
                .when(on, |d| {
                    d.bg(rgb(t.hover))
                        .text_color(rgb(t.accent))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(
                            div()
                                .absolute()
                                .bottom_0()
                                .left_0()
                                .right_0()
                                .h(px(2.))
                                .bg(rgb(t.accent)),
                        )
                })
                .when(!on, |d| {
                    d.bg(rgb(t.raised))
                        .text_color(rgb(t.second))
                        .hover(move |d| d.bg(rgb(t.hover)).text_color(rgb(t.ink)))
                })
                .on_aux_click(cx.listener(move |s, e: &ClickEvent, w, c| {
                    if e.is_middle_click() {
                        s.close_tab(site, index, w, c);
                        c.stop_propagation();
                    }
                }))
                .on_drag(drag, |drag, _, _, cx| {
                    cx.new(|_| TabGhost(drag.title.clone(), drag.theme))
                })
                .drag_over::<DraggedTab>(move |d, _, _, _| d.border_color(rgb(t.accent)))
                .on_drop(cx.listener(move |s, drag: &DraggedTab, _, c| {
                    s.drop_tab(drag, index);
                    c.notify();
                }))
                .children(self.tab_mark(tab))
                .child(div().flex_1().min_w_0().truncate().child(title))
                .when(on || roomy, |d| d.child(close));
            if let Some(p) = open_progress {
                el = el.opacity(p).mt(px(5. * (1. - p)));
            }
            items.push(el.into_any_element());
        }
        for (_, title, was_active, p) in closing_here.iter().filter(|(at, _, _, _)| *at >= count) {
            items.push(ghost(title.clone(), *was_active, *p));
        }

        let new = self
            .strip_button(
                cx,
                format!("{key}-new-tab"),
                Icon::Plus,
                "New tab",
                move |s, w, c| s.new_tab(site, w, c),
            )
            .aria_keyshortcuts(aria_chord("T"));
        let saved = self.strip_button(
            cx,
            format!("{key}-saved-searches"),
            Icon::Bookmark,
            "Saved searches",
            |s, w, c| {
                s.sites.form.open = false;
                s.toggle_layer(SAVED, w, c);
            },
        );
        let reopen = self.has_closed_tabs(site).then(|| {
            self.strip_button(
                cx,
                format!("{key}-reopen-tab"),
                Icon::Refresh,
                "Reopen closed search",
                move |s, w, c| s.reopen_tab(site, w, c),
            )
            .aria_keyshortcuts(aria_chord(r"Shift+T"))
        });
        let shown_count = count + closing_here.len();
        div()
            .id(format!("{key}-tab-strip"))
            .flex()
            .flex_shrink_0()
            .items_end()
            .w_full()
            .h(px(STRIP))
            .px(px(self.pad()))
            .gap(px(4.))
            .bg(rgb(t.recess))
            .border_b_1()
            .border_color(rgb(t.rule))
            .child(
                div()
                    .id(format!("{key}-tabs"))
                    .accessibility_id(format!("{key}-tabs"))
                    .role(Role::TabList)
                    .aria_label(self.tr("{site} tabs").replace("{site}", site.name()))
                    .flex()
                    .items_end()
                    .flex_basis(px(
                        TAB_WIDTH * shown_count as f32 + 4. * shown_count.saturating_sub(1) as f32
                    ))
                    .flex_shrink(1.)
                    .min_w_0()
                    .gap(px(4.))
                    .overflow_x_scroll()
                    .track_scroll(&self.sites.strip[strip_of(site)])
                    .children(items),
            )
            .child(new)
            .child(saved)
            .children(reopen)
            .into_any_element()
    }
}
