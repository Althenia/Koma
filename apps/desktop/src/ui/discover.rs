use super::*;
use ButtonKind::*;
use koma_desktop::catalog::{GalleryTag, PageInfo, ranked_hints_scoped};
use net::{Feed, connection::ReadControl};
use std::{
    cell::Cell,
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Default, Clone, Copy, Eq, PartialEq)]
pub(super) enum Tools {
    #[default]
    Closed,
    Sources,
    Languages,
    Categories,
    Pages,
    Rating,
    Saved,
    Feeds,
    View,
    Inspect,
    Jump,
    Tags,
}

const EH_SCOPE_PILLS: &[(Option<&str>, &str)] = &[
    (None, "All"),
    (Some("artist"), "Artist"),
    (Some("group"), "Group"),
    (Some("parody"), "Parody"),
    (Some("character"), "Character"),
    (Some("female"), "Female"),
    (Some("male"), "Male"),
    (Some("mixed"), "Mixed"),
    (Some("other"), "Other"),
];

const NH_SCOPE_PILLS: &[(Option<&str>, &str)] = &[
    (None, "All"),
    (Some("tag"), "Tag"),
    (Some("artist"), "Artist"),
    (Some("group"), "Group"),
    (Some("parody"), "Parody"),
    (Some("character"), "Character"),
    (Some("language"), "Language"),
    (Some("category"), "Category"),
];

const STARTER_TAGS: &[(&str, &str)] = &[
    ("tag", "full color"),
    ("tag", "story arc"),
    ("tag", "webtoon"),
    ("female", "sole female"),
    ("tag", "uncensored"),
    ("language", "translated"),
    ("language", "english"),
    ("language", "japanese"),
];

fn days_from_civil(y: i32, m: u32, d: u32) -> i64 {
    let y = i64::from(y) - i64::from(m <= 2);
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u64;
    let m = u64::from(m);
    let d = u64::from(d);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe as i64 - 719_468
}

fn civil_from_days(z: i64) -> (i32, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = y + i64::from(m <= 2);
    (y as i32, m as u32, d as u32)
}

fn today_utc() -> (i32, u32, u32) {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs()) as i64;
    civil_from_days(secs.div_euclid(86_400))
}

fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 {
                29
            } else {
                28
            }
        }
        _ => 30,
    }
}

fn clamp_date(year: i32, month: u32, day: u32) -> (i32, u32, u32) {
    let (ty, tm, td) = today_utc();
    let y = year.clamp(1970, ty);
    let m = month.clamp(1, 12);
    let d = day.clamp(1, days_in_month(y, m));
    if (y, m, d) > (ty, tm, td) {
        (ty, tm, td)
    } else {
        (y, m, d)
    }
}

fn offset_today(days_ago: i64) -> (i32, u32, u32) {
    let (ty, tm, td) = today_utc();
    let target = (days_from_civil(ty, tm, td) - days_ago).max(0);
    let (y, m, d) = civil_from_days(target);
    clamp_date(y, m, d)
}

fn step_page_opt(current: Option<u32>, delta: i32) -> Option<u32> {
    let next = current.unwrap_or(0) as i32 + delta;
    if next < 1 { None } else { Some(next as u32) }
}

fn suggestion_group(kind: &str) -> (u8, &'static str) {
    match kind {
        "language" => (0, "LANGUAGE"),
        "artist" | "group" => (1, "ARTIST & GROUP"),
        "parody" | "character" => (2, "PARODY & CHARACTER"),
        "female" | "male" | "mixed" => (3, "CONTENT"),
        _ => (4, "OTHER"),
    }
}

fn matches_namespace(tag: &Tag, ns: Option<&str>) -> bool {
    match ns {
        None => true,
        Some("other") => tag.kind == "other" || tag.kind == "tag",
        Some("tag") => tag.kind == "tag" || tag.kind == "other",
        Some(kind) => tag.kind == kind,
    }
}

fn source_short(site: Option<Site>) -> &'static str {
    match site {
        Some(Site::Eh) => "EH",
        Some(Site::Ex) => "Ex",
        Some(Site::Nh) => "NH",
        Some(Site::Local) => "Local",
        None => "Common",
    }
}

fn order_label(order: SearchOrder) -> &'static str {
    match order {
        SearchOrder::Default => "Default",
        SearchOrder::Published => "Published",
        SearchOrder::Favorited => "Favorited",
        SearchOrder::Popular => "Popular",
        SearchOrder::Today => "Today",
        SearchOrder::Week => "Week",
        SearchOrder::Month => "Month",
    }
}

pub(super) struct Browse {
    category_button: FocusHandle,
    category_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    category_choices: [FocusHandle; CATEGORIES.len() + 1],
    jump_index: usize,
    jump_page: u32,
    jump_year: i32,
    jump_month: u32,
    jump_day: u32,
    destination: Option<Site>,
    returns: std::collections::BTreeMap<u64, collections::Shelf>,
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
        let (jump_year, jump_month, jump_day) = today_utc();
        Self {
            category_button: cx.focus_handle().tab_stop(true),
            category_bounds: Rc::default(),
            category_choices: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            jump_index: 1,
            jump_page: 1,
            jump_year,
            jump_month,
            jump_day,
            destination: None,
            returns: Default::default(),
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
        Feed::Favorites => "Favorites",
        Feed::RankDay => "Rank · Day",
        Feed::RankMonth => "Rank · Month",
        Feed::RankYear => "Rank · Year",
        Feed::RankAll => "Rank · All time",
        Feed::Random => "Random",
        Feed::Related(_) => "Related",
        Feed::Tagged(_) => "With tag",
    }
}

impl Desk {
    pub(super) fn open_languages_tool(&mut self) {
        self.tool(Tools::Languages);
    }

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
            ("tag", "full color"),
            ("tag", "story arc"),
            ("tag", "webtoon"),
            ("tag", "rough translation"),
            ("tag", "multi-work series"),
            ("female", "sole female"),
            ("male", "sole male"),
            ("tag", "uncensored"),
            ("tag", "anthology"),
            ("tag", "tankoubon"),
            ("tag", "oneshot"),
            ("language", "english"),
            ("language", "japanese"),
            ("language", "chinese"),
            ("language", "korean"),
            ("language", "spanish"),
            ("language", "translated"),
            ("language", "rewrite"),
            ("language", "textless narrative"),
            ("language", "text cleaned"),
        ]
        .into_iter()
        .map(|(k, n)| Tag::new(k, n))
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
        } else {
            self.shelf_languages.clear();
            self.shelf_language_status = LanguageStatus::Any;
            self.invalidate();
        }
        self.hint_namespace = None;
        self.restore_query(Query::default(), w, cx);
        self.input.focus_handle(cx).focus(w, cx);
    }

    fn scope_pills(&self) -> &'static [(Option<&'static str>, &'static str)] {
        if self.tab == 1 && self.query.source == Some(Site::Nh) {
            NH_SCOPE_PILLS
        } else {
            EH_SCOPE_PILLS
        }
    }

    fn grouped_suggestions(&self) -> Vec<(Option<Site>, Tag)> {
        if self.query.text.trim().is_empty() {
            let nh_only = self.tab == 1 && self.query.source == Some(Site::Nh);
            return STARTER_TAGS
                .iter()
                .map(|&(k, n)| {
                    let kind = if nh_only && k == "female" { "tag" } else { k };
                    Tag::new(kind, n)
                })
                .filter(|tag| {
                    matches_namespace(tag, self.hint_namespace)
                        && !self.query.chips.iter().any(|(c, _)| c == tag)
                })
                .map(|tag| (None, tag))
                .collect();
        }
        let mut items = if self.tab != 1 {
            let tags = self
                .lib
                .entries
                .iter()
                .filter(|g| {
                    self.query.source.is_none_or(|site| site == g.site)
                        && !self.lib.blocking.gallery(g)
                })
                .flat_map(|g| g.tags.iter().cloned())
                .filter(|t| matches_namespace(t, self.hint_namespace))
                .take(16384)
                .collect::<Vec<_>>();
            rank_suggestions(&tags, &self.query, 10)
                .into_iter()
                .map(|t| (None, t))
                .collect::<Vec<_>>()
        } else if self.advanced.private() || !self.query.public_terms() {
            vec![]
        } else {
            ranked_hints_scoped(
                &self.query,
                &self.suggestion_tags,
                &self.vocabulary,
                &self.advanced_suggestions(),
                self.lib.chinese_first,
                self.hint_namespace,
            )
        };
        items.sort_by_key(|(_, tag)| (suggestion_group(&tag.kind).0, tag.namespace_rank()));
        items
    }

    fn eh_positive_terms(&self) -> usize {
        let mut count = 0usize;
        let mut in_quotes = false;
        let mut in_token = false;
        let mut token_excluded = false;
        for ch in self.query.text.chars() {
            if ch == '"' {
                if !in_token {
                    in_token = true;
                    token_excluded = false;
                }
                in_quotes = !in_quotes;
            } else if ch.is_whitespace() && !in_quotes {
                if in_token {
                    if !token_excluded {
                        count += 1;
                    }
                    in_token = false;
                    token_excluded = false;
                }
            } else if !in_token {
                in_token = true;
                token_excluded = ch == '-';
            }
        }
        if in_token && !token_excluded {
            count += 1;
        }
        count += self
            .query
            .chips
            .iter()
            .filter(|(_, excluded)| !*excluded)
            .count();
        let langs = self.advanced.filters.effective_languages().len();
        count += langs;
        if matches!(
            self.advanced.filters.language_status,
            LanguageStatus::Translated | LanguageStatus::Rewrite
        ) {
            count += 1;
        }
        count
    }

    fn choose_tag(
        &mut self,
        source: Option<Site>,
        t: Tag,
        exclude: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let is_exclude = exclude || self.query.text.trim_start().starts_with('-');
        if self.tab == 1 && t.kind == "language" && !is_exclude {
            match t.name.as_str() {
                "translated" => {
                    self.advanced.filters.language_status = LanguageStatus::Translated;
                    self.advanced.draft.language_status = LanguageStatus::Translated;
                }
                "rewrite" if self.query.source != Some(Site::Nh) => {
                    self.advanced.filters.language_status = LanguageStatus::Rewrite;
                    self.advanced.draft.language_status = LanguageStatus::Rewrite;
                }
                _ => {
                    self.advanced.filters.toggle_language(&t.name);
                    self.advanced.draft.toggle_language(&t.name);
                }
            }
            let mut q = self.query.clone();
            q.text.clear();
            self.restore_query(q, w, cx);
            self.input.focus_handle(cx).focus(w, cx);
            return;
        }
        self.switch_search_source(source.or(self.query.source), w, cx);
        let mut q = self.query.clone();
        q.add(t, is_exclude);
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
        if (!self.query.is_empty() || self.advanced.filters != Advanced::default())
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

    pub(super) fn exclude_tag(&mut self, t: Tag, w: &mut Window, cx: &mut Context<Self>) {
        if !t.public_tag() {
            self.navigate(2);
            let mut q = Query::default();
            q.add(t, true);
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
        let (mut q, filters) = if let Some(site) = source {
            inherit.follow(&self.query, &self.advanced.filters, site, t.clone())
        } else {
            (Query::default(), Advanced::default())
        };
        q.add(t, true);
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
            "tab" if self.hint_open => {
                let pills = self.scope_pills();
                let current = pills
                    .iter()
                    .position(|(ns, _)| *ns == self.hint_namespace)
                    .unwrap_or(0);
                let next = if e.keystroke.modifiers.shift {
                    (current + pills.len() - 1) % pills.len()
                } else {
                    (current + 1) % pills.len()
                };
                self.hint_namespace = pills[next].0;
                self.hint = None;
            }
            "up" | "down" => {
                let count = self.grouped_suggestions().len();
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
                    && let Some((source, t)) = self.grouped_suggestions().get(i)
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

    fn active_languages(&self) -> (Vec<String>, LanguageStatus) {
        if self.tab == 1 {
            (
                self.advanced.filters.effective_languages(),
                self.advanced.filters.language_status,
            )
        } else {
            (self.shelf_languages.clone(), self.shelf_language_status)
        }
    }

    fn language_capsule_label(&self) -> String {
        let (langs, status) = self.active_languages();
        let status_part = if status == LanguageStatus::Any {
            String::new()
        } else {
            format!(" · {}", status.label())
        };
        if langs.is_empty() {
            if status == LanguageStatus::Any {
                "Language · Any".into()
            } else {
                format!("Language · {}", status.label())
            }
        } else {
            let codes: Vec<String> = langs
                .iter()
                .map(|l| {
                    let c = language_code(l);
                    if c.is_empty() {
                        language_label(l).to_owned()
                    } else {
                        c.to_owned()
                    }
                })
                .collect();
            let list = if codes.len() <= 2 {
                codes.join(", ")
            } else {
                format!("{}, {} (+{})", codes[0], codes[1], codes.len() - 2)
            };
            format!("Languages · {list}{status_part}")
        }
    }

    fn pages_capsule_label(&self) -> String {
        let f = &self.advanced.filters;
        match (f.min_pages, f.max_pages) {
            (None, None) => "Pages · Any".into(),
            (Some(lo), Some(hi)) => format!("Pages · {lo}–{hi}p"),
            (Some(lo), None) => format!("Pages · {lo}p+"),
            (None, Some(hi)) => format!("Pages · ≤{hi}p"),
        }
    }

    fn rating_capsule_label(&self) -> String {
        match self.advanced.filters.rating {
            None => "Rating · Any".into(),
            Some(5) => "Rating · 5★".into(),
            Some(n) => format!("Rating · {n}★+"),
        }
    }

    fn feed_capsule_label(&self) -> String {
        let base = feed_label(self.feed);
        if self.advanced.filters.order == SearchOrder::Default {
            format!("Feed · {base}")
        } else {
            format!(
                "Feed · {base} · {}",
                order_label(self.advanced.filters.order)
            )
        }
    }

    fn has_active_tokens(&self) -> bool {
        if !self.query.chips.is_empty() {
            return true;
        }
        if self.tab == 1 {
            self.advanced.filters.active_filter_count() > 0
        } else {
            !self.shelf_languages.is_empty() || self.shelf_language_status != LanguageStatus::Any
        }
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
        let name = self.tr("Categories");
        let value = match first {
            None => self.tr("All").to_owned(),
            Some((label, _)) if count == 1 => label.to_owned(),
            Some(_) => format!("{count}"),
        };
        let summary = format!("{name} · {value}");
        let highlighted = open || count > 0;
        let bg = if highlighted {
            t.selection
        } else {
            t.surface_1
        };
        let border = if highlighted { t.focus } else { t.rule };
        let icon_color = if highlighted { t.primary } else { t.muted };
        let mut picker =
            self.labeled_trigger("pick-category", summary.clone(), !open, cx, |s, w, c| {
                s.set_categories(s.search_tools != Tools::Categories, w, c);
            });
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
            .gap(px(6.))
            .h(px(32.))
            .px(px(10.))
            .rounded(px(6.))
            .bg(rgb(bg))
            .border_1()
            .border_color(rgb(border))
            .focus_visible(move |s| s.border_2().border_color(rgb(t.focus)))
            .text_size(px(13.))
            .text_color(rgb(t.ink))
            .when(highlighted, |d| {
                d.aria_selected(true).font_weight(FontWeight::SEMIBOLD)
            })
            .hover(move |d| d.bg(rgb(t.surface_2)))
            .active(move |d| d.bg(rgb(t.selection)).border_color(rgb(t.focus)))
            .child(div().min_w_0().truncate().child(summary))
            .child(if open { Icon::Up } else { Icon::Down }.draw(13., icon_color))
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
        let mut choice = self
            .labeled_trigger(id, name, false, cx, move |s, w, c| {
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
            .gap(px(6.))
            .rounded(px(6.))
            .when(on, |d| {
                d.bg(rgb(t.selection))
                    .text_color(rgb(t.ink))
                    .font_weight(FontWeight::SEMIBOLD)
            })
            .hover(move |d| d.bg(rgb(t.surface_2)))
            .active(move |d| d.border_color(rgb(t.focus)))
            .child(
                div()
                    .size(px(14.))
                    .flex_shrink_0()
                    .when(on, |d| d.child(Icon::Check.draw(14., t.primary))),
            );
        if let Some(b) = bit {
            choice = choice.child(
                div()
                    .size(px(8.))
                    .rounded_full()
                    .flex_shrink_0()
                    .bg(rgb(t.category_color(b))),
            );
        }
        choice.child(div().truncate().child(label))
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

    fn facet_pill(
        &self,
        cx: &Context<Self>,
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        on_clear: impl Fn(&mut Desk, &mut Window, &mut Context<Desk>) + 'static,
    ) -> AnyElement {
        let t = self.theme();
        let label: SharedString = label.into();
        self.trigger(id, format!("Clear {label}"), cx, on_clear)
            .flex()
            .items_center()
            .gap(px(5.))
            .h(px(26.))
            .px(px(8.))
            .rounded(px(5.))
            .flex_shrink_0()
            .bg(rgb(t.selection))
            .border_1()
            .border_color(rgb(t.focus))
            .text_color(rgb(t.ink))
            .text_size(px(11.))
            .line_height(px(15.))
            .font_weight(FontWeight::MEDIUM)
            .hover(move |d| d.bg(rgb(t.surface_2)))
            .child(div().truncate().child(label))
            .child(Icon::Close.draw(11., t.muted))
            .into_any_element()
    }

    pub(super) fn toolbar(&self, cx: &Context<Self>) -> AnyElement {
        let t = self.theme();
        let remote = self.tab == 1;
        let width = self.search_width();
        let wide_sources = width >= 820.;
        let narrow = width < 760.;

        let mut row1 = row()
            .w_full()
            .flex_shrink_0()
            .gap(px(if narrow { 4. } else { 8. }));

        if wide_sources {
            let mut seg = div()
                .id("pick-site")
                .flex()
                .items_center()
                .gap(px(2.))
                .p(px(2.))
                .flex_shrink_0()
                .rounded(px(6.))
                .bg(rgb(t.surface_1))
                .border_1()
                .border_color(rgb(t.rule));
            let sites: &[Option<Site>] = if remote {
                &[None, Some(Site::Eh), Some(Site::Ex), Some(Site::Nh)]
            } else {
                &[
                    None,
                    Some(Site::Local),
                    Some(Site::Eh),
                    Some(Site::Ex),
                    Some(Site::Nh),
                ]
            };
            for &site in sites {
                let on = self.query.source == site;
                let caption = site.map_or("All", Site::name);
                seg = seg.child(
                    self.trigger(format!("src-seg-{site:?}"), caption, cx, move |s, w, c| {
                        s.switch_search_source(site, w, c);
                        s.query_changed();
                        s.search_tools = Tools::Closed;
                        if s.tab == 1
                            && (!s.query.is_empty() || s.advanced.filters != Advanced::default())
                        {
                            s.search();
                        }
                    })
                    .aria_selected(on)
                    .flex()
                    .items_center()
                    .justify_center()
                    .h(px(26.))
                    .px(px(9.))
                    .rounded(px(4.))
                    .text_size(px(12.))
                    .text_color(rgb(if on { t.ink } else { t.muted }))
                    .when(on, |d| {
                        d.bg(rgb(t.selection)).font_weight(FontWeight::SEMIBOLD)
                    })
                    .hover(move |d| d.bg(rgb(t.surface_2)).text_color(rgb(t.ink)))
                    .child(caption),
                );
            }
            row1 = row1.child(seg);
        } else {
            let scope = self.query.source.map_or("Sources", Site::name);
            row1 = row1.child(self.capsule_trigger(
                cx,
                "pick-site",
                scope,
                self.query.source.is_some(),
                self.search_tools == Tools::Sources,
                |s, _, _| s.tool(Tools::Sources),
            ));
        }

        row1 = row1.child(
            div()
                .flex_1()
                .min_w_0()
                .rounded(px(6.))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|s, _, _, c| {
                        s.hint_open = true;
                        s.search_tools = Tools::Closed;
                        c.notify();
                    }),
                )
                .child(self.input.clone()),
        );

        let tag_btn_active = self.hint_open;
        row1 = row1.child(
            self.trigger("add-tag", "Add or browse tags", cx, |s, w, c| {
                s.hint_open = !s.hint_open;
                s.search_tools = Tools::Closed;
                if s.hint_open {
                    s.input.focus_handle(c).focus(w, c);
                }
            })
            .aria_selected(tag_btn_active)
            .flex()
            .items_center()
            .gap(px(5.))
            .h(px(32.))
            .px(px(9.))
            .flex_shrink_0()
            .rounded(px(6.))
            .bg(rgb(if tag_btn_active {
                t.selection
            } else {
                t.surface_1
            }))
            .border_1()
            .border_color(rgb(if tag_btn_active { t.focus } else { t.rule }))
            .text_size(px(12.))
            .text_color(rgb(t.ink))
            .font_weight(FontWeight::MEDIUM)
            .hover(move |d| d.bg(rgb(t.surface_2)))
            .child(Icon::Tag.draw(14., if tag_btn_active { t.primary } else { t.muted }))
            .when(!narrow, |d| d.child("+ Tag")),
        );

        if remote {
            if narrow {
                row1 = row1.child(
                    self.trigger("search-now", "Search", cx, |s, _, _| s.search())
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(px(32.))
                        .flex_shrink_0()
                        .rounded(px(6.))
                        .bg(rgb(t.primary))
                        .hover(move |d| d.bg(rgb(t.primary_hover)))
                        .active(move |d| d.border_color(rgb(t.on_primary)))
                        .child(Icon::Search.draw(16., t.on_primary)),
                );
            } else {
                row1 = row1
                    .child(self.button(cx, "search-now", Primary, "Search", |s, _, _| s.search()));
            }
        }

        row1 = self.search_icons(row1, cx);
        row1 = row1.child(self.icon_button(
            cx,
            "reset",
            Icon::Close,
            "Clear filters and results",
            Self::reset_search,
        ));

        let (langs, lang_status) = self.active_languages();
        let lang_active = !langs.is_empty() || lang_status != LanguageStatus::Any;
        let lang_open = self.search_tools == Tools::Languages;
        let lang_highlighted = lang_active || lang_open;
        let lang_label = self.language_capsule_label();
        let lang_capsule = self
            .trigger("pick-language", lang_label.clone(), cx, |s, _, _| {
                s.tool(Tools::Languages)
            })
            .flex()
            .items_center()
            .gap(px(6.))
            .h(px(32.))
            .px(px(10.))
            .flex_shrink_0()
            .rounded(px(6.))
            .bg(rgb(if lang_highlighted {
                t.selection
            } else {
                t.surface_1
            }))
            .border_1()
            .border_color(rgb(if lang_highlighted { t.focus } else { t.rule }))
            .focus_visible(move |s| s.border_2().border_color(rgb(t.focus)))
            .text_size(px(13.))
            .text_color(rgb(t.ink))
            .when(lang_highlighted, |d| {
                d.aria_selected(true).font_weight(FontWeight::SEMIBOLD)
            })
            .hover(move |d| d.bg(rgb(t.surface_2)))
            .child(Icon::Globe.draw(14., if lang_highlighted { t.primary } else { t.muted }))
            .child(div().min_w_0().truncate().child(lang_label))
            .child(
                (if lang_open { Icon::Up } else { Icon::Down })
                    .draw(13., if lang_highlighted { t.primary } else { t.muted }),
            );

        let mut row2 = row()
            .id("facet-bar")
            .w_full()
            .flex_shrink_0()
            .overflow_x_scroll()
            .gap(px(6.))
            .child(lang_capsule);

        if remote {
            let bounds = self.advanced.browse.category_bounds.clone();
            row2 = row2.child(
                div()
                    .flex_shrink_0()
                    .on_children_prepainted(move |items, _, _| bounds.set(items.first().copied()))
                    .child(self.category_picker(cx)),
            );

            let pages_active = self.advanced.filters.min_pages.is_some()
                || self.advanced.filters.max_pages.is_some();
            row2 = row2.child(self.capsule_trigger(
                cx,
                "pick-pages",
                self.pages_capsule_label(),
                pages_active,
                self.search_tools == Tools::Pages,
                |s, _, _| s.tool(Tools::Pages),
            ));

            if self.query.source != Some(Site::Nh) {
                let rating_active = self.advanced.filters.rating.is_some()
                    || self.advanced.filters.torrent
                    || self.advanced.filters.expunged;
                row2 = row2.child(self.capsule_trigger(
                    cx,
                    "pick-rating",
                    self.rating_capsule_label(),
                    rating_active,
                    self.search_tools == Tools::Rating,
                    |s, _, _| s.tool(Tools::Rating),
                ));
            }

            row2 = row2.child(self.capsule_trigger(
                cx,
                "pick-feed",
                self.feed_capsule_label(),
                self.feed != Feed::Newest || self.advanced.filters.order != SearchOrder::Default,
                self.search_tools == Tools::Feeds,
                |s, _, _| s.tool(Tools::Feeds),
            ));

            let adv_count = self.advanced.filters.active_filter_count();
            let adv_open = self.advanced.is_open();
            let adv_highlighted = adv_open || adv_count > 0;
            let mut adv_btn = self
                .trigger(
                    "advanced-toggle",
                    "More filters and saved searches",
                    cx,
                    |s, _, _| s.toggle_advanced(),
                )
                .flex()
                .items_center()
                .gap(px(6.))
                .h(px(32.))
                .px(px(10.))
                .flex_shrink_0()
                .rounded(px(6.))
                .bg(rgb(if adv_highlighted {
                    t.selection
                } else {
                    t.surface_1
                }))
                .border_1()
                .border_color(rgb(if adv_highlighted { t.focus } else { t.rule }))
                .text_size(px(13.))
                .text_color(rgb(t.ink))
                .when(adv_highlighted, |d| {
                    d.aria_selected(true).font_weight(FontWeight::SEMIBOLD)
                })
                .hover(move |d| d.bg(rgb(t.surface_2)))
                .child(Icon::Sliders.draw(14., if adv_highlighted { t.primary } else { t.muted }))
                .child("More Filters");
            if adv_count > 0 {
                adv_btn =
                    adv_btn.child(cover_badge(adv_count.to_string(), t.primary, t.on_primary));
            }
            row2 = row2.child(adv_btn);
        } else {
            row2 = row2
                .child(self.button(
                    cx,
                    "shelf-sort",
                    Secondary,
                    self.lib.sort.label(),
                    |s, _, _| {
                        s.lib.sort = s.lib.sort.next();
                        s.invalidate();
                        s.save();
                    },
                ))
                .child(self.capsule_trigger(
                    cx,
                    "shelf-view",
                    format!("View · {}", self.lib.view_mode(self.tab).label()),
                    false,
                    self.search_tools == Tools::View,
                    |s, _, _| s.tool(Tools::View),
                ));
        }

        let mut out = column().gap(px(6.)).flex_shrink_0().child(row1).child(row2);

        if self.has_active_tokens() {
            let mut strip = row()
                .id("search-terms")
                .w_full()
                .overflow_x_scroll()
                .gap(px(6.));

            for (i, (tag, excluded)) in self.query.chips.iter().enumerate() {
                let id = format!("{}:{}", tag.kind, tag.name);
                let label = format!(
                    "{} {}:{}",
                    if *excluded { "−" } else { "+" },
                    tag.namespace_label(),
                    self.tag_label(tag)
                );
                strip = strip.child(
                    row()
                        .gap(px(2.))
                        .flex_shrink_0()
                        .child(self.tag_chip(
                            cx,
                            format!("invert-{id}"),
                            tag,
                            label,
                            if *excluded {
                                TagTone::Excluded
                            } else {
                                TagTone::Active
                            },
                            move |s, _, _| {
                                if let Some((_, neg)) = s.query.chips.get_mut(i) {
                                    *neg = !*neg;
                                    s.query_changed();
                                }
                            },
                        ))
                        .child(
                            self.trigger(
                                format!("remove-{id}"),
                                format!("Remove {}", tag.name),
                                cx,
                                move |s, _, _| {
                                    if i < s.query.chips.len() {
                                        s.query.chips.remove(i);
                                        s.query_changed();
                                    }
                                },
                            )
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(22.))
                            .rounded(px(4.))
                            .hover(move |d| d.bg(rgb(t.surface_2)))
                            .child(Icon::Close.draw(11., t.muted)),
                        ),
                );
            }

            if lang_active {
                let text = self.language_capsule_label();
                strip = strip.child(self.facet_pill(cx, "pill-language", text, |s, _, _| {
                    if s.tab == 1 {
                        s.advanced.filters.clear_languages();
                        s.advanced.draft.clear_languages();
                        s.query_changed();
                    } else {
                        s.shelf_languages.clear();
                        s.shelf_language_status = LanguageStatus::Any;
                        s.invalidate();
                    }
                }));
            }

            if remote {
                let f = &self.advanced.filters;
                if f.excluded != 0 {
                    let count = CATEGORIES
                        .iter()
                        .filter(|(_, bit)| f.category_selected(*bit))
                        .count();
                    strip = strip.child(self.facet_pill(
                        cx,
                        "pill-categories",
                        format!("Categories: {count}"),
                        |s, _, _| {
                            s.select_category(None);
                            s.invalidate_search();
                        },
                    ));
                }
                if f.min_pages.is_some() || f.max_pages.is_some() {
                    strip = strip.child(self.facet_pill(
                        cx,
                        "pill-pages",
                        self.pages_capsule_label(),
                        |s, _, _| {
                            s.advanced.filters.min_pages = None;
                            s.advanced.filters.max_pages = None;
                            s.advanced.draft.min_pages = None;
                            s.advanced.draft.max_pages = None;
                            s.query_changed();
                        },
                    ));
                }
                if let Some(stars) = f.rating {
                    let text = if stars == 5 {
                        "5★".into()
                    } else {
                        format!("{stars}★+")
                    };
                    strip = strip.child(self.facet_pill(cx, "pill-rating", text, |s, _, _| {
                        s.advanced.filters.rating = None;
                        s.advanced.draft.rating = None;
                        s.query_changed();
                    }));
                }
                if f.torrent {
                    strip = strip.child(self.facet_pill(
                        cx,
                        "pill-torrent",
                        "Torrents only",
                        |s, _, _| {
                            s.advanced.filters.torrent = false;
                            s.advanced.draft.torrent = false;
                            s.query_changed();
                        },
                    ));
                }
                if f.expunged {
                    strip = strip.child(self.facet_pill(
                        cx,
                        "pill-expunged",
                        "Show expunged",
                        |s, _, _| {
                            s.advanced.filters.expunged = false;
                            s.advanced.draft.expunged = false;
                            s.query_changed();
                        },
                    ));
                }
                if f.order != SearchOrder::Default {
                    strip = strip.child(self.facet_pill(
                        cx,
                        "pill-order",
                        format!("Order: {}", order_label(f.order)),
                        |s, _, _| {
                            s.advanced.filters.order = SearchOrder::Default;
                            s.advanced.draft.order = SearchOrder::Default;
                            s.query_changed();
                        },
                    ));
                }
                if f.min_favorites.is_some() || f.max_favorites.is_some() {
                    let text = match (f.min_favorites, f.max_favorites) {
                        (Some(lo), Some(hi)) => format!("Favs: {lo}–{hi}"),
                        (Some(lo), None) => format!("Favs: {lo}+"),
                        (None, Some(hi)) => format!("Favs: ≤{hi}"),
                        (None, None) => String::new(),
                    };
                    strip = strip.child(self.facet_pill(cx, "pill-favs", text, |s, _, _| {
                        s.advanced.filters.min_favorites = None;
                        s.advanced.filters.max_favorites = None;
                        s.advanced.draft.min_favorites = None;
                        s.advanced.draft.max_favorites = None;
                        s.query_changed();
                    }));
                }
                if !f.newer.is_empty() || !f.older.is_empty() {
                    let mut parts = vec![];
                    if !f.newer.is_empty() {
                        parts.push(format!("≤{}", f.newer));
                    }
                    if !f.older.is_empty() {
                        parts.push(format!("≥{}", f.older));
                    }
                    strip = strip.child(self.facet_pill(
                        cx,
                        "pill-age",
                        format!("Upload: {}", parts.join(" ")),
                        |s, _, _| {
                            s.advanced.filters.newer.clear();
                            s.advanced.filters.older.clear();
                            s.advanced.draft.newer.clear();
                            s.advanced.draft.older.clear();
                            s.query_changed();
                        },
                    ));
                }
                if !f.hash.is_empty() {
                    strip = strip.child(self.facet_pill(
                        cx,
                        "pill-hash",
                        if f.similar.is_some() {
                            "Similar image"
                        } else {
                            "File hash"
                        },
                        |s, _, _| {
                            s.advanced.filters.hash.clear();
                            s.advanced.filters.similar = None;
                            s.advanced.draft.hash.clear();
                            s.advanced.draft.similar = None;
                            s.query_changed();
                        },
                    ));
                }
                if f.scope != SearchScope::Anywhere || f.exclude {
                    strip = strip.child(self.facet_pill(
                        cx,
                        "pill-scope",
                        format!("Scope: {:?}", f.scope),
                        |s, _, _| {
                            for dst in [&mut s.advanced.filters, &mut s.advanced.draft] {
                                dst.scope = SearchScope::Anywhere;
                                dst.namespace.clear();
                                dst.exact = false;
                                dst.exclude = false;
                                dst.power = TagPower::Active;
                            }
                            s.query_changed();
                        },
                    ));
                }
            }

            strip = strip.child(self.button(
                cx,
                "clear-all-filters",
                Quiet,
                "Clear all",
                Self::reset_search,
            ));

            out = out.child(strip);
        }

        out.into_any_element()
    }

    fn hint_popover(&self, cx: &Context<Self>) -> Div {
        let t = self.theme();
        let mut panel = column().gap(px(8.));

        let mut pills = row().flex_wrap().gap(px(4.));
        for &(ns, label) in self.scope_pills() {
            let on = self.hint_namespace == ns;
            let dot = ns.map(|k| t.tag_colors(k).0);
            let mut btn = self
                .trigger(format!("hint-ns-{ns:?}"), label, cx, move |s, _, _| {
                    s.hint_namespace = ns;
                    s.hint = None;
                })
                .aria_selected(on)
                .flex()
                .items_center()
                .gap(px(5.))
                .h(px(26.))
                .px(px(8.))
                .rounded(px(5.))
                .bg(rgb(if on { t.selection } else { t.surface_2 }))
                .border_1()
                .border_color(rgb(if on { t.focus } else { t.rule }))
                .text_size(px(11.))
                .text_color(rgb(if on { t.ink } else { t.muted }))
                .when(on, |d| d.font_weight(FontWeight::SEMIBOLD))
                .hover(move |d| d.bg(rgb(t.selection)).text_color(rgb(t.ink)));
            if let Some(color) = dot {
                btn = btn.child(div().size(px(6.)).rounded_full().bg(rgb(color)));
            }
            pills = pills.child(btn.child(label));
        }
        panel = panel.child(pills);

        let empty_query = self.query.text.trim().is_empty();
        if empty_query && self.tab == 1 && !self.lib.discovery.hide_history {
            let recent: Vec<_> = self.lib.search_history.iter().take(4).cloned().collect();
            if !recent.is_empty() {
                let mut recent_row = row().flex_wrap().gap(px(6.));
                for (i, q) in recent.into_iter().enumerate() {
                    let label = self.history_label(&q);
                    recent_row = recent_row.child(self.button(
                        cx,
                        format!("hint-recent-{i}"),
                        Secondary,
                        label,
                        move |s, w, c| {
                            if !q.public_terms() {
                                s.status = "Private terms stay in Library.".into();
                                return;
                            }
                            s.reset_advanced(w, c);
                            s.feed = Feed::Newest;
                            s.restore_query(q.clone(), w, c);
                            s.search();
                        },
                    ));
                }
                panel = panel
                    .child(section_kicker("RECENT SEARCHES", t))
                    .child(recent_row);
            }
        }

        let items = self.grouped_suggestions();
        if empty_query {
            panel = panel.child(section_kicker("SUGGESTED STARTER TAGS", t));
        }
        if items.is_empty() {
            panel = panel.child(meta(
                "No matching tags in this scope. Switch scope or press Enter to search text.",
                t,
            ));
        } else {
            let visible = ((self.viewport.1 - 260.) / 38.).floor().clamp(3., 10.) as usize;
            let skip = self.hint.unwrap_or_default().saturating_sub(visible - 1);
            let mut last_group: Option<&'static str> = None;
            let neg_prefix = self.query.text.trim_start().starts_with('-');
            for (index, (source, tag)) in items.into_iter().enumerate().skip(skip).take(visible) {
                if !empty_query {
                    let (_, group_name) = suggestion_group(&tag.kind);
                    if last_group != Some(group_name) {
                        last_group = Some(group_name);
                        panel = panel.child(section_kicker(group_name, t).pt(px(2.)));
                    }
                }
                let (fg, bg, border) = t.tag_colors(&tag.kind);
                let display_name = if source == Some(Site::Nh) {
                    tag.name.clone()
                } else {
                    self.tag_label(&tag)
                };
                let hint_desc = tag.hint_text();
                let selected_row = self.hint == Some(index);
                let key = format!("{source:?}:{}:{}", tag.kind, tag.name);
                let inc_tag = tag.clone();
                let exc_tag = tag.clone();

                let mut row_body = self
                    .trigger(
                        format!("include-{key}"),
                        format!("Include {}:{}", tag.kind, tag.name),
                        cx,
                        move |s, w, c| s.choose_tag(source, inc_tag.clone(), false, w, c),
                    )
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .flex_1()
                    .min_w_0()
                    .h(px(34.))
                    .px(px(8.))
                    .rounded(px(6.))
                    .when(selected_row, |d| {
                        d.bg(rgb(t.selection)).border_1().border_color(rgb(t.focus))
                    })
                    .hover(move |d| d.bg(rgb(t.surface_2)))
                    .child(
                        div()
                            .size(px(7.))
                            .rounded_full()
                            .flex_shrink_0()
                            .bg(rgb(fg)),
                    )
                    .child(
                        div()
                            .px(px(6.))
                            .py(px(1.))
                            .rounded(px(4.))
                            .flex_shrink_0()
                            .bg(rgb(bg))
                            .border_1()
                            .border_color(rgb(border))
                            .text_color(rgb(fg))
                            .text_size(px(10.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(tag.namespace_label()),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(13.))
                            .text_color(rgb(t.ink))
                            .font_weight(FontWeight::MEDIUM)
                            .child(display_name),
                    );
                if let Some(desc) = hint_desc {
                    row_body = row_body.child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(11.))
                            .text_color(rgb(t.muted))
                            .child(desc),
                    );
                } else {
                    row_body = row_body.child(div().flex_1());
                }
                row_body = row_body.child(cover_badge(source_short(source), t.surface_2, t.muted));

                panel = panel.child(
                    row()
                        .gap(px(4.))
                        .child(row_body)
                        .child(self.button(
                            cx,
                            format!("plus-{key}"),
                            if neg_prefix { Quiet } else { Secondary },
                            "+",
                            {
                                let t_add = tag.clone();
                                move |s, w, c| s.choose_tag(source, t_add.clone(), false, w, c)
                            },
                        ))
                        .child(self.button(
                            cx,
                            format!("exclude-{key}"),
                            if neg_prefix { Danger } else { Quiet },
                            "−",
                            move |s, w, c| s.choose_tag(source, exc_tag.clone(), true, w, c),
                        )),
                );
            }
        }

        let mut footer = row()
            .flex_wrap()
            .justify_between()
            .pt(px(6.))
            .border_t_1()
            .border_color(rgb(t.surface_2))
            .child(meta(
                "↑↓ Navigate · ↵ Include (+) · ⇧↵ Exclude (−) · Tab Scope · Esc Close",
                t,
            ));
        if self.tab == 1 && self.query.source != Some(Site::Nh) {
            let used = self.eh_positive_terms();
            if used >= 3 {
                let tone = if used >= 5 { t.danger } else { t.attention };
                footer = footer.child(
                    meta(format!("{used}/5 included terms on E-Hentai"), t)
                        .text_color(rgb(tone))
                        .font_weight(FontWeight::SEMIBOLD),
                );
            }
        }
        panel.child(footer)
    }

    fn languages_panel(&self, cx: &Context<Self>) -> Div {
        let t = self.theme();
        let remote = self.tab == 1;
        let nh_only = remote && self.query.source == Some(Site::Nh);
        let (active_langs, active_status) = self.active_languages();

        let mut status_row = row().flex_wrap().gap(px(6.));
        for status in LanguageStatus::ALL {
            if nh_only && status == LanguageStatus::Rewrite {
                continue;
            }
            let on = active_status == status;
            status_row = status_row.child(self.button(
                cx,
                format!("lang-status-{status:?}"),
                if on { Selected } else { Secondary },
                status.label(),
                move |s, _, _| {
                    if s.tab == 1 {
                        s.advanced.filters.language_status = status;
                        s.advanced.draft.language_status = status;
                        s.advanced.error.clear();
                    } else {
                        s.shelf_language_status = status;
                        s.invalidate();
                    }
                },
            ));
        }

        let cols = if self.available >= 640. { 3 } else { 2 };
        let mut grid = column().gap(px(4.));
        for chunk in LANGUAGES.chunks(cols) {
            let mut line = row().gap(px(6.));
            for &(slug, label) in chunk {
                let on = active_langs.iter().any(|l| l == slug);
                let code = language_code(slug);
                line = line.child(
                    self.trigger(format!("lang-opt-{slug}"), label, cx, move |s, _, _| {
                        if s.tab == 1 {
                            s.advanced.filters.toggle_language(slug);
                            s.advanced.draft.toggle_language(slug);
                            s.advanced.error.clear();
                        } else {
                            let norm = normalize_language(slug);
                            if let Some(pos) = s.shelf_languages.iter().position(|l| l == &norm) {
                                s.shelf_languages.remove(pos);
                            } else {
                                s.shelf_languages.push(norm);
                            }
                            s.invalidate();
                        }
                    })
                    .aria_toggled(on.into())
                    .flex()
                    .items_center()
                    .flex_1()
                    .min_w_0()
                    .h(px(30.))
                    .px(px(8.))
                    .gap(px(6.))
                    .rounded(px(6.))
                    .bg(rgb(if on { t.selection } else { t.surface }))
                    .border_1()
                    .border_color(rgb(if on { t.focus } else { t.surface_2 }))
                    .when(on, |d| d.font_weight(FontWeight::SEMIBOLD))
                    .hover(move |d| d.bg(rgb(t.surface_2)))
                    .child(
                        div()
                            .size(px(14.))
                            .flex_shrink_0()
                            .when(on, |d| d.child(Icon::Check.draw(14., t.primary))),
                    )
                    .child(div().flex_1().min_w_0().truncate().child(label))
                    .when(!code.is_empty(), |d| {
                        d.child(cover_badge(code, t.surface_2, t.muted))
                    }),
                );
            }
            for _ in chunk.len()..cols {
                line = line.child(div().flex_1());
            }
            grid = grid.child(line);
        }

        let mut panel = column()
            .gap(px(10.))
            .child(section_kicker("TRANSLATION STATUS", t))
            .child(status_row);
        if nh_only {
            panel = panel.child(meta("Rewrite status is not indexed on nHentai.", t));
        }
        panel = panel
            .child(section_kicker("LANGUAGES (MULTI-SELECT)", t))
            .child(grid);

        if remote && !nh_only {
            panel = panel.child(meta(
                "Overrides site excluded languages automatically (f_sfl=on)",
                t,
            ));
        }

        let mut footer = row().flex_wrap().gap(px(8.)).child(self.button(
            cx,
            "lang-clear",
            Secondary,
            "Clear",
            |s, _, _| {
                if s.tab == 1 {
                    s.advanced.filters.clear_languages();
                    s.advanced.draft.clear_languages();
                    s.query_changed();
                } else {
                    s.shelf_languages.clear();
                    s.shelf_language_status = LanguageStatus::Any;
                    s.invalidate();
                }
            },
        ));
        if remote {
            footer = footer.child(self.button(
                cx,
                "lang-apply",
                Primary,
                "Apply & Search",
                |s, _, _| s.search(),
            ));
        } else {
            footer = footer.child(self.button(cx, "lang-done", Primary, "Done", |s, _, _| {
                s.search_tools = Tools::Closed;
            }));
        }
        panel.child(footer)
    }

    fn pages_panel(&self, cx: &Context<Self>) -> Div {
        let t = self.theme();
        let f = &self.advanced.filters;
        let mut presets = row().flex_wrap().gap(px(6.));
        for &(label, lo, hi) in PAGE_PRESETS {
            let on = f.min_pages == lo && f.max_pages == hi;
            presets = presets.child(self.button(
                cx,
                format!("pop-pages-{lo:?}-{hi:?}"),
                if on { Selected } else { Secondary },
                label,
                move |s, _, _| {
                    for dst in [&mut s.advanced.filters, &mut s.advanced.draft] {
                        dst.min_pages = lo;
                        dst.max_pages = hi;
                    }
                    s.advanced.error.clear();
                },
            ));
        }

        let make_stepper =
            |prefix: &'static str, title_lbl: &'static str, val: Option<u32>, is_min: bool| {
                let mut bar = row()
                    .gap(px(4.))
                    .child(section_kicker(title_lbl, t).w(px(72.)).flex_shrink_0());
                for (tag, delta) in [("m50", -50), ("m10", -10)] {
                    bar = bar.child(self.button(
                        cx,
                        format!("{prefix}-{tag}"),
                        Quiet,
                        format!("−{}", -delta),
                        move |s, _, _| {
                            for dst in [&mut s.advanced.filters, &mut s.advanced.draft] {
                                if is_min {
                                    dst.min_pages = step_page_opt(dst.min_pages, delta);
                                } else {
                                    dst.max_pages = step_page_opt(dst.max_pages, delta);
                                }
                                if let (Some(lo), Some(hi)) = (dst.min_pages, dst.max_pages)
                                    && lo > hi
                                {
                                    if is_min {
                                        dst.max_pages = Some(lo);
                                    } else {
                                        dst.min_pages = Some(hi);
                                    }
                                }
                            }
                        },
                    ));
                }
                bar = bar.child(
                    div()
                        .min_w(px(64.))
                        .h(px(30.))
                        .px(px(8.))
                        .rounded(px(6.))
                        .bg(rgb(t.surface_2))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(folio_num(
                            val.map(|n| format!("{n}p")).unwrap_or_else(|| "Any".into()),
                            12.,
                        )),
                );
                for (tag, delta) in [("p10", 10), ("p50", 50)] {
                    bar = bar.child(self.button(
                        cx,
                        format!("{prefix}-{tag}"),
                        Quiet,
                        format!("+{delta}"),
                        move |s, _, _| {
                            for dst in [&mut s.advanced.filters, &mut s.advanced.draft] {
                                if is_min {
                                    dst.min_pages = step_page_opt(dst.min_pages, delta);
                                } else {
                                    dst.max_pages = step_page_opt(dst.max_pages, delta);
                                }
                                if let (Some(lo), Some(hi)) = (dst.min_pages, dst.max_pages)
                                    && lo > hi
                                {
                                    if is_min {
                                        dst.max_pages = Some(lo);
                                    } else {
                                        dst.min_pages = Some(hi);
                                    }
                                }
                            }
                        },
                    ));
                }
                if val.is_some() {
                    bar = bar.child(self.button(
                        cx,
                        format!("{prefix}-clr"),
                        Quiet,
                        "Clear",
                        move |s, _, _| {
                            for dst in [&mut s.advanced.filters, &mut s.advanced.draft] {
                                if is_min {
                                    dst.min_pages = None;
                                } else {
                                    dst.max_pages = None;
                                }
                            }
                        },
                    ));
                }
                bar
            };

        let mut panel = column()
            .gap(px(10.))
            .child(section_kicker("PAGE PRESETS", t))
            .child(presets)
            .child(section_kicker("CUSTOM RANGE", t))
            .child(make_stepper("pop-pmin", "MIN PAGES", f.min_pages, true))
            .child(make_stepper("pop-pmax", "MAX PAGES", f.max_pages, false));

        if !valid_eh_page_range(f.min_pages, f.max_pages) {
            panel = panel.child(
                row()
                    .flex_wrap()
                    .gap(px(8.))
                    .p(px(8.))
                    .rounded(px(6.))
                    .bg(rgb(t.attention_subtle))
                    .child(
                        meta(
                            "E-Hentai requires at least a 20-page span or ≤80% min/max ratio.",
                            t,
                        )
                        .text_color(rgb(t.attention)),
                    )
                    .child(self.button(
                        cx,
                        "pop-widen-pages",
                        Secondary,
                        "Widen range",
                        |s, _, _| {
                            for dst in [&mut s.advanced.filters, &mut s.advanced.draft] {
                                if let Some(lo) = dst.min_pages {
                                    let hi = dst.max_pages.unwrap_or(lo);
                                    dst.max_pages = Some((lo + 20).max(hi));
                                }
                            }
                        },
                    )),
            );
        }

        panel.child(
            row()
                .gap(px(8.))
                .child(
                    self.button(cx, "pop-pages-clear", Secondary, "Clear", |s, _, _| {
                        for dst in [&mut s.advanced.filters, &mut s.advanced.draft] {
                            dst.min_pages = None;
                            dst.max_pages = None;
                        }
                        s.query_changed();
                    }),
                )
                .child(self.button(
                    cx,
                    "pop-pages-apply",
                    Primary,
                    "Apply & Search",
                    |s, _, _| s.search(),
                )),
        )
    }

    fn rating_panel(&self, cx: &Context<Self>) -> Div {
        let t = self.theme();
        let f = &self.advanced.filters;
        let mut stars = row().flex_wrap().gap(px(6.)).child(self.button(
            cx,
            "pop-stars-any",
            if f.rating.is_none() {
                Selected
            } else {
                Secondary
            },
            "Any",
            |s, _, _| {
                s.advanced.filters.rating = None;
                s.advanced.draft.rating = None;
            },
        ));
        for n in 2..=5 {
            let label = if n == 5 {
                "5★".to_owned()
            } else {
                format!("{n}★+")
            };
            stars = stars.child(self.button(
                cx,
                format!("pop-stars-{n}"),
                if f.rating == Some(n) {
                    Selected
                } else {
                    Secondary
                },
                label,
                move |s, _, _| {
                    s.advanced.filters.rating = Some(n);
                    s.advanced.draft.rating = Some(n);
                },
            ));
        }

        let toggles = row()
            .flex_wrap()
            .gap(px(6.))
            .child(self.button(
                cx,
                "pop-torrent",
                if f.torrent { Selected } else { Secondary },
                "Torrents only",
                |s, _, _| {
                    let next = !s.advanced.filters.torrent;
                    s.advanced.filters.torrent = next;
                    s.advanced.draft.torrent = next;
                },
            ))
            .child(self.button(
                cx,
                "pop-expunged",
                if f.expunged { Selected } else { Secondary },
                "Show expunged",
                |s, _, _| {
                    let next = !s.advanced.filters.expunged;
                    s.advanced.filters.expunged = next;
                    s.advanced.draft.expunged = next;
                },
            ));

        column()
            .gap(px(10.))
            .child(section_kicker("MINIMUM RATING (E-HENTAI / EXHENTAI)", t))
            .child(stars)
            .child(section_kicker("QUICK OPTIONS", t))
            .child(toggles)
            .child(
                row()
                    .gap(px(8.))
                    .child(
                        self.button(cx, "pop-rating-clear", Secondary, "Clear", |s, _, _| {
                            for dst in [&mut s.advanced.filters, &mut s.advanced.draft] {
                                dst.rating = None;
                                dst.torrent = false;
                                dst.expunged = false;
                            }
                            s.query_changed();
                        }),
                    )
                    .child(self.button(
                        cx,
                        "pop-rating-apply",
                        Primary,
                        "Apply & Search",
                        |s, _, _| s.search(),
                    )),
            )
    }

    pub(super) fn tool_panel(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let t = self.theme();
        let mut list = column().gap_1();
        if self.hint_open {
            list = list.child(self.hint_popover(cx));
        } else {
            match self.search_tools {
                Tools::Closed => return None,
                Tools::Languages => list = list.child(self.languages_panel(cx)),
                Tools::Pages => list = list.child(self.pages_panel(cx)),
                Tools::Rating => list = list.child(self.rating_panel(cx)),
                Tools::Categories => {
                    list = list.gap(px(6.));
                    if self.query.source == Some(Site::Nh) {
                        list = list.child(meta(
                            "Categories apply to E-Hentai and ExHentai. nHentai ignores category filters.",
                            t,
                        ));
                    }
                    let mut quick = row().flex_wrap().gap(px(4.));
                    for &(label, preset) in &[
                        ("All", None),
                        ("Doujinshi", Some(2u16)),
                        ("Manga", Some(4u16)),
                        ("Artist CG", Some(8u16)),
                    ] {
                        let on = match preset {
                            None => self.advanced.filters.excluded == 0,
                            Some(bit) => self.advanced.filters.excluded == (CATEGORY_MASK ^ bit),
                        };
                        quick = quick.child(self.button(
                            cx,
                            format!("cat-quick-{preset:?}"),
                            if on { Selected } else { Secondary },
                            label,
                            move |s, _, _| {
                                let mask = preset.map_or(0, |b| CATEGORY_MASK ^ b);
                                s.advanced.filters.excluded = mask;
                                s.advanced.draft.excluded = mask;
                                s.invalidate_search();
                            },
                        ));
                    }
                    list = list.child(quick);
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
                                if s.tab == 1
                                    && (!s.query.is_empty()
                                        || s.advanced.filters != Advanced::default())
                                {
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
        let top = 76. + if self.has_active_tokens() { 34. } else { 0. };
        let categories = self.search_tools == Tools::Categories;
        let width = if categories {
            self.available.min(if self.category_columns() == 3 {
                480.
            } else {
                396.
            })
        } else if matches!(self.search_tools, Tools::Pages | Tools::Rating) {
            self.available.min(520.)
        } else if self.search_tools == Tools::Languages {
            self.available.min(680.)
        } else {
            self.available
        };
        let left = if self.hint_open {
            0.
        } else {
            (self.available - width).min(120.)
        };
        let room = self.viewport.1 - self.top() - top;
        Some(
            div()
                .absolute()
                .top(px(top))
                .left(px(left))
                .w(px(width))
                .max_h(px((room - 22.).max(96.)))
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
                .rounded(px(8.))
                .border_1()
                .border_color(rgb(t.rule))
                .p(px(10.))
                .flex()
                .gap(px(6.))
                .child(
                    list.id("search-panel")
                        .flex_1()
                        .overflow_y_scroll()
                        .max_h(px((room - 44.).max(76.))),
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
                top = top.child(self.button(
                    cx,
                    "save-quick-shortcut",
                    Secondary,
                    "Save as quick search…",
                    |s, _, _| s.toggle_quick(),
                ));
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
                "Load translations under More Filters → Translations to see Chinese tags.",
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
            .rounded(px(6.))
            .text_color(rgb(t.info))
            .hover(move |d| d.bg(rgb(t.surface_2)))
            .active(move |d| d.bg(rgb(t.selection)))
            .child(self.tr(label))
    }

    pub(super) fn feeds(&self, cx: &Context<Self>) -> AnyElement {
        let t = self.theme();
        let compact = self.available < 700.;
        let mut out = column().w_full().flex_shrink_0().gap(px(6.));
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
            ("nHentai", &[Feed::Random][..]),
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
                            s.load_tags(c);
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

        let orders: &[SearchOrder] = match self.query.source {
            Some(Site::Nh) => &[
                SearchOrder::Default,
                SearchOrder::Popular,
                SearchOrder::Today,
                SearchOrder::Week,
                SearchOrder::Month,
            ],
            Some(Site::Eh | Site::Ex) => &[
                SearchOrder::Default,
                SearchOrder::Published,
                SearchOrder::Favorited,
            ],
            _ => &[
                SearchOrder::Default,
                SearchOrder::Published,
                SearchOrder::Favorited,
                SearchOrder::Popular,
                SearchOrder::Today,
                SearchOrder::Week,
                SearchOrder::Month,
            ],
        };
        let mut order_row = row().flex_wrap().gap(px(6.));
        for &ord in orders {
            order_row = order_row.child(self.button(
                cx,
                format!("feed-order-{ord:?}"),
                if self.advanced.filters.order == ord {
                    Selected
                } else {
                    Secondary
                },
                order_label(ord),
                move |s, _, _| {
                    s.advanced.filters.order = ord;
                    s.advanced.draft.order = ord;
                    s.advanced.error.clear();
                    if !s.query.is_empty() || s.advanced.filters != Advanced::default() {
                        s.search();
                    }
                },
            ));
        }
        out = out
            .child(section_kicker("ORDER", t).pt(px(4.)))
            .child(order_row);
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
                |s, _, _| {
                    s.tool(Tools::Jump);
                    s.advanced.browse.destination = None;
                    s.advanced.browse.error.clear();
                    s.advanced.browse.jump_index = (1 + s.shelves[1].top_index()
                        * s.shelves[1].columns.max(1))
                    .min(s.shelves[1].items.len().max(1));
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

    fn go_index(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let browse = &mut self.advanced.browse;
        if let Some(site) = browse.destination {
            let by_date = self.catalog.page(site).is_some_and(|p| p.by_date);
            let value = if by_date {
                let (y, m, d) = clamp_date(browse.jump_year, browse.jump_month, browse.jump_day);
                browse.jump_year = y;
                browse.jump_month = m;
                browse.jump_day = d;
                format!("{y:04}-{m:02}-{d:02}")
            } else {
                browse.jump_page.max(1).to_string()
            };
            if by_date && !net::valid_seek(&value) {
                browse.error = "Choose a calendar date no later than today (UTC).".into();
                return;
            }
            match self.catalog.jump(site, &value) {
                Ok(request) => {
                    self.search_tools = Tools::Closed;
                    self.send_request(request);
                    self.focus.focus(w, cx);
                }
                Err(e) => browse.error = e,
            }
            return;
        }
        let len = self.shelves[1].items.len();
        if len == 0 {
            browse.error = "No results loaded yet.".into();
            return;
        }
        let target = browse.jump_index.clamp(1, len) - 1;
        self.shelves[1].jump(target);
        self.search_tools = Tools::Closed;
        self.focus.focus(w, cx);
    }

    fn jump_panel(&self, cx: &Context<Self>) -> Div {
        let browse = &self.advanced.browse;
        let t = self.theme();
        let shelf = &self.shelves[1];
        let mut options = row().flex_wrap().gap(px(6.));
        let mut destinations = vec![(None, "Loaded index".to_owned())];
        for site in Site::ALL {
            let Some(page) = self.catalog.page(site) else {
                continue;
            };
            if !matches!(self.catalog.state(site), Some(SourceState::Ready(_))) {
                continue;
            }
            if page.numbered.is_none() && page.ranks.is_empty() && !page.by_date {
                continue;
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
                    Secondary
                },
                label,
                move |s, _, _| {
                    let b = &mut s.advanced.browse;
                    b.destination = target;
                    b.error.clear();
                    if let Some(site) = target
                        && let Some(page) = s.catalog.page(site)
                    {
                        if let Some((current, _)) = page.numbered {
                            b.jump_page = current.max(1);
                        } else if let Some(rank) = page.rank {
                            b.jump_page = rank.max(1);
                        }
                    }
                },
            ));
        }

        let mut panel = column().gap(px(10.)).child(options);

        match browse.destination {
            None => {
                let total = shelf.items.len();
                let current = browse.jump_index.clamp(1, total.max(1));
                let mut stops = row().flex_wrap().gap(px(4.));
                if total > 0 {
                    for (lbl, pos) in [
                        ("First", 1usize),
                        ("25%", (total / 4).max(1)),
                        ("50%", (total / 2).max(1)),
                        ("75%", ((total * 3) / 4).max(1)),
                        ("Last", total),
                    ] {
                        stops = stops.child(self.button(
                            cx,
                            format!("jump-stop-{lbl}"),
                            if current == pos { Selected } else { Secondary },
                            lbl,
                            move |s, _, _| s.advanced.browse.jump_index = pos,
                        ));
                    }
                }
                let stepper = row()
                    .flex_wrap()
                    .gap(px(4.))
                    .child(self.button(cx, "jump-idx-m10", Quiet, "−10", |s, _, _| {
                        s.advanced.browse.jump_index =
                            s.advanced.browse.jump_index.saturating_sub(10).max(1);
                    }))
                    .child(self.button(cx, "jump-idx-m1", Quiet, "−1", |s, _, _| {
                        s.advanced.browse.jump_index =
                            s.advanced.browse.jump_index.saturating_sub(1).max(1);
                    }))
                    .child(
                        div()
                            .min_w(px(88.))
                            .h(px(30.))
                            .px(px(8.))
                            .rounded(px(6.))
                            .bg(rgb(t.surface_2))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(folio_num(format!("{current} / {total}"), 12.)),
                    )
                    .child(self.button(cx, "jump-idx-p1", Quiet, "+1", |s, _, _| {
                        let max = s.shelves[1].items.len().max(1);
                        s.advanced.browse.jump_index = (s.advanced.browse.jump_index + 1).min(max);
                    }))
                    .child(self.button(cx, "jump-idx-p10", Quiet, "+10", |s, _, _| {
                        let max = s.shelves[1].items.len().max(1);
                        s.advanced.browse.jump_index = (s.advanced.browse.jump_index + 10).min(max);
                    }))
                    .child(self.button(cx, "go-index", Primary, "Go", Self::go_index));
                panel = panel.child(stops).child(stepper);
            }
            Some(site) => {
                if let Some(page) = self.catalog.page(site) {
                    if page.by_date {
                        let mut presets = row().flex_wrap().gap(px(4.));
                        for (lbl, days) in [
                            ("Today", 0i64),
                            ("−7d", 7),
                            ("−30d", 30),
                            ("−3m", 90),
                            ("−1y", 365),
                        ] {
                            presets = presets.child(self.button(
                                cx,
                                format!("jump-date-{lbl}"),
                                Secondary,
                                lbl,
                                move |s, _, _| {
                                    let (y, m, d) = offset_today(days);
                                    let b = &mut s.advanced.browse;
                                    b.jump_year = y;
                                    b.jump_month = m;
                                    b.jump_day = d;
                                    b.error.clear();
                                },
                            ));
                        }
                        let (y, m, d) =
                            clamp_date(browse.jump_year, browse.jump_month, browse.jump_day);
                        let date_steppers = row()
                            .flex_wrap()
                            .gap(px(6.))
                            .child(self.button(cx, "jump-y-dec", Quiet, "−Y", |s, _, _| {
                                let b = &mut s.advanced.browse;
                                let (y, m, d) =
                                    clamp_date(b.jump_year - 1, b.jump_month, b.jump_day);
                                b.jump_year = y;
                                b.jump_month = m;
                                b.jump_day = d;
                            }))
                            .child(folio_num(format!("{y:04}"), 13.))
                            .child(self.button(cx, "jump-y-inc", Quiet, "+Y", |s, _, _| {
                                let b = &mut s.advanced.browse;
                                let (y, m, d) =
                                    clamp_date(b.jump_year + 1, b.jump_month, b.jump_day);
                                b.jump_year = y;
                                b.jump_month = m;
                                b.jump_day = d;
                            }))
                            .child(self.button(cx, "jump-m-dec", Quiet, "−M", |s, _, _| {
                                let b = &mut s.advanced.browse;
                                let (ny, nm) = if b.jump_month <= 1 {
                                    (b.jump_year - 1, 12)
                                } else {
                                    (b.jump_year, b.jump_month - 1)
                                };
                                let (y, m, d) = clamp_date(ny, nm, b.jump_day);
                                b.jump_year = y;
                                b.jump_month = m;
                                b.jump_day = d;
                            }))
                            .child(folio_num(format!("{m:02}"), 13.))
                            .child(self.button(cx, "jump-m-inc", Quiet, "+M", |s, _, _| {
                                let b = &mut s.advanced.browse;
                                let (ny, nm) = if b.jump_month >= 12 {
                                    (b.jump_year + 1, 1)
                                } else {
                                    (b.jump_year, b.jump_month + 1)
                                };
                                let (y, m, d) = clamp_date(ny, nm, b.jump_day);
                                b.jump_year = y;
                                b.jump_month = m;
                                b.jump_day = d;
                            }))
                            .child(self.button(cx, "jump-d-dec", Quiet, "−D", |s, _, _| {
                                let b = &mut s.advanced.browse;
                                let prev = (days_from_civil(b.jump_year, b.jump_month, b.jump_day)
                                    - 1)
                                .max(0);
                                let (y, m, d) = civil_from_days(prev);
                                let (y, m, d) = clamp_date(y, m, d);
                                b.jump_year = y;
                                b.jump_month = m;
                                b.jump_day = d;
                            }))
                            .child(folio_num(format!("{d:02}"), 13.))
                            .child(self.button(cx, "jump-d-inc", Quiet, "+D", |s, _, _| {
                                let b = &mut s.advanced.browse;
                                let next =
                                    days_from_civil(b.jump_year, b.jump_month, b.jump_day) + 1;
                                let (y, m, d) = civil_from_days(next);
                                let (y, m, d) = clamp_date(y, m, d);
                                b.jump_year = y;
                                b.jump_month = m;
                                b.jump_day = d;
                            }))
                            .child(self.button(cx, "go-index", Primary, "Go", Self::go_index));
                        panel = panel
                            .child(section_kicker("SEEK DATE (UTC)", t))
                            .child(presets)
                            .child(date_steppers);
                    } else if !page.ranks.is_empty() {
                        let mut rank_row = row().flex_wrap().gap(px(4.));
                        for &p in &page.ranks {
                            rank_row = rank_row.child(self.button(
                                cx,
                                format!("jump-rank-{p}"),
                                if browse.jump_page == p {
                                    Selected
                                } else {
                                    Secondary
                                },
                                format!("Page {p}"),
                                move |s, w, c| {
                                    s.advanced.browse.jump_page = p;
                                    s.go_index(w, c);
                                },
                            ));
                        }
                        panel = panel
                            .child(section_kicker("RANKING PAGES", t))
                            .child(rank_row);
                    } else if let Some((_, total)) = page.numbered {
                        let max_page = total.max(1);
                        let cur = browse.jump_page.clamp(1, max_page);
                        let mut stops = row().flex_wrap().gap(px(4.));
                        for (lbl, pos) in [
                            ("First", 1u32),
                            ("25%", (max_page / 4).max(1)),
                            ("50%", (max_page / 2).max(1)),
                            ("75%", ((max_page * 3) / 4).max(1)),
                            ("Last", max_page),
                        ] {
                            stops = stops.child(self.button(
                                cx,
                                format!("jump-page-stop-{lbl}"),
                                if cur == pos { Selected } else { Secondary },
                                lbl,
                                move |s, _, _| s.advanced.browse.jump_page = pos,
                            ));
                        }
                        let stepper = row()
                            .flex_wrap()
                            .gap(px(4.))
                            .child(self.button(cx, "jump-p-m10", Quiet, "−10", move |s, _, _| {
                                s.advanced.browse.jump_page =
                                    s.advanced.browse.jump_page.saturating_sub(10).max(1);
                            }))
                            .child(self.button(cx, "jump-p-m1", Quiet, "−1", move |s, _, _| {
                                s.advanced.browse.jump_page =
                                    s.advanced.browse.jump_page.saturating_sub(1).max(1);
                            }))
                            .child(
                                div()
                                    .min_w(px(88.))
                                    .h(px(30.))
                                    .px(px(8.))
                                    .rounded(px(6.))
                                    .bg(rgb(t.surface_2))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(folio_num(format!("Page {cur} / {max_page}"), 12.)),
                            )
                            .child(self.button(cx, "jump-p-p1", Quiet, "+1", move |s, _, _| {
                                s.advanced.browse.jump_page =
                                    (s.advanced.browse.jump_page + 1).min(max_page);
                            }))
                            .child(self.button(cx, "jump-p-p10", Quiet, "+10", move |s, _, _| {
                                s.advanced.browse.jump_page =
                                    (s.advanced.browse.jump_page + 10).min(max_page);
                            }))
                            .child(self.button(cx, "go-index", Primary, "Go", Self::go_index));
                        panel = panel.child(stops).child(stepper);
                    }
                }
            }
        }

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
            panel = panel.child(meta(format!("nHentai · {message}"), t));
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
            panel = panel.child(title(format!("nHentai tags · {}", g.title)).truncate());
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

    fn load_tags(&mut self, cx: &mut Context<Self>) {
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
                let directory = net::nh_tags(kind, page, sort)?;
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
            .gap(px(10.))
            .child(heading("nHentai · Tag directory", 18.));
        if b.loading.is_some() {
            return panel.child(
                row()
                    .child(meta("Checking nHentai and loading tags…", t))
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
        let mut kinds = row().flex_wrap().gap(px(6.));
        for kind in net::NH_KINDS {
            let (fg, bg, border) = t.tag_colors(kind);
            let on = b.kind == kind;
            kinds = kinds.child(
                self.trigger(format!("nh-kind-{kind}"), kind, cx, move |s, _, c| {
                    s.advanced.browse.kind = kind;
                    s.advanced.browse.page = 1;
                    s.load_tags(c);
                })
                .aria_selected(on)
                .flex()
                .items_center()
                .gap(px(6.))
                .h(px(30.))
                .px(px(10.))
                .rounded(px(6.))
                .bg(rgb(if on { bg } else { t.surface_2 }))
                .border_1()
                .border_color(rgb(if on { border } else { t.rule }))
                .text_color(rgb(if on { fg } else { t.ink }))
                .when(on, |d| d.font_weight(FontWeight::SEMIBOLD))
                .hover(move |d| d.bg(rgb(bg)).text_color(rgb(fg)))
                .child(div().size(px(6.)).rounded_full().bg(rgb(fg)))
                .child(kind),
            );
        }
        panel = panel.child(kinds).child(
            row()
                .flex_wrap()
                .gap(px(6.))
                .child(self.button(
                    cx,
                    "nh-tag-sort",
                    Secondary,
                    if b.alphabetical {
                        "Order: Name (A–Z)"
                    } else {
                        "Order: Popularity"
                    },
                    |s, _, c| {
                        s.advanced.browse.alphabetical = !s.advanced.browse.alphabetical;
                        s.advanced.browse.page = 1;
                        s.load_tags(c);
                    },
                ))
                .child(self.icon_button(
                    cx,
                    "nh-tag-refresh",
                    Icon::Refresh,
                    "Reload tag list",
                    |s, _, c| s.load_tags(c),
                )),
        );
        let Some(list) = &b.directory else {
            return panel;
        };
        let mut nav = row().flex_wrap().gap(px(6.));
        if list.pages > 1 {
            if b.page > 1 {
                nav = nav.child(
                    self.button(cx, "prev-tags", Secondary, "Previous", |s, _, c| {
                        s.advanced.browse.page -= 1;
                        s.load_tags(c);
                    }),
                );
            }
            nav = nav.child(folio_num(format!("Page {} of {}", b.page, list.pages), 12.));
            if b.page < list.pages {
                nav = nav.child(self.button(cx, "next-tags", Secondary, "Next", |s, _, c| {
                    s.advanced.browse.page += 1;
                    s.load_tags(c);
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
        let mut grid = row().flex_wrap().gap(px(6.));
        for entry in &list.tags {
            let id = entry.id;
            let count = entry
                .count
                .map_or_else(|| "?".to_owned(), |n| n.to_string());
            let label = format!("{} · {count}", entry.tag.name);
            grid = grid.child(self.tag_chip(
                cx,
                format!("nh-tag-{id}"),
                &entry.tag,
                label,
                TagTone::Normal,
                move |s, w, c| s.browse(Feed::Tagged(id), w, c),
            ));
        }
        panel.child(grid)
    }
}
