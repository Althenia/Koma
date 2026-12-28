use super::*;
use ButtonKind::*;
use koma_desktop::catalog::{GalleryTag, PageInfo, jump_index, ranked_hints};
use net::{Feed, connection::ReadControl};
use std::{
    cell::Cell,
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
};

#[derive(Default, Clone, Copy, Eq, PartialEq)]
pub(super) enum Tools {
    #[default]
    Closed,
    Sources,
    Categories,
    Saved,
    Feeds,
    View,
    Inspect,
    Jump,
    Tags,
}

pub(super) struct Browse {
    category_button: FocusHandle,
    category_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    category_choices: [FocusHandle; CATEGORIES.len() + 1],
    jump: Entity<input::TextInput>,
    destination: Option<Site>,
    returns: std::collections::BTreeMap<u64, collections::Shelf>,
    slug: Entity<input::TextInput>,
    related: Option<(u64, u64, Gallery)>,
    clear: Option<Vec<Query>>,
    kind: &'static str,
    alphabetical: bool,
    page: u32,
    loading: Option<gpui::Task<()>>,
    directory: Option<net::NhTags>,
    config: Option<net::NhConfig>,
    error: String,
}

impl Browse {
    pub(super) fn new(cx: &mut App) -> Self {
        Self {
            category_button: cx.focus_handle().tab_stop(true),
            category_bounds: Rc::default(),
            category_choices: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            jump: input::create(cx, "Index, page or date"),
            destination: None,
            returns: Default::default(),
            slug: input::create(cx, "Exact tag slug"),
            related: None,
            clear: None,
            kind: "tag",
            alphabetical: false,
            page: 1,
            loading: None,
            directory: None,
            config: None,
            error: String::new(),
        }
    }
}

struct Task {
    control: ReadControl,
    serial: u64,
    request: Request,
    query: Query,
    filter: Advanced,
    feed: Feed,
}
struct HintJob {
    control: ReadControl,
    serial: u64,
    site: Site,
    text: String,
    locale: String,
}
pub(super) struct SearchPool {
    request: Sender<Task>,
    hints: Sender<HintJob>,
    epoch: Arc<AtomicU64>,
    running: HashMap<Site, (Request, ReadControl)>,
    suggestions: HashMap<Site, ReadControl>,
    tags: Option<ReadControl>,
    session: u64,
}
impl SearchPool {
    pub(super) fn new(tx: &Sender<Event>) -> Self {
        let (request, rx) = async_channel::bounded::<Task>(6);
        let (hints, suggestions) = async_channel::bounded::<HintJob>(3);
        let epoch = Arc::new(AtomicU64::new(0));
        for _ in 0..3 {
            let (tx, rx, epoch) = (tx.clone(), rx.clone(), epoch.clone());
            thread::spawn(move || {
                while let Ok(mut job) = rx.recv_blocking() {
                    if job.serial != epoch.load(Ordering::Acquire) {
                        continue;
                    }
                    let (result, count) = match job.control.run(|| {
                        net::discover(
                            job.request.site,
                            job.feed,
                            &job.query,
                            job.request.cursor.as_deref(),
                            &job.filter,
                        )
                    }) {
                        Ok(page) => {
                            let by_date = job.request.site != Site::Nh
                                && matches!(
                                    job.feed,
                                    Feed::Newest | Feed::Watched | Feed::Favorites
                                );
                            let date = job
                                .request
                                .cursor
                                .as_deref()
                                .and_then(|v| v.strip_prefix("seek:"))
                                .map(str::to_owned);
                            let rank = if matches!(
                                job.feed,
                                Feed::RankDay | Feed::RankMonth | Feed::RankYear | Feed::RankAll
                            ) {
                                job.request
                                    .cursor
                                    .as_deref()
                                    .unwrap_or("0")
                                    .parse::<u32>()
                                    .ok()
                                    .and_then(|n| n.checked_add(1))
                            } else {
                                None
                            };
                            let gallery_tags = page
                                .gallery_tags
                                .into_iter()
                                .map(|(url, tags)| {
                                    let entries = tags
                                        .into_iter()
                                        .map(|(id, entry)| match entry {
                                            Some(entry) => GalleryTag {
                                                id,
                                                tag: Some(entry.tag),
                                                slug: entry.slug,
                                                aliases: entry.aliases,
                                            },
                                            None => GalleryTag {
                                                id,
                                                tag: None,
                                                slug: String::new(),
                                                aliases: vec![],
                                            },
                                        })
                                        .collect();
                                    (url, entries)
                                })
                                .collect();
                            job.request.page = Some(Box::new(PageInfo {
                                numbered: page.numbered,
                                range: page.range,
                                ranks: page.ranks,
                                rank,
                                by_date,
                                date,
                                gallery_tags,
                                announcement: page.announcement,
                            }));
                            (Ok((page.rows, page.next)), page.count)
                        }
                        Err(e) => (Err(e.to_string()), None),
                    };
                    if job.serial != epoch.load(Ordering::Acquire) || job.control.canceled() {
                        continue;
                    }
                    if tx
                        .send_blocking(Event::Results(job.request, result, count))
                        .is_err()
                    {
                        break;
                    }
                }
            });
        }
        for _ in 0..2 {
            let (tx, rx, epoch) = (tx.clone(), suggestions.clone(), epoch.clone());
            thread::spawn(move || {
                while let Ok(hint) = rx.recv_blocking() {
                    if hint.serial != epoch.load(Ordering::Acquire) {
                        continue;
                    }
                    if let Ok(tags) = hint.control.run(|| {
                        if hint.site == Site::Nh {
                            net::nh_config()?;
                        }
                        net::suggest_localized(hint.site, &hint.text, &hint.locale)
                    }) && !hint.control.canceled()
                        && hint.serial == epoch.load(Ordering::Acquire)
                        && tx
                            .send_blocking(Event::Hints(hint.serial, hint.site, tags))
                            .is_err()
                    {
                        break;
                    }
                }
            });
        }
        Self {
            request,
            hints,
            epoch,
            running: HashMap::new(),
            suggestions: HashMap::new(),
            tags: None,
            session: 0,
        }
    }
    pub(super) fn serial(&self) -> u64 {
        self.epoch.load(Ordering::Acquire)
    }
    pub(super) fn session(&self) -> u64 {
        self.session
    }
    pub(super) fn clear(&mut self) {
        self.session += 1;
        self.next();
    }
    fn next(&mut self) {
        self.epoch.fetch_add(1, Ordering::AcqRel);
        for (_, (_, read)) in self.running.drain() {
            read.cancel();
        }
        for (_, read) in self.suggestions.drain() {
            read.cancel();
        }
        self.stop_tags();
    }
    fn stop_tags(&mut self) {
        if let Some(read) = self.tags.take() {
            read.cancel();
        }
    }
    fn stop(&mut self, site: Site) -> Option<Request> {
        let (job, read) = self.running.remove(&site)?;
        read.cancel();
        Some(job)
    }
}
impl Drop for SearchPool {
    fn drop(&mut self) {
        self.next();
    }
}

fn feed_label(feed: Feed) -> &'static str {
    match feed {
        Feed::Newest => "Newest",
        Feed::Popular => "Popular",
        Feed::Watched => "Watched",
        Feed::Favorites => "Provider favorites",
        Feed::RankDay => "Day",
        Feed::RankMonth => "Month",
        Feed::RankYear => "Year",
        Feed::RankAll => "All time",
        Feed::Random => "Random",
        Feed::Related(_) => "Related",
        Feed::Tagged(_) => "With this tag",
    }
}

impl Desk {
    pub(super) fn init_vocabulary(&mut self) {
        if let Some(key) = self.catalog.take_arrival() {
            let previous = std::mem::take(&mut self.shelves[1]);
            self.shelves[1].reset();
            let returns = &mut self.advanced.browse.returns;
            returns.insert(key, previous);
            if returns.len() > 12 {
                returns.pop_first();
            }
        }
        self.vocabulary = [
            "full color",
            "story arc",
            "webtoon",
            "rough translation",
            "multi-work series",
        ]
        .into_iter()
        .map(|t| Tag::new("tag", t))
        .chain(
            ["english", "japanese", "chinese", "spanish"]
                .into_iter()
                .map(|t| Tag::new("language", t)),
        )
        .collect();
    }
    pub(super) fn query_changed(&mut self) {
        if self.tab == 1 {
            self.catalog.reset();
        }
        self.invalidate_search();
    }
    fn invalidate_search(&mut self) {
        self.hint = None;
        self.hint_open = false;
        self.suggestion_tags.clear();
        self.status.clear();
        self.shelves[self.tab].reset();
        if self.tab == 1 {
            self.search_pool.next();
            self.advanced.browse.loading = None;
        }
    }
    pub(super) fn request_hints(&self, cx: &Context<Self>) {
        if self.tab != 1
            || self.advanced.private()
            || !self.query.public_terms()
            || self.input.read(cx).composing()
            || self.query.text.trim().chars().count() < 2
            || self.query.text.len() > 120
            || self.query.text.contains(['/', '\\', '@'])
        {
            return;
        }
        let serial = self.search_pool.serial();
        let timer = cx.background_executor().timer(Duration::from_millis(210));
        cx.spawn(async move |this, c| {
            timer.await;
            let _ = this.update(c, |s, _| {
                if s.tab != 1
                    || s.active.is_some()
                    || !s.hint_open
                    || s.advanced.private()
                    || s.search_pool.serial() != serial
                    || s.lock.locked()
                {
                    return;
                }
                for site in Site::ALL {
                    if s.query.source.is_none_or(|only| only == site) {
                        let control = ReadControl::default();
                        if let Some(old) = s.search_pool.suggestions.insert(site, control.clone()) {
                            old.cancel();
                        }
                        let _ = s.search_pool.hints.force_send(HintJob {
                            control,
                            serial,
                            site,
                            locale: s.lib.locale.clone(),
                            text: s.query.text.trim().to_owned(),
                        });
                    }
                }
            });
        })
        .detach();
    }
    pub(super) fn restore_query(&mut self, q: Query, w: &mut Window, cx: &mut Context<Self>) {
        if self.tab == 1 && !q.public_terms() {
            self.status = "Local searches stay in Library.".into();
            return;
        }
        self.query = q;
        self.input
            .update(cx, |input, c| input.set(&self.query.text, w, c));
        self.query_changed();
        self.search_tools = Tools::Closed;
    }
    fn reset_search(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.tab == 1 {
            self.reset_advanced(w, cx);
            self.feed = Feed::Newest;
        }
        self.restore_query(Query::default(), w, cx);
        self.input.focus_handle(cx).focus(w, cx);
    }
    fn suggestions(&self) -> Vec<(Option<Site>, Tag)> {
        if self.query.text.is_empty() {
            return vec![];
        }
        if self.tab != 1 {
            let tags = self
                .lib
                .entries
                .iter()
                .filter(|g| {
                    self.query.source.is_none_or(|site| site == g.site)
                        && !self.lib.blocking.gallery(g)
                })
                .flat_map(|g| g.tags.iter().cloned())
                .take(16384)
                .collect::<Vec<_>>();
            return rank_suggestions(&tags, &self.query, 8)
                .into_iter()
                .map(|t| (None, t))
                .collect();
        }
        if self.advanced.private() || !self.query.public_terms() {
            return vec![];
        }
        ranked_hints(
            &self.query,
            &self.suggestion_tags,
            &self.vocabulary,
            &self.advanced_suggestions(),
            self.lib.chinese_first,
        )
    }
    fn choose_tag(
        &mut self,
        source: Option<Site>,
        t: Tag,
        exclude: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.switch_search_source(source.or(self.query.source), w, cx);
        let mut q = self.query.clone();
        q.add(t, exclude || q.text.trim_start().starts_with('-'));
        q.text.clear();
        self.restore_query(q, w, cx);
        self.input.focus_handle(cx).focus(w, cx);
    }
    fn cancel_source(&mut self, site: Site) {
        if let Some(job) = self.search_pool.stop(site)
            && self
                .catalog
                .finish(job, Err("Canceled. Retry when ready.".into()))
        {
            self.shelves[1].dirty = true;
        }
    }
    pub(super) fn cancel_discovery(&mut self) {
        for site in Site::ALL {
            self.cancel_source(site);
        }
        self.search_pool.next();
        self.advanced.browse.loading = None;
        self.hint_open = false;
        self.hint = None;
        self.suggestion_tags.clear();
    }
    pub(super) fn send_request(&mut self, request: Request) {
        let control = ReadControl::default();
        self.search_pool.stop(request.site);
        self.search_pool
            .running
            .insert(request.site, (request.clone(), control.clone()));
        let job = Task {
            control,
            serial: self.search_pool.serial(),
            request: request.clone(),
            query: self.query.clone(),
            filter: self.advanced.filters.clone(),
            feed: self.feed,
        };
        match self.search_pool.request.force_send(job) {
            Ok(Some(old)) => {
                old.control.cancel();
                self.catalog
                    .finish(old.request, Err("Search queue full. Retry.".into()));
            }
            Ok(None) => {}
            Err(_) => {
                self.search_pool.stop(request.site);
                self.catalog
                    .finish(request, Err("Search workers are unavailable.".into()));
            }
        }
    }
    pub(super) fn submit_applied(&mut self) {
        self.submit(false, true);
    }
    fn submit(&mut self, browse: bool, applied: bool) {
        if self.advanced.private()
            && (!applied || self.advanced.filters.scope != SearchScope::Notes)
        {
            self.status = "Choose Apply and search to restrict this query to your notes.".into();
            return;
        }
        if !self.query.public_terms() {
            self.status = "Local and private terms cannot be sent to Discover.".into();
            return;
        }
        if self.tab != 1 {
            return;
        }
        if !browse && self.query.is_empty() && self.advanced.filters == Advanced::default() {
            self.status = "Enter a title, choose a tag or browse a feed.".into();
            return;
        }
        if (!self.query.is_empty() || self.advanced.filters.excluded != 0)
            && !matches!(self.feed, Feed::Newest | Feed::Favorites | Feed::Watched)
        {
            self.feed = Feed::Newest;
        }
        if self.feed == Feed::Watched
            && !self.advanced.private()
            && matches!(self.query.source, Some(Site::Eh | Site::Ex))
        {
            self.lib.discovery.watched = Some((self.query.clone(), self.advanced.filters.clone()));
            self.save();
        }
        if self.feed == Feed::Newest
            && !self.advanced.private()
            && !self.query.is_empty()
            && self.advanced.filters == Advanced::default()
        {
            self.lib.record_query(&self.query);
            self.save();
        }
        self.query_changed();
        self.search_tools = Tools::Closed;
        for request in self.catalog.begin(&self.query) {
            self.send_request(request);
        }
    }
    pub(super) fn search(&mut self) {
        self.submit(false, false);
    }
    pub(super) fn browse(&mut self, feed: Feed, w: &mut Window, cx: &mut Context<Self>) {
        let source = match feed {
            Feed::RankDay | Feed::RankMonth | Feed::RankYear | Feed::RankAll => Some(Site::Eh),
            Feed::Random | Feed::Related(_) | Feed::Tagged(_) => Some(Site::Nh),
            Feed::Watched if self.query.source.is_none_or(|s| s == Site::Nh) => Some(Site::Eh),
            _ => self.query.source,
        };
        self.reset_advanced(w, cx);
        self.feed = feed;
        let mut q = Query {
            source,
            ..Default::default()
        };
        if feed == Feed::Watched
            && let Some((saved, filters)) = self.lib.discovery.watched.clone()
            && saved.source == source
            && saved.public_terms()
            && filters.scope != SearchScope::Notes
        {
            q = saved;
            self.advanced.filters = filters.clone();
            self.advanced.set_draft(filters, w, cx);
        }
        self.restore_query(q, w, cx);
        self.submit(true, false);
    }
    pub(super) fn follow_tag(&mut self, t: Tag, w: &mut Window, cx: &mut Context<Self>) {
        if !t.public_tag() {
            self.navigate(2);
            let mut q = Query::default();
            q.add(t, false);
            self.restore_query(q, w, cx);
            return;
        }
        let source = self.active.as_ref().map(|g| g.site);
        let inherit = if self.tab == 1 && !self.advanced.private() {
            self.lib.discovery.inherit
        } else {
            Inherit::None
        };
        let feed =
            if inherit != Inherit::None && matches!(self.feed, Feed::Watched | Feed::Favorites) {
                self.feed
            } else {
                Feed::Newest
            };
        let (q, filters) = if let Some(site) = source {
            inherit.follow(&self.query, &self.advanced.filters, site, t)
        } else {
            let mut q = Query::default();
            q.add(t, false);
            (q, Advanced::default())
        };
        self.navigate(1);
        self.reset_advanced(w, cx);
        self.feed = feed;
        self.advanced.filters = filters.clone();
        self.advanced.set_draft(filters, w, cx);
        self.restore_query(q, w, cx);
        self.search();
    }
    pub(super) fn follow_related(
        &mut self,
        g: Gallery,
        id: u64,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.navigate(1);
        self.browse(Feed::Related(id), w, cx);
        self.advanced.browse.related = Some((self.search_pool.session(), id, g));
    }
    fn refresh_feed(&mut self) {
        if Site::ALL
            .into_iter()
            .any(|site| self.catalog.state(site).is_some())
        {
            self.submit(true, false);
        } else {
            self.search();
        }
    }
    pub(super) fn collection_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = e.keystroke.key.as_str();
        if self.tab == 1
            && self.search_tools == Tools::Categories
            && e.keystroke.modifiers == Modifiers::default()
        {
            let choices = &self.advanced.browse.category_choices;
            if let Some(i) = choices.iter().position(|h| h.is_focused(w)) {
                let last = choices.len() - 1;
                let columns = self.category_columns();
                let next = match key {
                    "home" => 0,
                    "end" => last,
                    "left" => i.saturating_sub(1),
                    "right" => (i + 1).min(last),
                    "up" => i.saturating_sub(columns),
                    "down" => (i + columns).min(last),
                    _ => return false,
                };
                choices[next].focus(w, cx);
                return true;
            }
        }
        if self.tab == 1 && (key == "f5" || key == "r" && e.keystroke.modifiers.control) {
            self.refresh_feed();
            return true;
        }
        if self.tab == 1
            && key == "enter"
            && self.search_tools == Tools::Jump
            && self.advanced.browse.jump.focus_handle(cx).is_focused(w)
        {
            self.go_index(w, cx);
            return true;
        }
        if self.tab == 1
            && key == "enter"
            && self.search_tools == Tools::Tags
            && self.advanced.browse.slug.focus_handle(cx).is_focused(w)
        {
            self.resolve_slug(cx);
            return true;
        }
        if !self.input.focus_handle(cx).is_focused(w) {
            return self.shelf_key(e, w, cx);
        }
        if self.input.read(cx).composing() {
            return false;
        }
        match key {
            "backspace" if self.query.text.is_empty() && !self.query.chips.is_empty() => {
                self.query.chips.pop();
                self.query_changed();
            }
            "up" | "down" => {
                let count = self.suggestions().len();
                if count == 0 {
                    return false;
                }
                self.hint_open = true;
                self.hint = Some(if key == "down" {
                    self.hint.map_or(0, |i| (i + 1) % count)
                } else {
                    self.hint.map_or(count - 1, |i| (i + count - 1) % count)
                });
            }
            "enter" => {
                if let Some(i) = self.hint
                    && self.hint_open
                    && let Some((source, t)) = self.suggestions().get(i)
                {
                    self.choose_tag(*source, t.clone(), e.keystroke.modifiers.shift, w, cx);
                } else if self.tab == 1 {
                    self.search();
                } else {
                    self.hint_open = false;
                    self.focus.focus(w, cx);
                }
            }
            _ => return false,
        }
        true
    }
    fn tool(&mut self, t: Tools) {
        if self.search_tools == Tools::Tags {
            self.search_pool.stop_tags();
            self.advanced.browse.loading = None;
        }
        self.hint_open = false;
        self.hint = None;
        self.advanced.browse.clear = None;
        self.search_tools = if self.search_tools == t {
            Tools::Closed
        } else {
            t
        };
    }
    fn search_width(&self) -> f32 {
        self.available
            - if self.lib.shelf_options.return_top {
                36.
            } else {
                0.
            }
    }
    pub(super) fn compact_search(&self) -> bool {
        self.tab == 1 && self.search_width() < 760.
    }
    pub(super) fn set_categories(
        &mut self,
        expanded: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if (self.search_tools == Tools::Categories) == expanded
            || self.tab != 1
            || self.active.is_some()
            || self.lock.locked()
            || self.palette
        {
            return;
        }
        self.tool(Tools::Categories);
        let browse = &self.advanced.browse;
        if expanded {
            browse.category_choices[0].focus(w, cx);
        } else {
            browse.category_button.focus(w, cx);
        }
        cx.notify();
    }
    fn category_columns(&self) -> usize {
        if self.viewport.1 < 480. { 3 } else { 2 }
    }
    fn category_picker(&self, cx: &Context<Self>) -> Stateful<Div> {
        let t = self.theme();
        let open = self.search_tools == Tools::Categories;
        let filters = &self.advanced.filters;
        let mut names = CATEGORIES
            .into_iter()
            .filter(|(_, bit)| filters.category_selected(*bit));
        let first = names.next();
        let count = usize::from(first.is_some()) + names.count();
        let name = self.tr("Category");
        let value = match first {
            None => self.tr("All").to_owned(),
            Some((label, _)) if count == 1 => label.to_owned(),
            Some(_) => format!("{}: {count}", self.tr("Selected")),
        };
        let summary = match count {
            1 if self.compact_search() => value.clone(),
            0 | 1 => format!("{name} · {value}"),
            _ => format!("{name} · {count}"),
        };
        let ink = if open || count > 0 { t.info } else { t.ink };
        let mut picker = self.labeled_trigger(
            "pick-category",
            format!("{name} · {value}"),
            !open,
            cx,
            |s, w, c| {
                s.set_categories(s.search_tools != Tools::Categories, w, c);
            },
        );
        for (action, expanded) in [
            (AccessibleAction::Expand, true),
            (AccessibleAction::Collapse, false),
        ] {
            let view = cx.weak_entity();
            picker = picker.on_a11y_action(action, move |_, w, c| {
                let _ = view.update(c, |s, c| s.set_categories(expanded, w, c));
            });
        }
        picker
            .track_focus(&self.advanced.browse.category_button)
            .aria_expanded(open)
            .flex()
            .items_center()
            .gap_1()
            .h(px(32.))
            .px_2()
            .min_w_0()
            .w_full()
            .justify_between()
            .rounded(px(4.))
            .text_color(rgb(ink))
            .bg(rgb(if open || count > 0 {
                t.selection
            } else {
                t.surface_2
            }))
            .hover(move |d| d.bg(rgb(t.selection)))
            .active(move |d| d.border_color(rgb(t.info)))
            .child(div().min_w_0().truncate().child(summary))
            .child(if open { Icon::Up } else { Icon::Down }.draw(16., ink))
    }
    fn category_choice(&self, i: usize, cx: &Context<Self>) -> Stateful<Div> {
        let t = self.theme();
        let (label, bit) = if i == 0 {
            (self.tr("All"), None)
        } else {
            let (name, bit) = CATEGORIES[i - 1];
            (name, Some(bit))
        };
        let filters = &self.advanced.filters;
        let on = bit.map_or(filters.excluded == 0, |b| filters.category_selected(b));
        let name = if on {
            format!("{label} · {}", self.tr("Selected"))
        } else {
            label.to_owned()
        };
        let id = bit.map_or_else(|| "category-all".to_owned(), |b| format!("category-{b}"));
        self.labeled_trigger(id, name, false, cx, move |s, w, c| {
            if s.tab != 1 || s.search_tools != Tools::Categories {
                return;
            }
            if s.select_category(bit) {
                s.invalidate_search();
            }
            s.advanced.browse.category_choices[i].focus(w, c);
        })
        .track_focus(&self.advanced.browse.category_choices[i])
        .aria_toggled(on.into())
        .flex()
        .items_center()
        .min_w_0()
        .flex_1()
        .h(px(32.))
        .px_2()
        .gap_1()
        .rounded(px(4.))
        .when(on, |d| {
            d.bg(rgb(t.selection))
                .text_color(rgb(t.info))
                .font_weight(FontWeight::SEMIBOLD)
        })
        .hover(move |d| d.bg(rgb(t.surface_2)))
        .active(move |d| d.border_color(rgb(t.info)))
        .child(
            div()
                .size(px(16.))
                .flex_shrink_0()
                .when(on, |d| d.child(Icon::Check.draw(16., t.info))),
        )
        .child(div().truncate().child(label))
    }
    pub(super) fn search_icons(&self, mut search: Div, cx: &Context<Self>) -> Div {
        if self.tab == 1 {
            search = search
                .child(self.icon_button(
                    cx,
                    "saved-list",
                    Icon::Bookmark,
                    "Saved searches and history",
                    |s, _, _| s.tool(Tools::Saved),
                ))
                .child(self.icon_button(
                    cx,
                    "feed-list",
                    Icon::Discover,
                    "Browse feeds and rankings",
                    |s, _, _| s.tool(Tools::Feeds),
                ));
        }
        search.child(self.icon_button(
            cx,
            "view-options",
            shell::layout_icon(self.lib.view_mode(self.tab)),
            "Layout, density and ordering",
            |s, _, _| s.tool(Tools::View),
        ))
    }
    pub(super) fn toolbar(&self, cx: &Context<Self>) -> AnyElement {
        let remote = self.tab == 1;
        let width = self.search_width();
        let narrow = width < 760.;
        let mut search = row()
            .w_full()
            .flex_shrink_0()
            .gap(px(if narrow { 4. } else { 8. }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .when(remote, |d| d.max_w(px(480.)))
                    .when(remote && width >= 1080., |d| d.flex_none().w(px(480.)))
                    .child(self.input.clone()),
            );
        if remote {
            let bounds = self.advanced.browse.category_bounds.clone();
            search = search.child(
                div()
                    .w(px(if narrow { 156. } else { 200. }))
                    .flex_shrink_0()
                    .on_children_prepainted(move |items, _, _| bounds.set(items.first().copied()))
                    .child(self.category_picker(cx)),
            );
            if narrow {
                let t = self.theme();
                search = search.child(
                    self.trigger("search-now", "Search", cx, |s, _, _| s.search())
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(px(32.))
                        .flex_shrink_0()
                        .rounded(px(4.))
                        .bg(rgb(t.primary))
                        .hover(move |d| d.bg(rgb(t.primary_hover)))
                        .active(move |d| d.border_color(rgb(t.on_primary)))
                        .child(Icon::Search.draw(16., t.on_primary)),
                );
            } else {
                search =
                    search.child(
                        self.button(cx, "search-now", Primary, "Search", |s, _, _| s.search()),
                    );
            }
        }
        let scope = self.query.source.map_or(
            if remote && narrow {
                "All"
            } else {
                "All sources"
            },
            Site::name,
        );
        search = search.child(self.button(
            cx,
            "pick-site",
            if self.query.source.is_some() || self.search_tools == Tools::Sources {
                Selected
            } else {
                Secondary
            },
            scope,
            |s, _, _| s.tool(Tools::Sources),
        ));
        if remote && width >= 1080. {
            search = search.child(div().flex_1());
        }
        if !self.compact_search() {
            search = self.search_icons(search, cx);
        }
        search = search.child(self.icon_button(
            cx,
            "reset",
            Icon::Close,
            "Clear filters and results",
            Self::reset_search,
        ));
        let mut out = column().gap_1().flex_shrink_0().child(search);
        if !self.query.chips.is_empty() {
            let mut chips = row().id("search-terms").w_full().overflow_x_scroll();
            for (i, (tag, excluded)) in self.query.chips.iter().enumerate() {
                let text = format!(
                    "{} {}:{}",
                    if *excluded { "−" } else { "+" },
                    tag.kind,
                    self.tag_label(tag)
                );
                let id = format!("{}:{}", tag.kind, tag.name);
                chips = chips.child(
                    row()
                        .gap_0()
                        .flex_shrink_0()
                        .child(self.button(
                            cx,
                            format!("invert-{id}"),
                            if *excluded { Danger } else { Selected },
                            text,
                            move |s, _, _| {
                                if let Some((_, neg)) = s.query.chips.get_mut(i) {
                                    *neg = !*neg;
                                    s.query_changed();
                                }
                            },
                        ))
                        .child(self.icon_button(
                            cx,
                            format!("remove-{id}"),
                            Icon::Close,
                            format!("Remove {}", tag.name),
                            move |s, _, _| {
                                if i < s.query.chips.len() {
                                    s.query.chips.remove(i);
                                    s.query_changed();
                                }
                            },
                        )),
                );
            }
            out = out.child(chips);
        }
        out.into_any_element()
    }
    pub(super) fn tool_panel(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let t = self.theme();
        let mut list = column().gap_1();
        if self.hint_open && !self.query.text.is_empty() {
            let tags = self.suggestions();
            if tags.is_empty() {
                return None;
            }
            let visible = ((self.viewport.1 - 205.) / 36.).floor().clamp(2., 8.) as usize;
            let skip = self.hint.unwrap_or_default().saturating_sub(visible - 1);
            for (index, (source, tag)) in tags.into_iter().enumerate().skip(skip).take(visible) {
                let exclude = tag.clone();
                let key = format!("{source:?}:{}:{}", tag.kind, tag.name);
                list = list.child(
                    row()
                        .child(div().flex_1().min_w_0().child(self.button(
                            cx,
                            format!("include-{key}"),
                            if self.hint == Some(index) {
                                Selected
                            } else {
                                Quiet
                            },
                            format!(
                                "{}  {}:{}{}",
                                if self.query.text.trim_start().starts_with('-') {
                                    "−"
                                } else {
                                    "+"
                                },
                                tag.kind,
                                if source == Some(Site::Nh) {
                                    tag.name.clone()
                                } else {
                                    self.tag_label(&tag)
                                },
                                source.map_or(String::new(), |s| format!(" · {}", s.name()))
                            ),
                            move |s, w, c| s.choose_tag(source, tag.clone(), false, w, c),
                        )))
                        .child(self.icon_button(
                            cx,
                            format!("exclude-{key}"),
                            Icon::Minus,
                            format!("Exclude {key} · Shift+Enter"),
                            move |s, w, c| s.choose_tag(source, exclude.clone(), true, w, c),
                        )),
                );
            }
        } else {
            match self.search_tools {
                Tools::Closed => return None,
                Tools::Categories => {
                    list = list.gap_0();
                    let columns = self.category_columns();
                    for first in (0..=CATEGORIES.len()).step_by(columns) {
                        let mut choices = row().gap_1().flex_shrink_0();
                        for i in first..first + columns {
                            choices = if i <= CATEGORIES.len() {
                                choices.child(self.category_choice(i, cx))
                            } else {
                                choices.child(div().flex_1())
                            };
                        }
                        list = list.child(choices);
                    }
                }
                Tools::Sources => {
                    let mut sites = row().flex_wrap();
                    for site in [
                        None,
                        Some(Site::Eh),
                        Some(Site::Ex),
                        Some(Site::Nh),
                        Some(Site::Local),
                    ] {
                        if self.tab == 1 && site == Some(Site::Local) {
                            continue;
                        }
                        sites = sites.child(self.button(
                            cx,
                            format!("scope-{site:?}"),
                            if self.query.source == site {
                                Selected
                            } else {
                                Quiet
                            },
                            site.map_or("All sources", Site::name),
                            move |s, w, c| {
                                s.switch_search_source(site, w, c);
                                s.query_changed();
                                s.search_tools = Tools::Closed;
                                if s.tab == 1 && !s.query.is_empty() {
                                    s.search();
                                }
                                s.input.focus_handle(c).focus(w, c);
                            },
                        ));
                    }
                    list = list.child(sites);
                }
                Tools::View => list = list.child(self.view_options(cx)),
                Tools::Jump => list = list.child(self.jump_panel(cx)),
                Tools::Tags => list = list.child(self.tag_panel(cx)),
                Tools::Feeds => list = list.child(self.feeds(cx)),
                Tools::Saved => list = list.child(self.saved_panel(cx)),
                Tools::Inspect => {
                    for site in Site::ALL
                        .into_iter()
                        .filter(|site| self.query.source.is_none_or(|s| s == *site))
                    {
                        let label = if self.advanced.private() {
                            "Private notes hidden".into()
                        } else {
                            net::advanced::compile(
                                site,
                                self.feed,
                                &self.query,
                                &self.advanced.filters,
                            )
                            .map(|r| {
                                format!(
                                    "{}  {}",
                                    r.query.compile(site),
                                    r.params
                                        .iter()
                                        .map(|(k, v)| format!("{k}={v}"))
                                        .collect::<Vec<_>>()
                                        .join(" · ")
                                )
                            })
                            .unwrap_or_else(|e| e.to_string())
                        };
                        list = list.child(title(site.name())).child(meta(label, t));
                    }
                }
            }
        }
        let top = 40. + if self.query.chips.is_empty() { 0. } else { 36. };
        let categories = self.search_tools == Tools::Categories;
        let width = if categories {
            self.available.min(if self.category_columns() == 3 {
                456.
            } else {
                368.
            })
        } else {
            self.available
        };
        let left = (self.available - width).min(488.);
        let room = self.viewport.1 - self.top() - top;
        Some(
            div()
                .absolute()
                .top(px(top))
                .left(px(left))
                .w(px(width))
                .max_h(px((room - 22.).max(82.)))
                .when(categories, |d| {
                    d.on_mouse_down_out(cx.listener(|s, e: &MouseDownEvent, w, c| {
                        let browse = &s.advanced.browse;
                        if s.search_tools == Tools::Categories
                            && !browse
                                .category_bounds
                                .get()
                                .is_some_and(|bounds| bounds.contains(&e.position))
                        {
                            if browse.category_choices.iter().any(|h| h.is_focused(w)) {
                                browse.category_button.focus(w, c);
                            }
                            s.search_tools = Tools::Closed;
                            c.notify();
                        }
                    }))
                })
                .occlude()
                .bg(rgb(t.surface_1))
                .rounded(px(6.))
                .border_1()
                .border_color(rgb(t.rule))
                .p_2()
                .flex()
                .child(
                    list.id("search-panel")
                        .flex_1()
                        .overflow_y_scroll()
                        .max_h(px((room - 42.).max(66.))),
                )
                .child(self.icon_button(
                    cx,
                    "close-tools",
                    Icon::Close,
                    "Dismiss · Esc",
                    |s, w, c| {
                        s.hint_open = false;
                        if s.search_tools == Tools::Categories {
                            s.set_categories(false, w, c);
                        } else {
                            s.search_tools = Tools::Closed;
                            s.input.focus_handle(c).focus(w, c);
                        }
                    },
                ))
                .into_any_element(),
        )
    }
    pub(super) fn saved_panel(&self, cx: &Context<Self>) -> AnyElement {
        let t = self.theme();
        let mut top = row().flex_wrap().child(heading("Saved searches", 18.));
        if (!self.query.is_empty() || self.advanced.filters != Advanced::default())
            && self.query.public_terms()
            && !self.advanced.private()
        {
            if self.advanced.filters == Advanced::default() && self.feed == Feed::Newest {
                top = top.child(self.button(
                    cx,
                    "save-query",
                    Secondary,
                    "Save search",
                    |s, _, _| {
                        if s.lib.searches.contains(&s.query) {
                            s.status = "Already saved.".into();
                        } else {
                            s.lib.searches.push(s.query.clone());
                            s.save();
                            s.status = "Search saved.".into();
                        }
                    },
                ));
            } else {
                top = top.child(meta("Save advanced filters as a quick search.", t));
            }
            top = top.child(
                self.button(cx, "inspect-query", Quiet, "Inspect query", |s, _, _| {
                    s.tool(Tools::Inspect)
                }),
            );
        }
        let mut out = column().gap_1().child(top);
        if self.lib.discovery.translate_history && !self.advanced.translation_ready() {
            out = out.child(meta(
                "Load translations under Advanced → Translations to see Chinese tags.",
                t,
            ));
        }
        for history in [false, true] {
            let rows = if history {
                &self.lib.search_history
            } else {
                &self.lib.searches
            };
            if history {
                let prefs = &self.lib.discovery;
                let mut tools = row()
                    .flex_wrap()
                    .child(heading("Recent searches", 18.))
                    .child(self.button(
                        cx,
                        "toggle-history",
                        Quiet,
                        if prefs.hide_history { "Show" } else { "Hide" },
                        |s, _, _| {
                            s.lib.discovery.hide_history = !s.lib.discovery.hide_history;
                            s.advanced.browse.clear = None;
                            s.save();
                        },
                    ));
                if !rows.is_empty() {
                    let armed = self.advanced.browse.clear.as_ref() == Some(rows);
                    tools = tools.child(self.button(
                        cx,
                        "translate-history",
                        if prefs.translate_history {
                            Selected
                        } else {
                            Quiet
                        },
                        "Chinese tags",
                        |s, _, c| {
                            s.lib.discovery.translate_history = !s.lib.discovery.translate_history;
                            if s.lib.discovery.translate_history {
                                s.load_translations(false, c);
                            }
                            s.save();
                        },
                    ));
                    tools = tools.child(self.button(
                        cx,
                        "clear-history",
                        if armed { Danger } else { Quiet },
                        if armed {
                            "Delete all recent searches"
                        } else {
                            "Clear history"
                        },
                        |s, _, _| {
                            if s.advanced.browse.clear.take().as_ref()
                                == Some(&s.lib.search_history)
                            {
                                s.lib.clear_recent_searches();
                                s.save();
                            } else {
                                s.advanced.browse.clear = Some(s.lib.search_history.clone());
                            }
                        },
                    ));
                    if armed {
                        tools = tools.child(self.button(
                            cx,
                            "keep-history",
                            Quiet,
                            "Cancel",
                            |s, _, _| s.advanced.browse.clear = None,
                        ));
                    }
                }
                out = out.child(tools.mt_2());
                if prefs.hide_history {
                    continue;
                }
            }
            if rows.is_empty() {
                out = out.child(meta(
                    if history {
                        "No recent searches."
                    } else {
                        "Enter a query and choose Save search."
                    },
                    t,
                ));
            }
            for (i, q) in rows.iter().enumerate() {
                let query = q.clone();
                let target = q.clone();
                out = out.child(
                    row()
                        .child(div().flex_1().min_w_0().child(self.button(
                            cx,
                            format!("restore-{history}-{i}"),
                            Quiet,
                            if history {
                                self.history_label(q)
                            } else {
                                q.label()
                            },
                            move |s, w, c| {
                                if !query.public_terms() {
                                    s.status = "Private terms stay in Library.".into();
                                    return;
                                }
                                s.reset_advanced(w, c);
                                s.feed = Feed::Newest;
                                s.restore_query(query.clone(), w, c);
                                s.search();
                            },
                        )))
                        .child(self.icon_button(
                            cx,
                            format!("delete-{history}-{i}"),
                            Icon::Trash,
                            format!("Forget {}", q.label()),
                            move |s, _, _| {
                                let rows = if history {
                                    &mut s.lib.search_history
                                } else {
                                    &mut s.lib.searches
                                };
                                if rows.get(i) == Some(&target) {
                                    rows.remove(i);
                                    s.save();
                                }
                            },
                        )),
                );
            }
        }
        out.into_any_element()
    }
    fn feed_link(
        &self,
        cx: &Context<Self>,
        id: impl Into<SharedString>,
        label: &'static str,
        open: impl Fn(&mut Desk, &mut Window, &mut Context<Desk>) + 'static,
    ) -> Stateful<Div> {
        let t = self.theme();
        self.trigger(id, label, cx, open)
            .flex()
            .flex_shrink_0()
            .items_center()
            .h(px(32.))
            .px(px(8.))
            .rounded(px(4.))
            .text_color(rgb(t.info))
            .hover(move |d| d.bg(rgb(t.surface_2)))
            .active(move |d| d.bg(rgb(t.selection)))
            .child(self.tr(label))
    }
    pub(super) fn feeds(&self, cx: &Context<Self>) -> AnyElement {
        let t = self.theme();
        let compact = self.available < 700.;
        let mut out = column().w_full().flex_shrink_0();
        for (group, items) in [
            (
                "Browse",
                &[Feed::Newest, Feed::Popular, Feed::Watched, Feed::Favorites][..],
            ),
            (
                "E-Hentai rankings",
                &[
                    Feed::RankDay,
                    Feed::RankMonth,
                    Feed::RankYear,
                    Feed::RankAll,
                ][..],
            ),
            ("nhentai", &[Feed::Random][..]),
        ] {
            let mut links = row().min_w_0().flex_1().flex_wrap().gap_0();
            if items.contains(&Feed::Newest) && !self.advanced.private() {
                links = links.child(self.feed_link(
                    cx,
                    "browse-general",
                    "General · keep filters",
                    |s, _, _| {
                        s.feed = Feed::Newest;
                        s.submit(true, false);
                    },
                ));
            }
            for &feed in items {
                links = links.child(self.feed_link(
                    cx,
                    format!("browse-{feed:?}"),
                    feed_label(feed),
                    move |s, w, c| s.browse(feed, w, c),
                ));
            }
            if items.contains(&Feed::Random) {
                links =
                    links.child(
                        self.feed_link(cx, "nh-directory", "Tag directory", |s, _, c| {
                            s.tool(Tools::Tags);
                            s.load_tags(None, c);
                        }),
                    );
            }
            let label = title(group)
                .text_size(px(13.))
                .w(px(if compact { 128. } else { 156. }))
                .flex_shrink_0()
                .pt(px(6.));
            out = out.child(
                row()
                    .w_full()
                    .items_start()
                    .flex_shrink_0()
                    .when(!compact, |d| d.py_1())
                    .border_b_1()
                    .border_color(rgb(t.surface_2))
                    .child(label)
                    .child(links),
            );
        }
        out.into_any_element()
    }
    pub(super) fn source_status(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let t = self.theme();
        let sites = Site::ALL
            .into_iter()
            .filter_map(|site| self.catalog.state(site).map(|state| (site, state)))
            .collect::<Vec<_>>();
        if sites.is_empty() {
            return None;
        }
        let stacked = self.available < 320. + 196. * sites.len() as f32;
        let mut controls = row()
            .flex_shrink_0()
            .when(!stacked, |d| {
                d.max_w(px(self.available - 196. * sites.len() as f32))
            })
            .gap_1()
            .child(meta(feed_label(self.feed), t).truncate())
            .child(self.icon_button(
                cx,
                "refresh-feed",
                Icon::Refresh,
                "Refresh results",
                |s, _, _| s.refresh_feed(),
            ));
        if let Feed::Related(id) = self.feed
            && let Some((session, origin, g)) = &self.advanced.browse.related
            && id == *origin
            && self.search_pool.session() == *session
        {
            let source = g.clone();
            controls = controls.child(self.button(
                cx,
                "related-origin",
                Quiet,
                "Back to original",
                move |s, w, c| s.details(source.clone(), w, c),
            ));
        }
        let shelf = &self.shelves[1];
        let top = shelf.top_index() * shelf.columns.max(1);
        let current = shelf
            .items
            .get(top)
            .and_then(|i| self.catalog.items().get(*i));
        if !shelf.items.is_empty()
            || Site::ALL
                .iter()
                .any(|site| self.catalog.page(*site).is_some())
        {
            let position = if shelf.items.is_empty() { 0 } else { 1 + top };
            controls = controls.child(self.button(
                cx,
                "jump-results",
                Quiet,
                format!("{} / {} · {}", position, shelf.items.len(), self.tr("Go")),
                |s, w, c| {
                    s.tool(Tools::Jump);
                    s.advanced.browse.destination = None;
                    s.advanced.browse.error.clear();
                    s.advanced.browse.jump.update(c, |i, c| i.set("", w, c));
                    s.advanced.browse.jump.focus_handle(c).focus(w, c);
                },
            ));
        }
        let mut sources = row()
            .min_w_0()
            .gap(px(if stacked { 8. } else { 20. }))
            .when(stacked, |d| d.w_full())
            .when(!stacked, |d| d.flex_1());
        for (site, state) in sites {
            let mut actions = row().gap_0().flex_shrink_0();
            if self.catalog.jumping(site) {
                actions = actions.child(self.icon_button(
                    cx,
                    format!("keep-page-{site:?}"),
                    Icon::Back,
                    format!("{} · {}", self.tr("Keep"), site.name()),
                    move |s, _, _| {
                        s.search_pool.stop(site);
                        s.catalog.cancel_jump(site);
                    },
                ));
            } else if self.catalog.return_key(site).is_some() {
                actions = actions.child(self.icon_button(
                    cx,
                    format!("restore-page-{site:?}"),
                    Icon::Back,
                    format!("{} · {}", self.tr("Back"), site.name()),
                    move |s, w, c| {
                        s.search_pool.stop(site);
                        if let Some(key) = s.catalog.back(site) {
                            s.shelves[1] =
                                s.advanced.browse.returns.remove(&key).unwrap_or_default();
                            s.shelves[1].dirty = true;
                            s.search_tools = Tools::Closed;
                            s.focus.focus(w, c);
                        }
                    },
                ));
            }
            let name = meta(site.name(), t)
                .text_size(px(13.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(t.ink))
                .truncate();
            let label = column().flex_1().child(name);
            let summary = match state {
                SourceState::Loading => {
                    if !self.catalog.jumping(site) {
                        actions = actions.child(self.icon_button(
                            cx,
                            format!("cancel-read-{site:?}"),
                            Icon::Close,
                            format!("{} · {}", self.tr("Cancel"), site.name()),
                            move |s, _, _| s.cancel_source(site),
                        ));
                    }
                    label
                        .p(px(2.))
                        .child(meta("Loading…", t).text_color(rgb(t.attention)).truncate())
                        .into_any_element()
                }
                SourceState::Ready(n) => {
                    let mut detail = match self.catalog.count(site) {
                        Some(ResultCount::Approximate(total)) => format!("{n} / ≈{total}"),
                        Some(ResultCount::Exact(total)) => format!("{n} / {total}"),
                        None => format!("{n} loaded"),
                    };
                    if let Some(page) = current
                        .filter(|g| g.site == site)
                        .and_then(|g| self.catalog.page_for(g))
                        .or_else(|| self.catalog.page(site))
                    {
                        if let Some((first, last)) = page.range {
                            detail = format!("{first}–{last} · {detail}");
                        }
                        if let Some((p, total)) = page.numbered {
                            detail = format!("{} {p}/{total} · {detail}", self.tr("Page"));
                        }
                        if let Some(p) = page.rank {
                            detail = format!("{} {p} · {detail}", self.tr("Page"));
                        }
                        if let Some(date) = &page.date {
                            detail = format!("{date} · {detail}");
                        }
                    }
                    if !self.catalog.has_more(site) {
                        detail = if *n == 0 {
                            self.tr("No hits").to_owned()
                        } else {
                            format!("{detail} · End")
                        };
                    }
                    if self.catalog.has_more(site) {
                        actions = actions.child(self.icon_button(
                            cx,
                            format!("next-{site:?}"),
                            Icon::Plus,
                            format!("{} · {}", self.tr("More"), site.name()),
                            move |s, _, _| {
                                if let Some(req) = s.catalog.more(site) {
                                    s.send_request(req);
                                }
                            },
                        ));
                    }
                    let text = format!("{} · {detail}", site.name());
                    self.trigger(
                        format!("range-{site:?}"),
                        text.clone(),
                        cx,
                        move |s, _, _| s.status = text.clone(),
                    )
                    .flex_1()
                    .min_w_0()
                    .rounded(px(4.))
                    .hover(move |d| d.bg(rgb(t.surface_2)))
                    .child(label.child(meta(detail, t).truncate()))
                    .into_any_element()
                }
                SourceState::Failed(message) => {
                    let text = format!("{} · {message}", site.name());
                    self.trigger(format!("why-{site:?}"), text.clone(), cx, move |s, _, _| {
                        s.status = text.clone()
                    })
                    .flex_1()
                    .min_w_0()
                    .rounded(px(4.))
                    .hover(move |d| d.bg(rgb(t.danger_subtle)))
                    .child(
                        label.child(
                            meta(
                                if stacked {
                                    self.tr("Failed").to_owned()
                                } else {
                                    message.clone()
                                },
                                t,
                            )
                            .text_color(rgb(t.danger))
                            .truncate(),
                        ),
                    )
                    .into_any_element()
                }
                SourceState::SignIn => self
                    .trigger(
                        format!("sign-in-{site:?}"),
                        format!("{} · {}", site.name(), self.tr("Sign in")),
                        cx,
                        Self::setup,
                    )
                    .flex_1()
                    .min_w_0()
                    .rounded(px(4.))
                    .hover(move |d| d.bg(rgb(t.surface_2)))
                    .child(label.child(meta("Sign in", t).text_color(rgb(t.info)).truncate()))
                    .into_any_element(),
            };
            if matches!(state, SourceState::Failed(_) | SourceState::SignIn) {
                actions = actions.child(self.icon_button(
                    cx,
                    format!("retry-{site:?}"),
                    Icon::Refresh,
                    format!("{} · {}", self.tr("Retry"), site.name()),
                    move |s, _, _| {
                        if let Some(req) = s.catalog.retry(site) {
                            s.send_request(req);
                        }
                    },
                ));
            }
            sources = sources.child(
                row()
                    .min_w_0()
                    .flex_1()
                    .gap_0()
                    .child(summary)
                    .child(actions),
            );
        }
        let out = if stacked {
            column().child(controls).child(sources)
        } else {
            row().gap(px(20.)).child(sources).child(controls)
        };
        Some(
            out.id("source-states")
                .w_full()
                .flex_shrink_0()
                .into_any_element(),
        )
    }
}

impl Desk {
    fn go_index(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let browse = &mut self.advanced.browse;
        if let Some(site) = browse.destination {
            let input = browse.jump.read(cx).content.trim();
            if self.catalog.page(site).is_some_and(|p| p.by_date) && !net::valid_seek(input) {
                browse.error = "Use a calendar date no later than today: YYYY-MM-DD.".into();
                return;
            }
            match self.catalog.jump(site, input) {
                Ok(request) => {
                    self.search_tools = Tools::Closed;
                    self.send_request(request);
                    self.focus.focus(w, cx);
                }
                Err(e) => browse.error = e,
            }
            return;
        }
        match jump_index(&browse.jump.read(cx).content, self.shelves[1].items.len()) {
            Ok(index) => {
                self.shelves[1].jump(index);
                self.search_tools = Tools::Closed;
                self.focus.focus(w, cx);
            }
            Err(e) => browse.error = e,
        }
    }
    fn jump_panel(&self, cx: &Context<Self>) -> Div {
        let browse = &self.advanced.browse;
        let t = self.theme();
        let shelf = &self.shelves[1];
        let mut options = row().flex_wrap();
        let mut hint = if shelf.items.is_empty() {
            "No results loaded".into()
        } else {
            format!("Loaded index · 1–{}", shelf.items.len())
        };
        let mut destinations = vec![(None, "Loaded index".to_owned())];
        for site in Site::ALL {
            let Some(page) = self.catalog.page(site) else {
                continue;
            };
            if !matches!(self.catalog.state(site), Some(SourceState::Ready(_))) {
                continue;
            }
            let detail = if let Some((current, total)) = page.numbered {
                format!("Page 1–{total} · last loaded {current}")
            } else if !page.ranks.is_empty() {
                format!(
                    "Linked pages · {}",
                    page.ranks
                        .iter()
                        .map(u32::to_string)
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            } else if page.by_date {
                "Date · YYYY-MM-DD, from 1970 through today (UTC)".to_owned()
            } else {
                continue;
            };
            if browse.destination == Some(site) {
                hint = detail;
            }
            destinations.push((
                Some(site),
                format!(
                    "{} · {}",
                    site.name(),
                    if page.by_date { "Date" } else { "Page" }
                ),
            ));
        }
        for (target, label) in destinations {
            options = options.child(self.button(
                cx,
                format!("jump-mode-{target:?}"),
                if browse.destination == target {
                    Selected
                } else {
                    Quiet
                },
                label,
                move |s, w, c| {
                    let b = &mut s.advanced.browse;
                    b.destination = target;
                    b.error.clear();
                    b.jump.update(c, |v, c| v.set("", w, c));
                    b.jump.focus_handle(c).focus(w, c);
                },
            ));
        }
        let mut panel = column().gap_2().child(options).child(title(hint)).child(
            row()
                .child(div().w(px(156.)).child(browse.jump.clone()))
                .child(self.button(cx, "go-index", Primary, "Go", Self::go_index)),
        );
        if !browse.error.is_empty() {
            panel = panel.child(meta(browse.error.clone(), t).text_color(rgb(t.danger)));
        }
        let indices = shelf
            .items
            .iter()
            .enumerate()
            .filter_map(|(i, n)| Some((self.catalog.items().get(*n)?.url.as_str(), i)))
            .collect::<HashMap<_, _>>();
        for site in Site::ALL {
            let mut buttons = row().flex_wrap().child(title(site.name()));
            let mut any = false;
            for (range, rows) in self.catalog.ranges(site) {
                let Some(&index) = rows.iter().find_map(|g| indices.get(g.url.as_str())) else {
                    continue;
                };
                any = true;
                let label = rows
                    .first()
                    .and_then(|g| self.catalog.page_for(g))
                    .map_or_else(String::new, |p| {
                        let mut parts = vec![];
                        if let Some(page) = p.numbered.map(|n| n.0).or(p.rank) {
                            parts.push(format!("Page {page}"));
                        }
                        if let Some(date) = &p.date {
                            parts.push(date.clone());
                        }
                        if let Some((a, b)) = p.range {
                            parts.push(format!("{a}–{b}"));
                        }
                        parts.join(" · ")
                    });
                buttons = buttons.child(self.button(
                    cx,
                    format!("range-{site:?}-{}", range.start),
                    Secondary,
                    if label.is_empty() {
                        format!("Loaded {}–{}", range.start + 1, range.end)
                    } else {
                        label
                    },
                    move |s, w, c| {
                        s.shelves[1].jump(index);
                        s.search_tools = Tools::Closed;
                        s.focus.focus(w, c);
                    },
                ));
            }
            if any {
                panel = panel.child(buttons);
            }
        }
        if let Some(page) = self.catalog.page(Site::Nh)
            && let Some(message) = &page.announcement
        {
            panel = panel.child(meta(format!("nhentai · {message}"), t));
        }
        let first = shelf.top_index() * shelf.columns.max(1);
        let selected = shelf
            .items
            .get(shelf.selected)
            .and_then(|i| self.catalog.items().get(*i))
            .filter(|g| {
                g.site == Site::Nh
                    && shelf.selected >= first
                    && shelf.selected < first + shelf.columns.max(1)
            });
        if let Some(g) = selected.or_else(|| {
            shelf
                .items
                .iter()
                .skip(first)
                .filter_map(|i| self.catalog.items().get(*i))
                .find(|g| g.site == Site::Nh)
        }) && let Some(tags) = self
            .catalog
            .page_for(g)
            .and_then(|p| p.gallery_tags.get(&g.url))
            && !tags.is_empty()
        {
            panel = panel.child(title(format!("nhentai tags · {}", g.title)).truncate());
            let mut choices = row().flex_wrap();
            for entry in tags {
                let id = entry.id;
                if let Some(tag) = &entry.tag {
                    let mut label = format!("{}:{} · #{id}", tag.kind, tag.name);
                    if !entry.slug.is_empty() && entry.slug != tag.name {
                        label.push_str(&format!(" · {}", entry.slug));
                    }
                    for a in &entry.aliases {
                        label.push_str(" · ");
                        label.push_str(a);
                    }
                    choices = choices.child(self.button(
                        cx,
                        format!("tag-id-{id}"),
                        Quiet,
                        label,
                        move |s, w, c| s.browse(Feed::Tagged(id), w, c),
                    ));
                } else {
                    choices = choices.child(meta(format!("#{id} · name unavailable"), t));
                }
            }
            panel = panel.child(choices);
        }
        panel
    }
    fn resolve_slug(&mut self, cx: &mut Context<Self>) {
        let slug = self.advanced.browse.slug.read(cx).content.trim().to_owned();
        self.load_tags(Some(slug), cx);
    }
    fn load_tags(&mut self, slug: Option<String>, cx: &mut Context<Self>) {
        let b = &mut self.advanced.browse;
        if b.loading.is_some() {
            return;
        }
        b.error.clear();
        b.directory = None;
        b.config = None;
        let (kind, page, sort) = (b.kind, b.page, b.alphabetical);
        let session = self.search_pool.session();
        let control = ReadControl::default();
        self.search_pool.tags = Some(control.clone());
        let work = control.clone();
        let task = cx.background_spawn(async move {
            work.run(|| {
                let config = net::nh_config()?;
                let directory = if let Some(slug) = slug {
                    net::NhTags {
                        tags: vec![net::nh_tag_slug(kind, &slug)?],
                        pages: 1,
                        total: Some(1),
                    }
                } else {
                    net::nh_tags(kind, page, sort)?
                };
                anyhow::Ok((config, directory))
            })
        });
        b.loading = Some(cx.spawn(async move |this, c| {
            let result = task.await;
            let _ = this.update(c, |s, c| {
                if s.search_pool
                    .tags
                    .as_ref()
                    .is_some_and(|active| !control.same_read(active))
                {
                    return;
                }
                s.search_pool.tags = None;
                let b = &mut s.advanced.browse;
                b.loading = None;
                if control.canceled()
                    || s.search_pool.session() != session
                    || s.lock.locked()
                    || s.search_tools != Tools::Tags
                {
                    return;
                }
                match result {
                    Ok((cfg, items)) => {
                        b.config = Some(cfg);
                        b.directory = Some(items);
                    }
                    Err(e) => b.error = e.to_string(),
                }
                c.notify();
            });
        }));
    }
    fn tag_panel(&self, cx: &Context<Self>) -> Div {
        let b = &self.advanced.browse;
        let t = self.theme();
        let mut panel = column()
            .gap_2()
            .child(heading("nhentai · Tag directory", 18.));
        if b.loading.is_some() {
            return panel.child(
                row()
                    .child(meta("Checking nhentai and loading tags…", t))
                    .child(
                        self.button(cx, "cancel-tag-directory", Quiet, "Cancel", |s, _, _| {
                            s.search_pool.stop_tags();
                            s.advanced.browse.loading = None;
                        }),
                    ),
            );
        }
        if !b.error.is_empty() {
            panel = panel.child(meta(b.error.clone(), t).text_color(rgb(t.danger)));
        }
        if let Some(cfg) = &b.config {
            panel = panel.child(meta(
                format!(
                    "Media servers · {} image · {} thumbnail",
                    cfg.images, cfg.thumbnails
                ),
                t,
            ));
            if let Some(message) = &cfg.announcement {
                panel = panel.child(meta(message.clone(), t));
            }
        }
        let mut kinds = row().flex_wrap();
        for kind in net::NH_KINDS {
            kinds = kinds.child(self.button(
                cx,
                format!("nh-kind-{kind}"),
                if b.kind == kind { Selected } else { Quiet },
                kind,
                move |s, _, c| {
                    s.advanced.browse.kind = kind;
                    s.advanced.browse.page = 1;
                    s.load_tags(None, c);
                },
            ));
        }
        panel = panel.child(kinds).child(
            row()
                .flex_wrap()
                .child(div().w(px(154.)).child(b.slug.clone()))
                .child(
                    self.button(cx, "resolve-slug", Primary, "Find slug", |s, _, c| {
                        s.resolve_slug(c)
                    }),
                )
                .child(self.button(
                    cx,
                    "nh-tag-sort",
                    Secondary,
                    if b.alphabetical {
                        "Sort by popularity"
                    } else {
                        "Sort by name"
                    },
                    |s, _, c| {
                        s.advanced.browse.alphabetical = !s.advanced.browse.alphabetical;
                        s.advanced.browse.page = 1;
                        s.load_tags(None, c);
                    },
                ))
                .child(self.icon_button(
                    cx,
                    "nh-tag-refresh",
                    Icon::Refresh,
                    "Reload tag list",
                    |s, _, c| s.load_tags(None, c),
                )),
        );
        let Some(list) = &b.directory else {
            return panel;
        };
        let mut nav = row().flex_wrap();
        if list.pages > 1 {
            if b.page > 1 {
                nav = nav.child(self.button(cx, "prev-tags", Quiet, "Previous", |s, _, c| {
                    s.advanced.browse.page -= 1;
                    s.load_tags(None, c);
                }));
            }
            nav = nav.child(meta(format!("Page {} of {}", b.page, list.pages), t));
            if b.page < list.pages {
                nav = nav.child(self.button(cx, "next-tags", Quiet, "Next", |s, _, c| {
                    s.advanced.browse.page += 1;
                    s.load_tags(None, c);
                }));
            }
        }
        if let Some(n) = list.total {
            nav = nav.child(meta(format!("Tags · {n}"), t));
        }
        panel = panel.child(nav);
        if list.tags.is_empty() {
            return panel.child(meta("No tags in this category.", t));
        }
        for entry in &list.tags {
            let id = entry.id;
            let mut label = format!(
                "{}:{} · {} galleries · {}",
                entry.tag.kind,
                entry.tag.name,
                entry
                    .count
                    .map_or_else(|| "Unknown".to_owned(), |n| n.to_string()),
                entry.slug
            );
            for alias in &entry.aliases {
                label.push_str(" · ");
                label.push_str(alias);
            }
            panel = panel.child(self.button(
                cx,
                format!("nh-tag-{id}"),
                Quiet,
                label,
                move |s, w, c| s.browse(Feed::Tagged(id), w, c),
            ));
        }
        panel
    }
}
