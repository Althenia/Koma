//! Chrome-like tabs inside ExHentai and nhentai. The catalog keeps each tab's search,
//! page and history; this keeps what the window showed for it.
use super::*;
use koma_desktop::catalog::{Tab, TabTitle};

const TAB_WIDTH: f32 = 208.;
const TAB_LEAST: f32 = 96.;
pub(super) const STRIP: f32 = 38.;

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
        self.remember_tabs(site);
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
        self.hold_tab(site);
        self.catalog.open_tab(site, search, true);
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
        self.hold_tab(site);
        self.catalog.select_tab(site, index);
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
        self.hold_tab(site);
        self.catalog.new_tab(site);
        self.show_held(site, w, cx);
        self.tabs_changed(site);
        self.layer = None;
        self.input.focus_handle(cx).focus(w, cx);
        cx.notify();
    }

    /// Close a tab. The last tab is emptied instead and stays.
    pub(super) fn close_tab(
        &mut self,
        site: Site,
        index: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.catalog.tabs(site).get(index).map(Tab::id) else {
            return;
        };
        let shown = index == self.catalog.active_tab(site);
        self.search_pool.stop(id);
        self.sites.memos.remove(&id);
        if shown {
            self.sites.timer = None;
            self.hold_tab(site);
            self.sites.memos.remove(&id);
        }
        self.catalog.close_tab(site, index);
        if shown {
            self.show_held(site, w, cx);
            self.focus.focus(w, cx);
        }
        self.tabs_changed(site);
        cx.notify();
    }

    fn reopen_tab(&mut self, site: Site, w: &mut Window, cx: &mut Context<Self>) {
        self.hold_tab(site);
        // With nothing closed, the shown tab comes back exactly as it was put aside.
        self.catalog.reopen_tab(site);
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

    pub(super) fn tab_strip(&self, site: Site, cx: &Context<Self>) -> AnyElement {
        let t = self.theme();
        let key = site_key(site);
        let tabs = self.catalog.tabs(site);
        let active = self.catalog.active_tab(site);
        let count = tabs.len();
        let roomy = self.viewport.0 >= koma_desktop::frame::TIGHT;
        let items: Vec<AnyElement> = tabs
            .iter()
            .enumerate()
            .map(|(index, tab)| {
                let on = index == active;
                let title = self.tab_title(site, tab);
                let sentence = self.sentence(&tab.list().search);
                let mut said = if sentence.is_empty() || sentence == title.as_ref() {
                    title.to_string()
                } else {
                    format!("{title}, {sentence}")
                };
                if tab.list().loading() {
                    said = format!("{said} · {}", self.tr("Loading…"));
                }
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
                    .size(px(20.))
                    .rounded(px(4.))
                    .hover(move |d| d.bg(rgb(t.selected)))
                    .child(Icon::Close.draw(12., if on { t.ink } else { t.second }));
                self.trigger(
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
                .h(px(32.))
                .flex_basis(px(TAB_WIDTH))
                .flex_shrink(1.)
                .min_w(px(TAB_LEAST))
                .max_w(px(TAB_WIDTH))
                .pl(px(12.))
                .pr(px(6.))
                .relative()
                .rounded_t(px(8.))
                .text_size(px(13.))
                .when(on, |d| {
                    d.bg(rgb(t.ground))
                        .text_color(rgb(t.ink))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(
                            div()
                                .absolute()
                                .top_0()
                                .left(px(6.))
                                .right(px(6.))
                                .h(px(2.))
                                .rounded_b(px(2.))
                                .bg(rgb(t.accent)),
                        )
                })
                .when(!on, |d| {
                    d.text_color(rgb(t.second))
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
                .when(on || roomy, |d| d.child(close))
                .into_any_element()
            })
            .collect();
        let new = self
            .trigger(format!("{key}-new-tab"), "New tab", cx, move |s, w, c| {
                s.new_tab(site, w, c)
            })
            .aria_keyshortcuts(aria_chord("T"))
            .flex()
            .flex_shrink_0()
            .items_center()
            .justify_center()
            .size(px(30.))
            .mb(px(1.))
            .rounded(px(6.))
            .hover(move |d| d.bg(rgb(t.hover)))
            .child(Icon::Plus.draw(16., t.second));
        div()
            .id(format!("{key}-tab-strip"))
            .flex()
            .flex_shrink_0()
            .items_end()
            .w_full()
            .h(px(STRIP))
            .px(px(self.pad() - 6.))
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
                        TAB_WIDTH * count as f32 + 2. * count.saturating_sub(1) as f32
                    ))
                    .flex_shrink(1.)
                    .min_w_0()
                    .gap(px(2.))
                    .overflow_x_scroll()
                    .track_scroll(&self.sites.strip[strip_of(site)])
                    .children(items),
            )
            .child(new)
            .into_any_element()
    }
}
