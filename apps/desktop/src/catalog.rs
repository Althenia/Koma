use crate::locale::Locale;
use koma_domain::{
    Advanced, DiscoveryPreferences, Gallery, LanguageStatus, Query, ResultCount, SearchOrder,
    SearchScope, Site, Tag, TagPower,
};
use koma_provider::{Facts, Feed, Paging, advanced};
use std::collections::{HashMap, HashSet};

pub const KEPT_PAGES: usize = 5;
mod tabs;
mod window;
use tabs::Strip;
pub use tabs::{CLOSED_TABS, KEPT_TABS, Tab, TabTitle};
use window::Slice;
pub use window::WindowPage;

/// Whether a saved tab holds no query, feed, filters, or pagination state.
/// Matches `Strip::remember`'s rule so the UI shows the reopen button only when
/// closing a tab actually records it on the closed stack.
pub fn is_blank_saved_tab(site: Site, saved: &koma_domain::SavedTab) -> bool {
    let blank = koma_domain::SavedTab {
        query: Search::new(site).query,
        size: saved.size,
        ..koma_domain::SavedTab::default()
    };
    saved == &blank
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum SourceState {
    #[default]
    Idle,
    Loading,
    Ready,
    SignIn,
    NoAccess,
    Stopped,
    Failed(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Search {
    pub query: Query,
    pub feed: Feed,
    pub filters: Advanced,
}

impl Search {
    pub fn new(site: Site) -> Self {
        Self {
            query: Query {
                source: Some(site),
                ..Query::default()
            },
            feed: Feed::Newest,
            filters: Advanced::default(),
        }
    }

    pub fn show(&mut self, site: Site, feed: Feed) {
        self.feed = feed;
        let (query, filters) = self.carried(site);
        self.query = query;
        self.filters = filters;
    }

    pub fn settle(&mut self, site: Site) {
        self.query.source = Some(site);
        // An old kind mask alone must not switch a saved nhentai favorite to Newest.
        if site == Site::Nh {
            self.filters.excluded = 0;
        }
        if self.carried(site) != (self.query.clone(), self.filters.clone()) {
            self.show(site, Feed::Newest);
        }
    }

    pub fn sent(&self, site: Site) -> Self {
        let mut sent = self.clone();
        sent.query.source = Some(site);
        let filters = &mut sent.filters;
        if site == Site::Nh {
            filters.excluded = 0;
        }
        if sent.query.text.trim().is_empty() {
            filters.scope = SearchScope::Anywhere;
            filters.exclude = false;
        }
        if filters.scope != SearchScope::Tags {
            filters.namespace.clear();
            filters.exact = false;
            filters.power = TagPower::Active;
        } else if site == Site::Nh {
            filters.exact = true;
        }
        if site == Site::Nh && sent.feed == Feed::Favorites {
            sent.name_language();
        }
        sent
    }

    fn name_language(&mut self) {
        let languages = self.filters.effective_languages();
        if languages.len() > 1 {
            return;
        }
        for name in &languages {
            let name = if name == "textless narrative" {
                "speechless"
            } else {
                name
            };
            self.query.add(Tag::new("language", name), false);
        }
        match self.filters.language_status {
            LanguageStatus::Translated => {
                self.query.add(Tag::new("language", "translated"), false);
            }
            LanguageStatus::Original => {
                self.query.add(Tag::new("language", "translated"), true);
            }
            LanguageStatus::Any | LanguageStatus::Rewrite => {}
        }
        self.filters.clear_languages();
    }

    pub fn asked(&self, site: Site) -> Advanced {
        let mut asked = self.filters.clone();
        if site == Site::Nh || self.feed == Feed::Favorites {
            asked.excluded = 0;
        }
        if self.feed == Feed::Favorites {
            asked.min_pages = None;
            asked.max_pages = None;
            asked.rating = None;
            asked.min_favorites = None;
            asked.max_favorites = None;
            asked.newer.clear();
            asked.older.clear();
            if site == Site::Nh {
                asked.clear_languages();
            }
        }
        asked
    }

    pub fn sifts(&self, site: Site) -> bool {
        self.asked(site) != self.filters
    }

    pub fn keeps(&self, g: &Gallery, facts: Facts, now: u64) -> bool {
        if self.feed != Feed::Favorites {
            return true;
        }
        let a = &self.filters;
        let kind = g.tags.iter().find(|tag| tag.kind == "category");
        let since = |age: &str| age_days(age).map(|days| now.saturating_sub(days as u64 * 86_400));
        a.min_pages.is_none_or(|least| g.pages >= least as usize)
            && a.max_pages.is_none_or(|most| g.pages <= most as usize)
            && (g.site != Site::Ex
                || a.excluded == 0
                || kind.is_some_and(|kind| a.matches_category(&kind.name)))
            && (!a.has_language_filter()
                || g.matches_languages(&a.effective_languages(), a.language_status))
            && a.rating
                .is_none_or(|least| facts.rating.is_some_and(|r| r >= u16::from(least) * 100))
            && a.min_favorites
                .is_none_or(|least| facts.favorites.is_some_and(|n| n >= u64::from(least)))
            && a.max_favorites
                .is_none_or(|most| facts.favorites.is_some_and(|n| n <= u64::from(most)))
            && since(&a.newer).is_none_or(|from| facts.added.is_some_and(|at| at >= from))
            && since(&a.older).is_none_or(|until| facts.added.is_some_and(|at| at <= until))
    }

    fn carried(&self, site: Site) -> (Query, Advanced) {
        let given = &self.filters;
        let query = Query {
            source: Some(site),
            ..self.query.clone()
        };
        let words = Advanced {
            scope: given.scope,
            namespace: given.namespace.clone(),
            exact: given.exact,
            exclude: given.exclude,
            power: given.power,
            language: given.language.clone(),
            languages: given.languages.clone(),
            language_status: given.language_status,
            ..Advanced::default()
        };
        let filters = match (site, self.feed) {
            (Site::Nh, Feed::Newest) => Advanced {
                scope: if given.scope == SearchScope::Tags {
                    SearchScope::Tags
                } else {
                    SearchScope::Anywhere
                },
                power: TagPower::Active,
                language_status: if given.language_status == LanguageStatus::Rewrite {
                    LanguageStatus::Any
                } else {
                    given.language_status
                },
                min_pages: given.min_pages,
                max_pages: given.max_pages,
                min_favorites: given.min_favorites,
                max_favorites: given.max_favorites,
                newer: given.newer.clone(),
                older: given.older.clone(),
                order: if given.order == SearchOrder::Favorited {
                    SearchOrder::Default
                } else {
                    given.order
                },
                ..words
            },
            (Site::Nh, Feed::Favorites) => Advanced {
                language: given.language.clone(),
                languages: given.languages.clone(),
                language_status: if given.language_status == LanguageStatus::Rewrite {
                    LanguageStatus::Any
                } else {
                    given.language_status
                },
                min_pages: given.min_pages,
                max_pages: given.max_pages,
                min_favorites: given.min_favorites,
                max_favorites: given.max_favorites,
                newer: given.newer.clone(),
                older: given.older.clone(),
                ..Advanced::default()
            },
            (_, Feed::Favorites) => Advanced {
                scope: if given.scope == SearchScope::Description {
                    SearchScope::Anywhere
                } else {
                    given.scope
                },
                favorite_category: given.favorite_category,
                power: TagPower::Active,
                rating: given.rating,
                newer: given.newer.clone(),
                older: given.older.clone(),
                excluded: given.excluded,
                min_pages: given.min_pages,
                max_pages: given.max_pages,
                order: if matches!(given.order, SearchOrder::Published | SearchOrder::Favorited) {
                    given.order
                } else {
                    SearchOrder::Default
                },
                ..words
            },
            (_, Feed::Newest | Feed::Watched) => {
                let newest = self.feed == Feed::Newest;
                Advanced {
                    scope: if given.scope == SearchScope::Notes {
                        SearchScope::Anywhere
                    } else {
                        given.scope
                    },
                    favorite_category: None,
                    order: SearchOrder::Default,
                    min_favorites: None,
                    max_favorites: None,
                    hash: if newest {
                        given.hash.clone()
                    } else {
                        String::new()
                    },
                    similar: given.similar.filter(|_| newest),
                    ..given.clone()
                }
            }
            _ => {
                return (
                    Query {
                        source: Some(site),
                        ..Query::default()
                    },
                    Advanced::default(),
                );
            }
        };
        (query, filters)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub site: Site,
    pub search: Search,
    pub size: usize,
    pub cursor: Option<String>,
    slice: Slice,
    adjacent: Vec<String>,
    serial: u64,
    tab: u64,
}

impl Request {
    /// The tab that asked. Its answer belongs to that tab alone.
    pub fn tab(&self) -> u64 {
        self.tab
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GalleryTag {
    pub id: u64,
    pub tag: Option<Tag>,
    pub aliases: Vec<String>,
    pub slug: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Page {
    pub rows: Vec<Gallery>,
    pub window: WindowPage,
    pub paging: Paging,
    pub count: Option<ResultCount>,
    pub announcement: Option<String>,
    pub gallery_tags: HashMap<String, Vec<GalleryTag>>,
    pub lists: Vec<(String, u64)>,
    pub added: Option<(u64, u64)>,
    pub facts: HashMap<String, Facts>,
    pub read: Option<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Move {
    First,
    Previous,
    Next,
    Last,
    Page(u32),
    Date(String),
    Gallery(u64),
    Percent(u8),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    Load(Box<Request>),
    Restored(f32),
    Stay,
}

struct Left {
    page: Page,
    cursor: Option<String>,
    scroll: f32,
}

// Only a successful response commits the navigation or replaces the history.
#[derive(Clone, Copy)]
enum Visit {
    Start,
    Refresh,
    Jump,
    Previous,
    Next(f32),
}

pub struct SiteList {
    pub search: Search,
    size: usize,
    state: SourceState,
    shown: Option<Page>,
    cursor: Option<String>,
    pending: Option<(Request, Visit)>,
    trail: Vec<Left>,
    newest: Option<u64>,
}

impl SiteList {
    fn new(site: Site, size: usize) -> Self {
        Self {
            search: Search::new(site),
            size,
            state: SourceState::Idle,
            shown: None,
            cursor: None,
            pending: None,
            trail: vec![],
            newest: None,
        }
    }
    pub fn page_size(&self) -> usize {
        self.pending
            .as_ref()
            .map_or(self.size, |(request, _)| request.size)
    }
    pub fn state(&self) -> &SourceState {
        &self.state
    }
    pub fn page(&self) -> Option<&Page> {
        self.shown.as_ref()
    }
    pub fn loading(&self) -> bool {
        self.state == SourceState::Loading
    }
    pub fn no_hits(&self) -> bool {
        self.state == SourceState::Ready
            && self
                .shown
                .as_ref()
                .is_some_and(|page| page.rows.is_empty() && !self.has_next())
    }
    pub fn has_previous(&self) -> bool {
        !self.trail.is_empty()
            || self.shown.as_ref().is_some_and(|page| {
                page.paging.previous.is_some() || page.window.previous.is_some()
            })
    }
    pub fn has_trail(&self) -> bool {
        !self.trail.is_empty()
    }
    pub fn has_next(&self) -> bool {
        self.shown
            .as_ref()
            .is_some_and(|page| page.paging.next.is_some() || page.window.next.is_some())
    }
    pub fn takes_gallery(&self) -> bool {
        self.search.feed != Feed::Favorites
            && self.shown.as_ref().is_some_and(|page| page.paging.by_date)
    }
    pub fn takes_percent(&self) -> bool {
        self.pages().is_some() || (self.takes_gallery() && self.newest.is_some())
    }
    fn pages(&self) -> Option<(u32, u32)> {
        self.shown.as_ref()?.paging.numbered
    }
    pub fn moves(&self, typed: &str) -> Vec<Move> {
        let typed = typed.trim();
        if let Some(percent) = typed.strip_suffix('%') {
            return percent
                .trim_end()
                .parse()
                .ok()
                .filter(|percent| *percent <= 100 && self.takes_percent())
                .map(Move::Percent)
                .into_iter()
                .collect();
        }
        let Some(number) = typed.parse::<u64>().ok().filter(|number| *number > 0) else {
            return vec![];
        };
        let page = u32::try_from(number)
            .ok()
            .filter(|number| self.pages().is_some_and(|(_, last)| *number <= last));
        page.map(Move::Page)
            .into_iter()
            .chain(self.takes_gallery().then_some(Move::Gallery(number)))
            .collect()
    }
    fn at_percent(&self, percent: u8) -> Option<String> {
        let percent = percent.min(100);
        if let Some((at, last)) = self.pages() {
            let number = (u64::from(last) * u64::from(percent) / 100).max(1);
            return (number != u64::from(at)).then(|| number.to_string());
        }
        let newest = self.newest.filter(|_| self.takes_gallery())?;
        let number = u128::from(newest) * u128::from(100 - percent) / 100;
        Some(format!("next={}", (number + 1).max(2)))
    }
}

pub struct Catalog {
    serial: u64,
    ids: u64,
    ex: Strip,
    nh: Strip,
}

impl Default for Catalog {
    fn default() -> Self {
        Self::new(&DiscoveryPreferences::default())
    }
}

impl Catalog {
    pub fn new(prefs: &DiscoveryPreferences) -> Self {
        let mut ids = 0;
        let ex = Strip::restore(Site::Ex, prefs, &mut ids);
        let nh = Strip::restore(Site::Nh, prefs, &mut ids);
        Self {
            serial: 0,
            ids,
            ex,
            nh,
        }
    }
    fn strip(&self, site: Site) -> &Strip {
        if site == Site::Nh { &self.nh } else { &self.ex }
    }
    fn strip_mut(&mut self, site: Site) -> &mut Strip {
        if site == Site::Nh {
            &mut self.nh
        } else {
            &mut self.ex
        }
    }
    /// The list of the tab shown for this site.
    pub fn list(&self, site: Site) -> &SiteList {
        &self.strip(site).current().list
    }
    pub fn list_mut(&mut self, site: Site) -> &mut SiteList {
        &mut self.strip_mut(site).current_mut().list
    }
    pub fn items(&self, site: Site) -> &[Gallery] {
        self.list(site).page().map_or(&[], |page| &page.rows)
    }
    pub fn facts(&self, g: &Gallery) -> Option<Facts> {
        self.list(g.site).page()?.facts.get(&g.url).copied()
    }
    pub fn page_for(&self, g: &Gallery) -> Option<&Page> {
        self.list(g.site)
            .page()
            .filter(|page| page.rows.iter().any(|row| row.url == g.url))
    }

    pub fn begin(&mut self, site: Site) -> Request {
        self.resize(site, self.list(site).page_size())
    }
    /// Re-page from the beginning. Until it succeeds, the displayed rows,
    /// their navigation history and the saved preference still belong together.
    pub fn resize(&mut self, site: Site, size: usize) -> Request {
        self.load(site, None, Slice::default(), Visit::Start, size)
    }
    pub fn refresh(&mut self, site: Site) -> Request {
        let list = self.list(site);
        if list.pending.is_some() || list.page().is_none() {
            return self.repeat(site);
        }
        self.load(
            site,
            list.cursor.clone(),
            list.page().map(|p| p.window.start).unwrap_or_default(),
            Visit::Refresh,
            list.size,
        )
    }
    pub fn sent(&self, site: Site) -> Result<Vec<String>, String> {
        let list = self.list(site);
        if list.search.filters.scope == SearchScope::Notes {
            return Err("Private notes are not shown here.".into());
        }
        let search = list.search.sent(site);
        let request = advanced::compile(site, search.feed, &search.query, &search.asked(site))
            .map_err(|error| error.to_string())?;
        let words = request.query.compile(site);
        let name = match (site, search.feed) {
            (Site::Nh, Feed::Favorites) => "q",
            (Site::Nh, _) => "query",
            _ => "f_search",
        };
        let mut lines = vec![];
        if !words.is_empty() {
            lines.push(format!("{name}={words}"));
        }
        lines.extend(
            request
                .params
                .iter()
                .map(|(name, value)| format!("{name}={value}")),
        );
        if let Some(page) = list.page().filter(|p| !p.window.sources.is_empty()) {
            for cursor in &page.window.sources {
                if page.paging.numbered.is_some() {
                    lines.push(format!("page={cursor}"));
                } else if cursor.contains('=') {
                    lines.extend(cursor.split('&').map(str::to_owned));
                }
            }
        } else if self.list(site).pages().is_some() {
            lines.push(format!("page={}", list.cursor.as_deref().unwrap_or("1")));
        } else if let Some(cursor) = list.cursor.as_deref().filter(|cursor| cursor.contains('=')) {
            lines.extend(cursor.split('&').map(str::to_owned));
        }
        Ok(lines)
    }
    fn load(
        &mut self,
        site: Site,
        cursor: Option<String>,
        slice: Slice,
        visit: Visit,
        size: usize,
    ) -> Request {
        let at = self.strip(site).active;
        self.load_in(site, at, cursor, slice, visit, size)
    }
    fn load_in(
        &mut self,
        site: Site,
        at: usize,
        cursor: Option<String>,
        slice: Slice,
        visit: Visit,
        size: usize,
    ) -> Request {
        self.serial += 1;
        let serial = self.serial;
        let tab = &mut self.strip_mut(site).tabs[at];
        let id = tab.id;
        let list = &mut tab.list;
        let adjacent = match (visit, list.page()) {
            (Visit::Next(_) | Visit::Previous, Some(page)) => {
                page.rows.iter().map(identity).collect()
            }
            (Visit::Refresh, Some(page)) => page.window.adjacent.clone(),
            _ => Vec::new(),
        };
        let request = Request {
            site,
            size,
            search: list.search.sent(site),
            cursor,
            slice,
            adjacent,
            serial,
            tab: id,
        };
        list.state = SourceState::Loading;
        list.pending = Some((request.clone(), visit));
        request
    }

    fn repeat(&mut self, site: Site) -> Request {
        let Some((request, visit)) = self.list_mut(site).pending.take() else {
            return self.begin(site);
        };
        self.load(site, request.cursor, request.slice, visit, request.size)
    }

    pub fn turn(&mut self, site: Site, to: Move, scroll: f32) -> Step {
        let list = self.list_mut(site);
        if list.loading() {
            return Step::Stay;
        }
        let Some(page) = &list.shown else {
            return Step::Stay;
        };
        let paging = page.paging.clone();
        if to == Move::Previous
            && let Some(left) = list.trail.pop()
        {
            list.shown = Some(left.page);
            list.cursor = left.cursor;
            list.pending = None;
            list.state = SourceState::Ready;
            return Step::Restored(left.scroll);
        }
        let partial = match to {
            Move::Next => page.window.next.clone(),
            Move::Previous => page.window.previous.clone(),
            _ => None,
        };
        let slice = Slice {
            stride: page.window.start.stride,
            backward: site == Site::Ex
                && paging.numbered.is_none()
                && matches!(to, Move::Previous | Move::Last),
            skip: 0,
        };
        let cursor = match to {
            Move::First => paging.first,
            Move::Previous => paging.previous,
            Move::Next => paging.next,
            Move::Last => paging.last,
            Move::Page(number) => paging
                .at_page(number)
                .filter(|_| paging.numbered.is_some_and(|(at, _)| at != number)),
            Move::Date(ref date) => paging.at_date(date),
            Move::Gallery(number) => list
                .takes_gallery()
                .then(|| format!("next={}", number.saturating_add(1))),
            Move::Percent(percent) => list.at_percent(percent),
        };
        if cursor.is_none() && partial.is_none() {
            return Step::Stay;
        }
        let (cursor, slice) = partial.unwrap_or((cursor, slice));
        let visit = match to {
            Move::Next => Visit::Next(scroll),
            Move::Previous => Visit::Previous,
            _ => Visit::Jump,
        };
        let size = list.size;
        Step::Load(Box::new(self.load(site, cursor, slice, visit, size)))
    }

    pub fn retry(&mut self, site: Site) -> Option<Request> {
        let list = self.list(site);
        if !matches!(
            list.state,
            SourceState::Failed(_)
                | SourceState::Stopped
                | SourceState::SignIn
                | SourceState::NoAccess
        ) {
            return None;
        }
        Some(self.repeat(site))
    }

    pub fn cancel(&mut self, site: Site) {
        let list = self.list_mut(site);
        if list.loading() {
            list.state = SourceState::Idle;
        }
    }

    pub fn wake(&mut self, site: Site) -> Option<Request> {
        let list = self.list(site);
        if list.state != SourceState::Idle {
            return None;
        }
        Some(self.repeat(site))
    }

    pub fn dismiss(&mut self, site: Site) {
        let list = self.list_mut(site);
        if list.shown.is_some() && matches!(list.state, SourceState::Failed(_)) {
            list.pending = None;
            list.state = SourceState::Ready;
        }
    }

    pub fn stop(&mut self, site: Site) {
        let list = self.list_mut(site);
        if list.loading() {
            list.pending = None;
            list.state = if list.shown.is_some() {
                SourceState::Ready
            } else {
                SourceState::Stopped
            };
        }
    }

    pub fn suspend(&mut self, site: Site) -> SiteList {
        self.cancel(site);
        let fresh = SiteList {
            search: self.list(site).search.clone(),
            ..SiteList::new(site, self.list(site).size)
        };
        std::mem::replace(self.list_mut(site), fresh)
    }
    pub fn resume(&mut self, site: Site, list: SiteList) {
        *self.list_mut(site) = list;
    }

    pub fn forget(&mut self, site: Site) {
        let search = self.list(site).search.clone();
        *self.list_mut(site) = SiteList {
            search,
            ..SiteList::new(site, self.list(site).size)
        };
    }

    pub fn finish(&mut self, request: Request, result: Result<Page, String>) -> bool {
        let strip = self.strip_mut(request.site);
        let Some(at) = strip.index(request.tab) else {
            return false;
        };
        let landed = strip.tabs[at].list.land(request, result);
        if landed {
            strip.trim(at);
        }
        landed
    }
}

impl SiteList {
    fn land(&mut self, request: Request, result: Result<Page, String>) -> bool {
        let list = self;
        let Some((pending, visit)) = &list.pending else {
            return false;
        };
        if !list.loading() || pending != &request {
            return false;
        }
        let visit = *visit;
        match result {
            Ok(mut page) => {
                if matches!(visit, Visit::Start | Visit::Jump) {
                    list.trail.clear();
                }
                if matches!(visit, Visit::Start) {
                    list.size = request.size;
                    list.newest = None;
                }
                page.window.adjacent = request.adjacent;
                let mut seen = HashSet::new();
                page.rows
                    .retain(|g| g.site == request.site && seen.insert(identity(g)));
                page.paging.next = page
                    .paging
                    .next
                    .filter(|next| Some(next) != request.cursor.as_ref());
                list.newest = list.newest.max(newest_id(&page.rows));
                let left = list.shown.replace(page);
                let cursor = std::mem::replace(&mut list.cursor, request.cursor);
                if let (Visit::Next(scroll), Some(page)) = (visit, left) {
                    list.trail.push(Left {
                        page,
                        cursor,
                        scroll,
                    });
                    if list.trail.len() > KEPT_PAGES {
                        list.trail.remove(0);
                    }
                }
                list.pending = None;
                list.state = SourceState::Ready;
            }
            Err(error) => list.state = failure(request.site, error),
        }
        true
    }
}

fn failure(site: Site, error: String) -> SourceState {
    let lower = error.to_lowercase();
    let says = |words: &[&str]| words.iter().any(|word| lower.contains(word));
    let sign_in = format!("sign in to {}", site.name().to_lowercase());
    if site == Site::Ex && says(&["doesn't open for this account"]) {
        SourceState::NoAccess
    } else if says(&[
        sign_in.as_str(),
        "sign-in required",
        "sign in required",
        "session expired",
        "invalid session",
        "signed out",
        "http 401",
    ]) {
        SourceState::SignIn
    } else {
        SourceState::Failed(error)
    }
}

const FAULTY: [&str; 15] = [
    "ambiguous ",
    "cannot read provider",
    "conflicting ",
    "different gallery",
    "duplicate ",
    "incomplete ",
    "incorrect ",
    "invalid ",
    "mismatched ",
    "missing ",
    "multiple gallery tokens",
    "provider rejected the request",
    "provider response",
    "returned ",
    "unexpected ",
];

/// Says why a site failed in words for the reader, as whole sentences.
pub fn explain(error: &str, locale: Locale) -> String {
    let lower = error.to_lowercase();
    let status = lower
        .strip_prefix("http ")
        .and_then(|rest| rest.split('.').next())
        .filter(|code| code.len() == 3 && code.bytes().all(|b| b.is_ascii_digit()));
    let number = |text: &str| {
        text.split(|c: char| !c.is_ascii_digit())
            .find(|part| !part.is_empty())
            .unwrap_or_default()
            .to_owned()
    };
    let text = |key: &'static str| locale.text(key).unwrap_or(key).to_owned();
    let mut said = if let Some((_, wait)) = lower.split_once("retry in ") {
        text("The site asks Koma to wait. Try again in {n} seconds.").replace("{n}", &number(wait))
    } else if status == Some("429") {
        text("Too many requests. Try again later.")
    } else if status == Some("403") {
        text("The site refused access. Check your sign-in, or open the site in a browser once.")
    } else if let Some(code) = status {
        text("The site answered with error {n}.").replace("{n}", code)
    } else if lower.starts_with("tls ") {
        text(
            "Koma couldn't make a safe connection. Check your connection and the date and time of this computer.",
        )
    } else if lower.contains("redirect refused") {
        text("The site sent Koma to another page. Check your sign-in.")
    } else if lower.contains("metadata matched") || lower.contains("metadata did not match") {
        text("The books the site sent don't fit your filters. Try again or change the filters.")
    } else if lower.contains("rejected gallery metadata") {
        text("The site didn't give the details of these books. Check your sign-in.")
    } else if FAULTY.iter().any(|start| lower.starts_with(start)) || lower.contains(" at line ") {
        text("The site sent an answer that Koma can't read. Try again later.")
    } else {
        locale.say(error).trim_end().to_owned()
    };
    if !said.ends_with(['.', '!', '?', '…', '。', '！', '？']) {
        said.push(match locale.code() {
            code if code.starts_with("zh") => '。',
            _ => '.',
        });
    }
    said
}

pub fn flip(query: &mut Query, tag: &Tag) {
    for (chip, out) in &mut query.chips {
        if chip == tag {
            *out = !*out;
        }
    }
}

pub fn gallery_id(g: &Gallery) -> Option<u64> {
    g.url
        .strip_prefix(&format!("https://{}/g/", g.site.host()))?
        .split('/')
        .next()?
        .parse()
        .ok()
}

fn identity(g: &Gallery) -> String {
    gallery_id(g).map_or_else(|| g.url.clone(), |id| id.to_string())
}

pub fn unseen(rows: &[Gallery], seen: Option<u64>) -> usize {
    seen.map_or(0, |seen| {
        rows.iter()
            .filter(|g| gallery_id(g).is_some_and(|id| id > seen))
            .count()
    })
}

pub fn newest_id(rows: &[Gallery]) -> Option<u64> {
    rows.iter().filter_map(gallery_id).max()
}

fn common_tag(tag: &Tag) -> bool {
    matches!(
        (tag.kind.as_str(), tag.name.as_str()),
        (
            "tag",
            "full color" | "story arc" | "webtoon" | "rough translation" | "multi-work series"
        ) | ("language", "english" | "japanese" | "chinese" | "spanish")
    )
}

pub fn ranked_hints(
    query: &Query,
    hits: &[(Site, Tag)],
    vocabulary: &[Tag],
    translated: &[(Tag, u8)],
    chinese_first: bool,
) -> Vec<(Option<Site>, Tag)> {
    ranked_hints_inner(query, hits, vocabulary, translated, chinese_first, None, 8)
}

pub fn ranked_hints_scoped(
    query: &Query,
    hits: &[(Site, Tag)],
    vocabulary: &[Tag],
    translated: &[(Tag, u8)],
    chinese_first: bool,
    namespace_filter: Option<&str>,
) -> Vec<(Option<Site>, Tag)> {
    ranked_hints_inner(
        query,
        hits,
        vocabulary,
        translated,
        chinese_first,
        namespace_filter,
        12,
    )
}

fn ranked_hints_inner(
    query: &Query,
    hits: &[(Site, Tag)],
    vocabulary: &[Tag],
    translated: &[(Tag, u8)],
    chinese_first: bool,
    namespace_filter: Option<&str>,
    limit: usize,
) -> Vec<(Option<Site>, Tag)> {
    let raw = query
        .text
        .trim()
        .trim_start_matches(['+', '-'])
        .trim()
        .to_lowercase();
    let (typed_kind, needle) = raw.split_once(':').unwrap_or(("", &raw));
    let kind = if !typed_kind.is_empty() {
        typed_kind
    } else {
        namespace_filter.unwrap_or("")
    };
    let needle = needle.trim_matches(['"', '$', ' ']);
    if needle.is_empty() {
        return vec![];
    }
    let mut ranked = Vec::new();
    let mut add = |source: Option<Site>, t: &Tag, translation: Option<u8>| {
        if !t.public_tag()
            || (!kind.is_empty()
                && kind != t.kind
                && !(kind == "other" && t.kind == "tag")
                && !(kind == "tag" && t.kind == "other"))
            || query.chips.iter().any(|(c, _)| c == t)
        {
            return;
        }
        let common = common_tag(t);
        let score = if common {
            t.rank(needle)
        } else if t.name == needle {
            Some(0)
        } else if t.name.starts_with(needle) {
            Some(1)
        } else if t.name.contains(needle) {
            Some(2)
        } else {
            None
        };
        let Some(best) = score.into_iter().chain(translation).min() else {
            return;
        };
        let translated = translation == Some(best);
        let origin = if common { None } else { source };
        ranked.push((
            (
                best,
                best != 0 && translated != chinese_first,
                !common,
                t.name.clone(),
                t.kind.clone(),
                origin.map(Site::name),
            ),
            (origin, t.clone()),
        ));
    };
    for (site, tag) in hits {
        if query.source.is_none_or(|s| s == *site) && *site != Site::Local {
            add(Some(*site), tag, None);
        }
    }
    for tag in vocabulary {
        add(None, tag, None);
    }
    for (tag, score) in translated {
        add(Some(query.source.unwrap_or(Site::Ex)), tag, Some(*score));
    }
    ranked.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    let mut seen = std::collections::HashSet::new();
    ranked
        .into_iter()
        .map(|(_, hint)| hint)
        .filter(|hint| seen.insert(hint.clone()))
        .take(limit)
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Day {
    pub year: i32,
    pub month: u32,
    pub day: u32,
}

impl Day {
    pub fn from_number(number: i64) -> Self {
        let shifted = number + 719_468;
        let era = shifted.div_euclid(146_097);
        let of_era = shifted.rem_euclid(146_097);
        let year_of_era = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
        let of_year = of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
        let part = (5 * of_year + 2) / 153;
        let month = if part < 10 { part + 3 } else { part - 9 };
        Self {
            year: (year_of_era + era * 400 + i64::from(month <= 2)) as i32,
            month: month as u32,
            day: (of_year - (153 * part + 2) / 5 + 1) as u32,
        }
    }
    pub fn at(seconds: u64) -> Self {
        Self::from_number((seconds / 86_400) as i64)
    }
    pub fn number(self) -> i64 {
        let year = i64::from(self.year) - i64::from(self.month <= 2);
        let era = year.div_euclid(400);
        let year_of_era = year.rem_euclid(400);
        let month = i64::from(self.month);
        let part = if month > 2 { month - 3 } else { month + 9 };
        let of_year = (153 * part + 2) / 5 + i64::from(self.day) - 1;
        era * 146_097 + year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + of_year - 719_468
    }
    pub fn month_name(self) -> &'static str {
        [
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
        ][self.month as usize - 1]
    }
    pub fn step_month(self, delta: i32) -> Self {
        let months = self.year * 12 + self.month as i32 - 1 + delta;
        Self {
            year: months.div_euclid(12),
            month: months.rem_euclid(12) as u32 + 1,
            day: 1,
        }
    }
    pub fn month_days(self) -> u32 {
        (self.step_month(1).number() - Self { day: 1, ..self }.number()) as u32
    }
    pub fn weekday(self) -> u32 {
        (self.number() + 3).rem_euclid(7) as u32
    }
    pub fn iso(self) -> String {
        format!("{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }
}

pub fn age_days(age: &str) -> Option<i64> {
    let (count, unit) = age
        .trim()
        .split_at_checked(age.trim().len().checked_sub(1)?)?;
    let count = count.parse::<i64>().ok().filter(|count| *count > 0)?;
    match unit {
        "d" => Some(count),
        "m" => Some(count * 30),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use koma_domain::{SavedTab, TabFeed};

    #[test]
    fn blank_saved_tab_matches_strip_remember_rule() {
        for site in [Site::Ex, Site::Nh] {
            let blank = SavedTab {
                query: Search::new(site).query,
                size: 50,
                ..SavedTab::default()
            };
            assert!(is_blank_saved_tab(site, &blank));

            let mut with_text = blank.clone();
            with_text.query.text = "pepper".into();
            assert!(!is_blank_saved_tab(site, &with_text));

            let mut with_feed = blank.clone();
            with_feed.feed = TabFeed::Favorites;
            assert!(!is_blank_saved_tab(site, &with_feed));

            let mut with_cursor = blank.clone();
            with_cursor.cursor = Some("next".into());
            assert!(!is_blank_saved_tab(site, &with_cursor));
        }
    }
}
