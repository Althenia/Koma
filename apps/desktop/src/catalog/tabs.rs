use super::*;
use koma_domain::{BOOKS_PER_PAGE, SavedTab, SiteTabs, TabFeed};

/// Tabs per site whose books stay in memory. Older tabs keep their search and page
/// and read that page again when they are shown.
pub const KEPT_TABS: usize = 8;
/// Closed tabs per site that can be opened again.
pub const CLOSED_TABS: usize = 25;

pub struct Tab {
    pub(super) id: u64,
    pub(super) list: SiteList,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabTitle<'a> {
    Query(&'a Query),
    Picture,
    Feed(Feed),
}

impl Tab {
    pub fn id(&self) -> u64 {
        self.id
    }
    pub fn list(&self) -> &SiteList {
        &self.list
    }
    pub fn title(&self) -> TabTitle<'_> {
        let search = &self.list.search;
        let query = &search.query;
        if !query.text.trim().is_empty() || !query.chips.is_empty() {
            TabTitle::Query(query)
        } else if !search.filters.hash.is_empty() {
            TabTitle::Picture
        } else {
            TabTitle::Feed(search.feed)
        }
    }
    /// Holds books, or is reading them.
    pub fn resident(&self) -> bool {
        self.list.shown.is_some() || self.list.loading()
    }
    fn saved(&self) -> SavedTab {
        let list = &self.list;
        // A page still to be read again counts; a turn that is loading or failed does not
        // replace the page on screen.
        let waiting = list
            .pending
            .as_ref()
            .filter(|_| list.shown.is_none() || list.state == SourceState::Idle);
        let (cursor, slice, size) = match (waiting, &list.shown) {
            (Some((request, _)), _) => (request.cursor.clone(), request.slice, request.size),
            (None, Some(page)) => (list.cursor.clone(), page.window.start, list.size),
            (None, None) => (None, Slice::default(), list.size),
        };
        SavedTab {
            query: list.search.query.clone(),
            feed: saved_feed(list.search.feed),
            filters: list.search.filters.clone(),
            size,
            cursor,
            skip: slice.skip,
            backward: slice.backward,
            stride: slice.stride,
        }
    }
}

fn saved_feed(feed: Feed) -> TabFeed {
    match feed {
        Feed::Newest => TabFeed::Newest,
        Feed::Popular => TabFeed::Popular,
        Feed::Watched => TabFeed::Watched,
        Feed::Favorites => TabFeed::Favorites,
        Feed::RankDay => TabFeed::RankDay,
        Feed::RankMonth => TabFeed::RankMonth,
        Feed::RankYear => TabFeed::RankYear,
        Feed::RankAll => TabFeed::RankAll,
        Feed::Random => TabFeed::Random,
        Feed::Related(id) => TabFeed::Related(id),
        Feed::Tagged(id) => TabFeed::Tagged(id),
    }
}

fn feed(saved: TabFeed) -> Feed {
    match saved {
        TabFeed::Newest => Feed::Newest,
        TabFeed::Popular => Feed::Popular,
        TabFeed::Watched => Feed::Watched,
        TabFeed::Favorites => Feed::Favorites,
        TabFeed::RankDay => Feed::RankDay,
        TabFeed::RankMonth => Feed::RankMonth,
        TabFeed::RankYear => Feed::RankYear,
        TabFeed::RankAll => Feed::RankAll,
        TabFeed::Random => Feed::Random,
        TabFeed::Related(id) => Feed::Related(id),
        TabFeed::Tagged(id) => Feed::Tagged(id),
    }
}

impl SiteList {
    /// A list that knows its search and page but holds no books. Showing it reads that page.
    fn revived(site: Site, saved: &SavedTab, size: usize) -> Self {
        let size = if BOOKS_PER_PAGE.contains(&saved.size) {
            saved.size
        } else {
            size
        };
        let search = Search {
            query: Query {
                source: Some(site),
                ..saved.query.clone()
            },
            feed: feed(saved.feed),
            filters: saved.filters.clone(),
        };
        let slice = Slice {
            skip: saved.skip,
            backward: saved.backward,
            stride: saved.stride,
        };
        let pending = (saved.cursor.is_some() || slice != Slice::default()).then(|| {
            let request = Request {
                site,
                search: search.sent(site),
                size,
                cursor: saved.cursor.clone(),
                slice,
                adjacent: vec![],
                serial: 0,
                tab: 0,
            };
            (request, Visit::Jump)
        });
        Self {
            search,
            pending,
            ..Self::new(site, size)
        }
    }
}

pub(super) struct Strip {
    pub(super) tabs: Vec<Tab>,
    pub(super) active: usize,
    closed: Vec<(usize, SavedTab)>,
    /// Every tab, the one used longest ago first.
    used: Vec<u64>,
    /// Tabs opened in the background line up after the last one opened from the same tab.
    run: Option<(u64, u64)>,
}

impl Strip {
    pub(super) fn restore(site: Site, prefs: &DiscoveryPreferences, ids: &mut u64) -> Self {
        let size = prefs.books_per_page(site);
        let saved = prefs.tabs(site);
        let mut make = |list| {
            *ids += 1;
            Tab { id: *ids, list }
        };
        let mut tabs: Vec<_> = saved
            .tabs
            .iter()
            .map(|tab| make(SiteList::revived(site, tab, size)))
            .collect();
        if tabs.is_empty() {
            tabs.push(make(SiteList::new(site, size)));
        }
        let active = saved.active.min(tabs.len() - 1);
        let mut strip = Self {
            used: tabs.iter().map(|tab| tab.id).collect(),
            tabs,
            active,
            closed: vec![],
            run: None,
        };
        strip.touch();
        strip
    }
    pub(super) fn current(&self) -> &Tab {
        &self.tabs[self.active]
    }
    pub(super) fn current_mut(&mut self) -> &mut Tab {
        &mut self.tabs[self.active]
    }
    pub(super) fn index(&self, id: u64) -> Option<usize> {
        self.tabs.iter().position(|tab| tab.id == id)
    }
    fn touch(&mut self) {
        let id = self.current().id;
        self.used.retain(|used| *used != id);
        self.used.push(id);
        self.trim(self.active);
    }
    /// Forget the books of the tabs used longest ago, never those of the shown tab
    /// or of the tab that just received its answer.
    pub(super) fn trim(&mut self, landed: usize) {
        let first = [self.current().id, self.tabs[landed].id];
        let mut seen = HashSet::new();
        let order: Vec<u64> = first
            .into_iter()
            .chain(self.used.iter().rev().copied())
            .filter(|id| seen.insert(*id))
            .collect();
        let mut kept = 0;
        for id in order {
            let Some(at) = self.index(id) else {
                continue;
            };
            if !self.tabs[at].resident() {
                continue;
            }
            kept += 1;
            if kept > KEPT_TABS {
                let tab = &mut self.tabs[at];
                let site = tab.list.search.query.source.unwrap_or(Site::Ex);
                tab.list = SiteList::revived(site, &tab.saved(), tab.list.size);
            }
        }
    }
    fn remember(&mut self, at: usize, saved: SavedTab, site: Site) {
        let blank = SavedTab {
            query: Search::new(site).query,
            size: saved.size,
            ..SavedTab::default()
        };
        if saved == blank {
            return;
        }
        self.closed.push((at, saved));
        if self.closed.len() > CLOSED_TABS {
            self.closed.remove(0);
        }
    }
}

impl Catalog {
    fn next_id(&mut self) -> u64 {
        self.ids += 1;
        self.ids
    }
    pub fn tabs(&self, site: Site) -> &[Tab] {
        &self.strip(site).tabs
    }
    pub fn active_tab(&self, site: Site) -> usize {
        self.strip(site).active
    }
    pub fn active_id(&self, site: Site) -> u64 {
        self.strip(site).current().id
    }
    pub fn tab_index(&self, site: Site, id: u64) -> Option<usize> {
        self.strip(site).index(id)
    }
    pub fn tab_list(&self, site: Site, id: u64) -> Option<&SiteList> {
        let strip = self.strip(site);
        strip.index(id).map(|at| &strip.tabs[at].list)
    }
    /// A tab for this search right of the shown one. It asks for nothing until it is begun
    /// or shown.
    pub fn open_tab(&mut self, site: Site, mut search: Search, focus: bool) -> u64 {
        let id = self.next_id();
        let strip = self.strip_mut(site);
        search.query.source = Some(site);
        let list = SiteList {
            search,
            ..SiteList::new(site, strip.current().list.size)
        };
        let opener = strip.current().id;
        let after = match strip.run {
            Some((from, last)) if from == opener && !focus => strip.index(last),
            _ => None,
        };
        let at = after.unwrap_or(strip.active) + 1;
        strip.tabs.insert(at, Tab { id, list });
        if focus {
            strip.run = None;
            strip.used.push(id);
            strip.active = at;
            strip.touch();
        } else {
            strip.run = Some((opener, id));
            let below = strip.used.len().saturating_sub(1);
            strip.used.insert(below, id);
        }
        id
    }
    /// An empty tab at the end of the strip, shown at once, as a browser's New tab.
    pub fn new_tab(&mut self, site: Site) -> u64 {
        let id = self.open_tab(site, Search::new(site), true);
        let strip = self.strip_mut(site);
        let last = strip.tabs.len() - 1;
        let tab = strip.tabs.remove(strip.active);
        strip.tabs.push(tab);
        strip.active = last;
        id
    }
    /// Show another tab. Its books and page come back as they were.
    pub fn select_tab(&mut self, site: Site, index: usize) -> bool {
        let strip = self.strip_mut(site);
        strip.run = None;
        if index >= strip.tabs.len() || index == strip.active {
            return false;
        }
        strip.active = index;
        strip.touch();
        true
    }
    pub fn cycle_tab(&mut self, site: Site, forward: bool) -> bool {
        let strip = self.strip(site);
        let count = strip.tabs.len();
        if count < 2 {
            return false;
        }
        let to = (strip.active + if forward { 1 } else { count - 1 }) % count;
        self.select_tab(site, to)
    }
    /// Close a tab. The only tab is replaced by a new empty one instead, and the call
    /// says false.
    pub fn close_tab(&mut self, site: Site, index: usize) -> bool {
        if index >= self.tabs(site).len() {
            return false;
        }
        let fresh = self.next_id();
        let strip = self.strip_mut(site);
        let saved = strip.tabs[index].saved();
        strip.run = None;
        if strip.tabs.len() == 1 {
            let size = strip.tabs[0].list.size;
            strip.tabs[0] = Tab {
                id: fresh,
                list: SiteList::new(site, size),
            };
            strip.used = vec![fresh];
            strip.remember(1, saved, site);
            return false;
        }
        let gone = strip.tabs.remove(index);
        strip.used.retain(|id| *id != gone.id);
        strip.remember(index, saved, site);
        if index < strip.active {
            strip.active -= 1;
        } else if index == strip.active {
            strip.active = index.min(strip.tabs.len() - 1);
            strip.touch();
        }
        true
    }
    /// Bring back the tab closed last at its place, with its search and page.
    pub fn reopen_tab(&mut self, site: Site) -> Option<u64> {
        let (at, saved) = self.strip_mut(site).closed.pop()?;
        let id = self.next_id();
        let strip = self.strip_mut(site);
        let size = strip.current().list.size;
        let at = at.min(strip.tabs.len());
        let list = SiteList::revived(site, &saved, size);
        strip.tabs.insert(at, Tab { id, list });
        strip.run = None;
        strip.used.push(id);
        strip.active = at;
        strip.touch();
        Some(id)
    }
    pub fn move_tab(&mut self, site: Site, from: usize, to: usize) -> bool {
        let strip = self.strip_mut(site);
        let count = strip.tabs.len();
        if from >= count || to >= count || from == to {
            return false;
        }
        let shown = strip.current().id;
        let tab = strip.tabs.remove(from);
        strip.tabs.insert(to, tab);
        strip.active = strip.index(shown).unwrap_or_default();
        true
    }
    /// Read the first page of a tab that is not shown, or the page it asked for before.
    pub fn begin_tab(&mut self, site: Site, id: u64) -> Option<Request> {
        let at = self.tab_index(site, id)?;
        let list = &self.strip(site).tabs[at].list;
        let (cursor, slice, visit, size) = match &list.pending {
            Some((request, visit)) => (request.cursor.clone(), request.slice, *visit, request.size),
            None => (None, Slice::default(), Visit::Start, list.size),
        };
        Some(self.load_in(site, at, cursor, slice, visit, size))
    }
    /// Drop the books of every tab of a site, keeping their searches.
    pub fn forget_tabs(&mut self, site: Site) {
        for tab in &mut self.strip_mut(site).tabs {
            tab.list = SiteList {
                search: tab.list.search.clone(),
                ..SiteList::new(site, tab.list.size)
            };
        }
    }
    pub fn saved_tabs(&self, site: Site) -> SiteTabs {
        let strip = self.strip(site);
        SiteTabs {
            tabs: strip.tabs.iter().map(Tab::saved).collect(),
            active: strip.active,
        }
    }
}
