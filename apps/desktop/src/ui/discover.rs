use super::*;
use koma_desktop::catalog::{
    Day, Move, Page, Search, SiteList, SourceState, Step, flip, newest_id, ranked_hints_scoped,
    unseen,
};
use net::{Feed, connection::ReadControl};
use std::{
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

mod hints;
mod moves;
mod page;
mod saved;
mod tabs;
mod tags;

pub(super) use moves::SiteAct;

const NEWS_PAUSE: Duration = Duration::from_secs(15 * 60);
const NEWS_MOST: usize = 8;
const CHECKING: &str = "Checking…";
const KIND_PRESETS: [u16; 3] = [2, 4, 8];
const SETTLE: Duration = Duration::from_millis(350);

#[derive(Clone, Default)]
pub(super) struct News {
    pub(super) count: usize,
    pub(super) books: Vec<Gallery>,
}

struct Parked {
    list: SiteList,
    scroll: f32,
}

pub(super) struct Sites {
    facets: bool,
    checking: bool,
    timer: Option<gpui::Task<()>>,
    month: Option<Day>,
    opened: HashMap<Site, String>,
    parked: HashMap<String, Parked>,
    news: HashMap<String, News>,
    news_at: HashMap<String, Instant>,
    news_task: Option<gpui::Task<()>>,
    related: Option<(u64, Gallery)>,
    number: String,
    without: Option<page::Without>,
    hinted: std::cell::RefCell<Option<hints::Hinted>>,
    dismissed: Option<String>,
    form: saved::Form,
    directory: tags::Directory,
    memos: HashMap<u64, tabs::Memo>,
    behind: bool,
    strip: [ScrollHandle; 2],
    closing: Vec<tabs::ClosingTab>,
    opening: Vec<tabs::OpeningTab>,
    tab_used: HashMap<u64, u64>,
    tab_clock: u64,
    closed: [Vec<Option<tabs::Memo>>; 2],
}

impl Sites {
    pub(super) fn new(cx: &mut App) -> Self {
        Self {
            facets: false,
            checking: false,
            timer: None,
            month: None,
            opened: HashMap::new(),
            parked: HashMap::new(),
            news: HashMap::new(),
            news_at: HashMap::new(),
            without: None,
            hinted: Default::default(),
            news_task: None,
            related: None,
            number: String::new(),
            dismissed: None,
            form: saved::Form::new(cx),
            directory: tags::Directory::new(cx),
            memos: HashMap::new(),
            behind: false,
            strip: Default::default(),
            closing: Vec::new(),
            opening: Vec::new(),
            tab_used: HashMap::new(),
            tab_clock: 0,
            closed: Default::default(),
        }
    }
}

struct Job {
    control: ReadControl,
    request: Request,
}

struct HintJob {
    control: ReadControl,
    serial: u64,
    site: Site,
    text: String,
    locale: String,
}

pub(super) struct SearchPool {
    requests: Sender<Job>,
    hints: Sender<HintJob>,
    epoch: Arc<AtomicU64>,
    /// The read each provider tab waits for.
    running: HashMap<u64, ReadControl>,
    suggestion: Option<ReadControl>,
}

fn sift(search: &Search, page: &mut net::SearchPage) {
    let now = seconds();
    let facts = &page.facts;
    page.rows
        .retain(|g| search.keeps(g, facts.get(&g.url).copied().unwrap_or_default(), now));
}

fn load(request: &Request) -> anyhow::Result<Page> {
    let search = &request.search;
    let filters = search.asked(request.site);
    request.load_with(seconds(), |cursor| {
        net::discover(request.site, search.feed, &search.query, cursor, &filters)
    })
}

impl SearchPool {
    pub(super) fn new(tx: &Sender<Event>) -> Self {
        let (requests, jobs) = async_channel::bounded::<Job>(4);
        let (hints, suggestions) = async_channel::bounded::<HintJob>(1);
        let epoch = Arc::new(AtomicU64::new(0));
        for _ in 0..2 {
            let (tx, jobs) = (tx.clone(), jobs.clone());
            thread::spawn(move || {
                while let Ok(job) = jobs.recv_blocking() {
                    if job.control.canceled() {
                        continue;
                    }
                    let result = job
                        .control
                        .run(|| load(&job.request))
                        .map_err(|error| error.to_string());
                    if job.control.canceled() {
                        continue;
                    }
                    if tx
                        .send_blocking(Event::Results(Box::new((job.request, result))))
                        .is_err()
                    {
                        break;
                    }
                }
            });
        }
        let (tx, latest) = (tx.clone(), epoch.clone());
        thread::spawn(move || {
            while let Ok(hint) = suggestions.recv_blocking() {
                let current =
                    || hint.serial == latest.load(Ordering::Acquire) && !hint.control.canceled();
                if !current() {
                    continue;
                }
                let found = hint.control.run(|| {
                    if hint.site == Site::Nh {
                        net::nh_config()?;
                    }
                    net::suggest_localized(hint.site, &hint.text, &hint.locale)
                });
                if let Ok(tags) = found
                    && current()
                    && tx
                        .send_blocking(Event::Hints(hint.serial, hint.site, tags))
                        .is_err()
                {
                    break;
                }
            }
        });
        Self {
            requests,
            hints,
            epoch,
            running: HashMap::new(),
            suggestion: None,
        }
    }

    pub(super) fn serial(&self) -> u64 {
        self.epoch.load(Ordering::Acquire)
    }

    fn forget_hints(&mut self) {
        self.epoch.fetch_add(1, Ordering::AcqRel);
        if let Some(read) = self.suggestion.take() {
            read.cancel();
        }
    }

    fn stop(&mut self, tab: u64) {
        if let Some(read) = self.running.remove(&tab) {
            read.cancel();
        }
    }

    fn stop_all(&mut self) {
        for (_, read) in self.running.drain() {
            read.cancel();
        }
    }
}

impl Drop for SearchPool {
    fn drop(&mut self) {
        self.forget_hints();
        self.stop_all();
    }
}

fn seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_secs())
}

fn kind_presets() -> impl Iterator<Item = (Option<&'static str>, u16)> {
    let only = CATEGORIES
        .iter()
        .filter(|(_, bit)| KIND_PRESETS.contains(bit))
        .map(|(name, bit)| (Some(*name), CATEGORY_MASK ^ bit));
    std::iter::once((None, 0)).chain(only)
}

pub(super) fn today() -> Day {
    Day::at(seconds())
}

pub(super) fn site_tab(site: Site) -> usize {
    match site {
        Site::Nh => Place::Nhentai.tab(),
        Site::Local => Place::Library.tab(),
        _ => Place::ExHentai.tab(),
    }
}

fn quick_feed(feed: QuickFeed) -> Feed {
    match feed {
        QuickFeed::Newest => Feed::Newest,
        QuickFeed::Watched => Feed::Watched,
        QuickFeed::Favorites => Feed::Favorites,
    }
}

impl Desk {
    pub(super) fn site_books(&self, site: Site) -> &[Gallery] {
        self.catalog.items(site)
    }

    pub(super) fn search_of(&self, site: Site) -> &Search {
        &self.catalog.list(site).search
    }

    pub(super) fn private(&self, site: Site) -> bool {
        self.search_of(site).filters.scope == SearchScope::Notes
    }

    pub(super) fn query_changed(&mut self) {
        self.hint = None;
        self.hint_open = false;
        self.suggestion_tags.clear();
        self.search_pool.forget_hints();
        if self.place().site().is_none() {
            self.shelves[self.tab].reset();
        }
    }

    pub(super) fn restore_query(&mut self, q: Query, w: &mut Window, cx: &mut Context<Self>) {
        self.query = q;
        self.input
            .update(cx, |input, c| input.set(&self.query.text, w, c));
        self.query_changed();
    }

    fn scroll_place(&self, site: Site) -> f32 {
        let shelf = &self.shelves[site_tab(site)];
        f32::from(shelf.scroll.offset().y)
    }

    fn show_page_at(&mut self, site: Site, scroll: f32) {
        let shelf = &mut self.shelves[site_tab(site)];
        shelf.reset();
        shelf.scroll.set_offset(point(px(0.), px(scroll)));
    }

    /// Stop the read of the tab shown for this site.
    fn stop_shown(&mut self, site: Site) {
        let tab = self.catalog.active_id(site);
        self.search_pool.stop(tab);
    }

    fn send_request(&mut self, request: Request) {
        let tab = request.tab();
        self.search_pool.stop(tab);
        let control = ReadControl::default();
        self.search_pool.running.insert(tab, control.clone());
        let job = Job {
            control,
            request: request.clone(),
        };
        if self.search_pool.requests.try_send(job).is_err() {
            self.search_pool.stop(tab);
            self.catalog.finish(
                request,
                Err("The search could not start. Try again.".to_owned()),
            );
        }
    }

    pub(super) fn receive_results(&mut self, request: Request, result: Result<Page, String>) {
        let site = request.site;
        let tab = request.tab();
        let shown = tab == self.catalog.active_id(site);
        let arrived = result.is_ok();
        let size = request.size;
        if !self.catalog.finish(request, result) {
            return;
        }
        self.search_pool.running.remove(&tab);
        if arrived {
            if size != self.lib.discovery.books_per_page(site) {
                self.lib.discovery.set_books_per_page(site, size);
                self.sites
                    .parked
                    .retain(|_, parked| parked.list.search.query.source != Some(site));
                self.save();
            }
            if shown {
                self.show_page_at(site, 0.);
                self.mark_seen(site);
            } else if let Some(memo) = self.sites.memos.get_mut(&tab) {
                memo.page_arrived();
            }
        }
        self.tabs_changed(site);
    }

    pub(super) fn submit(&mut self, site: Site) {
        self.submit_search(site, None);
    }

    fn submit_search(&mut self, site: Site, size: Option<usize>) {
        self.sites.timer = None;
        self.sites.without = None;
        if self.place().site() == Some(site) && !self.query.public_terms() {
            self.status = "Local and private words are never sent to a site.".into();
            return;
        }
        self.sites.opened.remove(&site);
        if self.place().site() == Some(site) {
            self.catalog.list_mut(site).search.query = self.query.clone();
        }
        let list = self.catalog.list_mut(site);
        list.search.settle(site);
        let search = list.search.clone();
        if self.place().site() == Some(site) {
            self.query = search.query.clone();
            self.close_book();
            self.query_changed();
        }
        if !search.query.public_terms() {
            self.status = "Local and private words are never sent to a site.".into();
            return;
        }
        let plain = search.filters == Advanced::default();
        if search.feed == Feed::Watched && !self.private(site) {
            self.lib.discovery.watched = Some((search.query.clone(), search.filters.clone()));
            self.save();
        }
        if search.feed == Feed::Newest && plain && !search.query.is_empty() {
            self.lib.record_query(&search.query);
            self.save();
        }
        let request = match size {
            Some(size) => self.catalog.resize(site, size),
            None => self.catalog.begin(site),
        };
        self.send_request(request);
        self.remember_tabs(site);
    }

    fn park(&mut self, site: Site) {
        let Some(name) = self.sites.opened.remove(&site) else {
            return;
        };
        let pinned = self.lib.quick_searches.iter().any(|item| {
            let search = self.search_of(site);
            item.tab
                && item.name == name
                && item.query == search.query
                && item.effective_filters() == search.filters
                && quick_feed(item.feed) == search.feed
        });
        if pinned && self.catalog.list(site).page().is_some() {
            self.stop_shown(site);
            let scroll = self.scroll_place(site);
            let list = self.catalog.suspend(site);
            self.sites.parked.insert(name, Parked { list, scroll });
        }
    }

    pub(super) fn run_search(
        &mut self,
        site: Site,
        mut search: Search,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.park(site);
        search.query.source = Some(site);
        let query = search.query.clone();
        self.catalog.list_mut(site).search = search;
        if self.place().site() != Some(site) || self.page > 0 || self.active.is_some() {
            self.navigate(site_tab(site), cx);
        }
        self.sites.directory.open = false;
        self.restore_query(query, w, cx);
        self.submit(site);
    }

    pub(super) fn search_site(
        &mut self,
        query: Query,
        filters: Advanced,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let site = query
            .source
            .filter(|site| *site != Site::Local)
            .unwrap_or(Site::Ex);
        let search = Search {
            query,
            feed: Feed::Newest,
            filters,
        };
        self.open_search(site, search, None, w, cx);
    }

    pub(super) fn search_picture(&mut self, hash: String, w: &mut Window, cx: &mut Context<Self>) {
        let query = Query {
            source: Some(Site::Ex),
            ..Query::default()
        };
        let filters = Advanced {
            hash,
            ..Advanced::default()
        };
        self.search_site(query, filters, w, cx);
    }

    fn show_feed(&mut self, site: Site, feed: Feed, w: &mut Window, cx: &mut Context<Self>) {
        self.park(site);
        let mut search = self.search_of(site).clone();
        search.query = self.query.clone();
        let remembered = self
            .lib
            .discovery
            .watched
            .clone()
            .filter(|(query, _)| feed == Feed::Watched && query.public_terms());
        if let Some((query, filters)) = remembered {
            search.query = query;
            search.filters = filters;
        }
        search.show(site, feed);
        if feed == Feed::Newest {
            search.filters.order = SearchOrder::Default;
        }
        self.run_search(site, search, w, cx);
    }

    pub(super) fn change_filters(
        &mut self,
        site: Site,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut Advanced),
    ) {
        change(&mut self.catalog.list_mut(site).search.filters);
        self.search_soon(site, cx);
    }

    pub(super) fn search_soon(&mut self, site: Site, cx: &mut Context<Self>) {
        let timer = cx.background_executor().timer(SETTLE);
        self.sites.timer = Some(cx.spawn(async move |this, c| {
            timer.await;
            let _ = this.update(c, |s, c| {
                if s.place().site() == Some(site) && !s.lock.locked() {
                    s.submit(site);
                    c.notify();
                }
            });
        }));
        cx.notify();
    }

    fn clear_search(&mut self, site: Site, w: &mut Window, cx: &mut Context<Self>) {
        self.run_search(site, Search::new(site), w, cx);
    }

    fn close_book(&mut self) {
        self.active = None;
        self.reset_detail();
    }

    fn turn_page(&mut self, site: Site, to: Move) {
        let scroll = self.scroll_place(site);
        self.close_book();
        match self.catalog.turn(site, to, scroll) {
            Step::Load(request) => self.send_request(*request),
            Step::Restored(scroll) => self.show_page_at(site, scroll),
            Step::Stay => {}
        }
    }

    pub(super) fn page_back(&mut self, _: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(site) = self.place().site() else {
            return false;
        };
        if self.sites.directory.open {
            self.sites.directory.open = false;
        } else if self.catalog.list(site).has_trail() {
            self.turn_page(site, Move::Previous);
        } else {
            return false;
        }
        cx.notify();
        true
    }

    fn retry(&mut self, site: Site) {
        if let Some(request) = self.catalog.retry(site) {
            self.send_request(request);
        }
    }

    fn check_again(&mut self, site: Site) {
        self.sites.checking = true;
        self.status = CHECKING.into();
        self.check_access(site);
    }

    pub(super) fn access_checked(&mut self) {
        if !std::mem::take(&mut self.sites.checking) {
            return;
        }
        if self.status == CHECKING {
            self.status.clear();
        }
        if self.catalog.list(Site::Ex).state() == &SourceState::NoAccess {
            self.retry(Site::Ex);
        }
    }

    fn refresh_page(&mut self, site: Site) {
        if self.sites.timer.is_some() {
            self.submit(site);
            return;
        }
        let request = self.catalog.refresh(site);
        self.send_request(request);
    }

    fn stop_search(&mut self, site: Site) {
        self.stop_shown(site);
        self.catalog.stop(site);
    }

    pub(super) fn cancel_discovery(&mut self) {
        self.search_pool.stop_all();
        for site in Site::ALL {
            self.catalog.cancel(site);
        }
        self.sites.timer = None;
        self.sites.news_task = None;
        self.sites.directory.stop();
        self.query_changed();
    }

    pub(super) fn leave_site(&mut self) {
        let unsent = self.sites.timer.take().is_some();
        self.sites.directory.stop();
        self.sites.without = None;
        if let Some(site) = self.place().site() {
            self.stop_shown(site);
            self.catalog.cancel(site);
            if unsent {
                let search = &mut self.catalog.list_mut(site).search;
                search.query = self.query.clone();
                search.settle(site);
                self.query = search.query.clone();
                self.sites.opened.remove(&site);
                self.catalog.forget(site);
            }
            self.search_pool.forget_hints();
        }
    }

    pub(super) fn reload_site(&mut self, site: Site, cx: &mut Context<Self>) {
        self.catalog.forget_tabs(site);
        self.tabs_changed(site);
        self.shelves[site_tab(site)].reset();
        self.sites.parked.clear();
        self.sites.news.clear();
        self.sites.news_at.clear();
        cx.notify();
    }

    pub(super) fn account_changed(&mut self, site: Site, w: &Window, cx: &mut Context<Self>) {
        self.reload_site(site, cx);
        self.sites.opened.remove(&site);
        self.catalog.list_mut(site).search = Search::new(site);
        if self.place().site() == Some(site) {
            self.query = Query::default();
            self.input.update(cx, |input, c| input.set("", w, c));
            self.active = None;
        } else {
            let place = Place::of(site_tab(site)) as usize;
            self.queries[place] = Query::default();
            self.fields[place].update(cx, |input, c| input.set("", w, c));
        }
        self.query_changed();
        self.reset_detail();
        self.cancel_link();
        self.revealed = None;
        self.clear_images(cx);
        self.sources.account_changed();
    }

    fn inherited(&self, tag: &Tag, site: Site) -> Search {
        let search = self.search_of(site);
        let here = self.place().site() == Some(site) && !self.private(site);
        let inherit = if here {
            self.lib.discovery.inherit
        } else {
            Inherit::None
        };
        let (query, filters) = inherit.follow(&search.query, &search.filters, site, tag.clone());
        let keeps =
            inherit != Inherit::None && matches!(search.feed, Feed::Watched | Feed::Favorites);
        Search {
            query,
            feed: if keeps { search.feed } else { Feed::Newest },
            filters,
        }
    }

    fn tag_site(&self) -> Site {
        self.active
            .as_ref()
            .map(|g| g.site)
            .or(self.place().site())
            .filter(|site| *site != Site::Local)
            .unwrap_or(Site::Ex)
    }

    fn tag_search(&mut self, tag: Tag, excluded: bool, w: &mut Window, cx: &mut Context<Self>) {
        if !tag.public_tag() {
            self.navigate(Place::Library.tab(), cx);
            let mut query = Query::default();
            query.add(tag, excluded);
            self.restore_query(query, w, cx);
            return;
        }
        let site = self.tag_site();
        let mut search = self.inherited(&tag, site);
        search.query.add(tag, excluded);
        self.open_search(site, search, None, w, cx);
    }

    pub(super) fn follow_tag(&mut self, tag: Tag, w: &mut Window, cx: &mut Context<Self>) {
        self.tag_search(tag, false, w, cx);
    }

    pub(super) fn exclude_tag(&mut self, tag: Tag, w: &mut Window, cx: &mut Context<Self>) {
        self.tag_search(tag, true, w, cx);
    }

    pub(super) fn follow_related(
        &mut self,
        g: Gallery,
        id: u64,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let search = Search {
            feed: Feed::Related(id),
            ..Search::new(Site::Nh)
        };
        self.open_search(Site::Nh, search, Some((id, g)), w, cx);
    }

    pub(super) fn collection_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = e.keystroke.key.as_str();
        let mods = e.keystroke.modifiers;
        let site = self.place().site();
        let refresh = key == "f5" || key == "r" && (mods.control || mods.platform);
        if refresh && self.tab == 0 {
            if !e.is_held {
                self.refresh_home();
            }
            return true;
        }
        if let Some(site) = site {
            if refresh {
                self.refresh_page(site);
                return true;
            }
            let turning = mods.alt && !e.is_held;
            if turning && matches!(key, "right" | "pagedown") {
                self.turn_page(site, Move::Next);
                return true;
            }
            if turning && key == "pageup" {
                self.turn_page(site, Move::Previous);
                return true;
            }
        }
        if self.input.focus_handle(cx).is_focused(w) {
            self.hint_key(e, w, cx)
        } else {
            self.shelf_key(e, w, cx)
        }
    }

    pub(super) fn saved_news(&self, name: &str) -> Option<&News> {
        self.sites.news.get(name).filter(|news| news.count > 0)
    }

    fn news_wanted(&self, cx: &App) -> bool {
        (self.place() == Place::Home || self.layer_open(shell::SAVED))
            && !self.lock.locked()
            && cx.active_window().is_some()
    }

    fn next_news(&mut self) -> Option<(String, Site, Search)> {
        let news_at = &self.sites.news_at;
        let item = self
            .lib
            .quick_searches
            .iter()
            .filter(|item| item.filters.scope != SearchScope::Notes && item.query.public_terms())
            .take(NEWS_MOST)
            .find(|item| {
                news_at
                    .get(&item.name)
                    .is_none_or(|at| at.elapsed() >= NEWS_PAUSE)
            })?;
        let site = item.query.source.unwrap_or(Site::Ex);
        let search = Search {
            query: item.query.clone(),
            feed: quick_feed(item.feed),
            filters: item.filters.clone(),
        };
        let name = item.name.clone();
        self.sites.news_at.insert(name.clone(), Instant::now());
        Some((name, site, search.sent(site)))
    }

    pub(super) fn ask_news_again(&mut self) {
        if self.sites.news_task.is_none() {
            self.sites.news_at.clear();
        }
    }

    pub(super) fn refresh_news(&mut self, cx: &mut Context<Self>) {
        if self.sites.news_task.is_some() || !self.news_wanted(cx) {
            return;
        }
        let Some(mut next) = self.next_news() else {
            return;
        };
        self.sites.news_task = Some(cx.spawn(async move |this, c| {
            loop {
                let (name, site, search) = next;
                let rows = c
                    .background_executor()
                    .spawn(async move {
                        net::discover(site, search.feed, &search.query, None, &search.asked(site))
                            .map(|mut page| {
                                sift(&search, &mut page);
                                page.rows
                            })
                    })
                    .await;
                let following = this.update(c, |s, c| {
                    if let Ok(rows) = rows {
                        s.note_news(&name, rows, c);
                    }
                    let following = s.news_wanted(c).then(|| s.next_news()).flatten();
                    if following.is_none() {
                        s.sites.news_task = None;
                    }
                    following
                });
                match following {
                    Ok(Some(search)) => next = search,
                    _ => return,
                }
            }
        }));
    }

    fn note_news(&mut self, name: &str, mut rows: Vec<Gallery>, cx: &mut Context<Self>) {
        rows.retain(|g| !self.lib.blocking.gallery(g));
        let Some(item) = self
            .lib
            .quick_searches
            .iter_mut()
            .find(|item| item.name == name)
        else {
            return;
        };
        if item.seen.is_none() {
            item.seen = newest_id(&rows);
            self.save();
            return;
        }
        let count = unseen(&rows, item.seen);
        rows.retain(|g| unseen(std::slice::from_ref(g), item.seen) == 1);
        self.sites
            .news
            .insert(name.to_owned(), News { count, books: rows });
        cx.notify();
    }

    fn mark_seen(&mut self, site: Site) {
        let Some(name) = self.sites.opened.get(&site).cloned() else {
            return;
        };
        let newest = newest_id(self.catalog.items(site));
        self.sites.news.remove(&name);
        if let Some(item) = self
            .lib
            .quick_searches
            .iter_mut()
            .find(|item| item.name == name)
            && newest > item.seen
        {
            item.seen = newest;
            self.save();
        }
    }
}
