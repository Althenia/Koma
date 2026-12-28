use super::*;
use net::advanced::{Translations, compile, file_hash, upload_for_similarity};
use std::cell::RefCell;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Section {
    Terms,
    Gallery,
    Numeric,
    Named,
    Chinese,
}

#[derive(Clone, Copy)]
enum Field {
    Language,
    Namespace,
    From,
    To,
    MinFavorites,
    MaxFavorites,
    Newer,
    Older,
    Name,
}

const FIELDS: [&str; 9] = [
    "Language",
    "Tag namespace",
    "Minimum pages",
    "Maximum pages",
    "Minimum favorites",
    "Maximum favorites",
    "Newer than (7d)",
    "Older than (1m)",
    "Search name",
];

type TranslatedHints = (Query, bool, Vec<(Tag, u8)>);
struct TabResults {
    session: u64,
    catalog: Catalog,
    shelf: collections::Shelf,
}

pub(super) struct Panel {
    pub(super) filters: Advanced,
    pub(super) browse: discover::Browse,
    draft: Advanced,
    fields: [Entity<input::TextInput>; 9],
    section: Option<Section>,
    edit: Option<String>,
    active: Option<String>,
    icon: QuickIcon,
    tab: bool,
    tabs: HashMap<String, TabResults>,
    pending_delete: Option<String>,
    lookup: Option<Task<()>>,
    translations: Option<Translations>,
    loading: bool,
    attempted: bool,
    hints: RefCell<Option<TranslatedHints>>,
    error: String,
}

impl Panel {
    pub(super) fn new(cx: &mut App) -> Self {
        Self {
            filters: Advanced::default(),
            browse: discover::Browse::new(cx),
            draft: Advanced::default(),
            fields: FIELDS.map(|label| input::create(cx, label)),
            section: None,
            edit: None,
            active: None,
            icon: QuickIcon::Search,
            tab: false,
            tabs: HashMap::new(),
            pending_delete: None,
            lookup: None,
            translations: None,
            loading: false,
            attempted: false,
            hints: RefCell::new(None),
            error: String::new(),
        }
    }

    pub(super) fn translation_ready(&self) -> bool {
        self.translations.is_some()
    }
    pub(super) fn private(&self) -> bool {
        self.filters.scope == SearchScope::Notes || self.draft.scope == SearchScope::Notes
    }

    fn value(&self, field: Field, cx: &App) -> String {
        self.fields[field as usize]
            .read(cx)
            .content
            .trim()
            .to_owned()
    }

    fn set(&self, field: Field, value: &str, w: &Window, cx: &mut App) {
        self.fields[field as usize].update(cx, |entry, cx| entry.set(value, w, cx));
    }

    pub(super) fn set_draft(&mut self, a: Advanced, w: &Window, cx: &mut App) {
        self.lookup = None;
        self.error.clear();
        self.set(Field::Language, &a.language, w, cx);
        self.set(Field::Namespace, &a.namespace, w, cx);
        self.set(Field::Newer, &a.newer, w, cx);
        self.set(Field::Older, &a.older, w, cx);
        for (field, n) in [
            (Field::From, a.min_pages),
            (Field::To, a.max_pages),
            (Field::MinFavorites, a.min_favorites),
            (Field::MaxFavorites, a.max_favorites),
        ] {
            self.set(field, &n.map(|n| n.to_string()).unwrap_or_default(), w, cx);
        }
        self.draft = a;
    }

    fn read(&self, cx: &App) -> Result<Advanced, String> {
        let number = |field: Field| {
            let value = self.value(field, cx);
            if value.is_empty() {
                return Ok(None);
            }
            value
                .parse::<u32>()
                .map(Some)
                .map_err(|_| format!("{} must be a whole number.", FIELDS[field as usize]))
        };
        let mut a = self.draft.clone();
        a.language = self.value(Field::Language, cx).to_lowercase();
        a.namespace = if a.scope == SearchScope::Tags {
            self.value(Field::Namespace, cx).to_lowercase()
        } else {
            String::new()
        };
        a.min_pages = number(Field::From)?;
        a.max_pages = number(Field::To)?;
        a.min_favorites = number(Field::MinFavorites)?;
        a.max_favorites = number(Field::MaxFavorites)?;
        a.newer = self.value(Field::Newer, cx).to_lowercase();
        a.older = self.value(Field::Older, cx).to_lowercase();
        Ok(a)
    }
}

fn selected(yes: bool) -> ButtonKind {
    if yes {
        ButtonKind::Selected
    } else {
        ButtonKind::Secondary
    }
}

fn quick_icon(icon: QuickIcon) -> Icon {
    match icon {
        QuickIcon::Search => Icon::Search,
        QuickIcon::Star => Icon::Bookmark,
        QuickIcon::Book => Icon::Read,
        QuickIcon::Heart => Icon::Heart,
    }
}

fn quick_feed(feed: QuickFeed) -> net::Feed {
    match feed {
        QuickFeed::Newest => net::Feed::Newest,
        QuickFeed::Watched => net::Feed::Watched,
        QuickFeed::Favorites => net::Feed::Favorites,
    }
}

impl Desk {
    pub(super) fn toggle_quick(&mut self) {
        self.hint_open = false;
        self.search_tools = discover::Tools::Closed;
        self.advanced.section = if self.advanced.section == Some(Section::Named) {
            None
        } else {
            Some(Section::Named)
        };
    }
    pub(super) fn select_category(&mut self, bit: Option<u16>) -> bool {
        let p = &mut self.advanced;
        let changed = self
            .catalog
            .select_category(&mut p.filters, &mut p.draft, bit);
        if changed {
            p.error.clear();
        }
        changed
    }
    pub(super) fn switch_search_source(
        &mut self,
        site: Option<Site>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.tab == 1 && self.query.source != site {
            if self.advanced.private() {
                self.query.text.clear();
                self.input.update(cx, |entry, c| entry.set("", w, c));
                let excluded = self.advanced.filters.excluded;
                self.reset_advanced(w, cx);
                self.advanced.filters.excluded = excluded;
                self.advanced.draft.excluded = excluded;
            }
            let p = &mut self.advanced;
            p.lookup = None;
            for filters in [&mut p.filters, &mut p.draft] {
                filters.hash.clear();
                filters.similar = None;
            }
            if site == Some(Site::Nh) && self.feed == net::Feed::Watched {
                self.feed = net::Feed::Newest;
            }
        }
        self.query.source = site;
    }
    pub(super) fn reset_advanced(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.suspend_tab();
        let p = &mut self.advanced;
        p.section = None;
        p.filters = Advanced::default();
        p.set_draft(Advanced::default(), w, cx);
        p.active = None;
        p.edit = None;
        p.pending_delete = None;
        p.tab = false;
        p.icon = QuickIcon::Search;
        p.set(Field::Name, "", w, cx);
    }

    fn checked_filters(&self, cx: &App) -> Result<Advanced, String> {
        if self.advanced.lookup.is_some() {
            return Err("Wait for the file lookup to finish.".into());
        }
        let a = self.advanced.read(cx)?;
        if self.advanced.filters.scope == SearchScope::Notes
            && a.scope != SearchScope::Notes
            && !self.query.text.is_empty()
        {
            return Err("Reset the private search before changing scope.".into());
        }
        if a == Advanced::default() && self.query.is_empty() {
            return Err("Enter a search term or choose at least one filter.".into());
        }
        let mut errors = vec![];
        for site in Site::ALL {
            if self.query.source.is_some_and(|s| s != site) {
                continue;
            }
            match compile(site, self.feed, &self.query, &a) {
                Ok(_) => return Ok(a),
                Err(e) => errors.push(format!("{}: {e}", site.name())),
            }
        }
        Err(if errors.is_empty() {
            "Choose an online source.".into()
        } else {
            errors.join(" · ")
        })
    }

    fn apply_filters(&mut self) {
        self.advanced.section = None;
        self.advanced.error.clear();
        self.submit_applied();
    }

    fn choose_lookup(&mut self, upload: Option<Site>, cx: &mut Context<Self>) {
        if self.advanced.lookup.is_some() {
            return;
        }
        let selected = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(match upload {
                Some(site) => format!("Upload image to {}", site.name()).into(),
                None => "Choose a file or image for exact lookup".into(),
            }),
        });
        self.advanced.error.clear();
        self.advanced.lookup = Some(cx.spawn(async move |this, cx| {
            let value = match selected.await {
                Ok(Ok(Some(paths))) if !paths.is_empty() => {
                    let work = cx.background_spawn(async move {
                        match upload {
                            Some(site) => upload_for_similarity(site, &paths[0]),
                            None => file_hash(&paths[0]),
                        }
                    });
                    work.await.map(Some).map_err(|e| e.to_string())
                }
                Ok(Ok(_)) => Ok(None),
                _ => Err("Could not open the file picker.".to_string()),
            };
            let _ = this.update(cx, |s, cx| {
                s.advanced.lookup = None;
                match value {
                    Ok(Some(_)) if upload.is_some() && upload != s.query.source => {
                        s.advanced.error = "Source changed. Image lookup discarded.".into()
                    }
                    Ok(Some(hash)) => {
                        s.advanced.draft.hash = hash;
                        s.advanced.draft.similar = upload;
                    }
                    Ok(None) => {}
                    Err(err) => s.advanced.error = err,
                }
                cx.notify();
            });
        }));
    }

    pub(super) fn load_translations(&mut self, update: bool, cx: &mut Context<Self>) {
        if self.advanced.loading {
            return;
        }
        self.advanced.loading = true;
        self.advanced.attempted = true;
        self.advanced.error.clear();
        let path = root().join("tag-translations.json");
        let task = cx.background_spawn(async move {
            if update {
                Translations::update(&path)
            } else {
                Translations::load(&path)
            }
        });
        cx.spawn(async move |this,cx|{
            let result=task.await;
            let _=this.update(cx,|s,cx|{
                s.advanced.loading=false;
                match result {
                    Ok(dict)=>{
                        s.advanced.translations=Some(dict);
                        s.advanced.hints.replace(None);
                        if update {s.status="Chinese tag translations updated.".into();}
                    }
                    Err(_)=>{
                        s.advanced.error=if s.advanced.translations.is_some(){"Update failed. Previous translations are still available."}else{"No translation data available. Choose Update translations to download it."}.into();
                    }
                }
                cx.notify();
            });
        }).detach();
    }

    pub(super) fn advanced_suggestions(&self) -> Vec<(Tag, u8)> {
        if !self.lib.chinese_tags || self.advanced.private() {
            return vec![];
        }
        let Some(dict) = &self.advanced.translations else {
            return vec![];
        };
        let mut cache = self.advanced.hints.borrow_mut();
        if let Some((q, order, hits)) = cache.as_ref()
            && q == &self.query
            && *order == self.lib.chinese_first
        {
            return hits.clone();
        }
        let hits = dict.scores(&self.query, self.lib.chinese_first);
        *cache = Some((self.query.clone(), self.lib.chinese_first, hits.clone()));
        hits
    }

    pub(super) fn history_label(&self, q: &Query) -> String {
        if !self.lib.discovery.translate_history || matches!(q.source, Some(Site::Nh | Site::Local))
        {
            return q.label();
        }
        let Some(dict) = &self.advanced.translations else {
            return q.label();
        };
        let mut display = q.clone();
        for (tag, _) in &mut display.chips {
            if let Some(name) = dict.label(tag) {
                tag.name = format!("{} · {name}", tag.name);
            }
        }
        display.label()
    }

    pub(super) fn tag_label(&self, tag: &Tag) -> String {
        if self.lib.chinese_tags
            && !matches!(self.query.source, Some(Site::Nh | Site::Local))
            && let Some(name) = self
                .advanced
                .translations
                .as_ref()
                .and_then(|d| d.label(tag))
        {
            return format!("{} · {name}", tag.name);
        }
        tag.name.clone()
    }

    fn suspend_tab(&mut self) {
        let session = self.search_pool.session();
        let p = &mut self.advanced;
        p.tabs.retain(|_, tab| tab.session == session);
        if let Some(old) = p.active.take()
            && !p.private()
            && self.lib.quick_searches.iter().any(|item| {
                item.tab
                    && item.name == old
                    && item.query == self.query
                    && item.filters == p.filters
                    && quick_feed(item.feed) == self.feed
            })
            && let Some(catalog) = self.catalog.suspend()
        {
            p.tabs.insert(
                old,
                TabResults {
                    session,
                    catalog,
                    shelf: std::mem::take(&mut self.shelves[1]),
                },
            );
        }
    }
    fn quick_select(&mut self, name: &str, edit: bool, w: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self
            .lib
            .quick_searches
            .iter()
            .find(|q| q.name == name)
            .cloned()
        else {
            return;
        };
        if item.filters.scope == SearchScope::Notes || !item.query.public_terms() {
            self.status = "Private searches cannot be replayed. Remove this saved search.".into();
            return;
        }
        self.suspend_tab();
        let p = &mut self.advanced;
        p.pending_delete = None;
        p.active = item.tab.then(|| item.name.clone());
        p.edit = edit.then(|| item.name.clone());
        p.tab = item.tab;
        p.icon = item.icon;
        p.set(Field::Name, if edit { &item.name } else { "" }, w, cx);
        p.filters = item.filters.clone();
        p.set_draft(item.filters, w, cx);
        self.feed = quick_feed(item.feed);
        self.restore_query(item.query, w, cx);
        if edit {
            self.advanced.section = Some(Section::Terms);
        } else {
            self.advanced.section = None;
            if let Some(tab) = self.advanced.tabs.remove(name) {
                for job in self.catalog.resume(tab.catalog) {
                    self.send_request(job);
                }
                self.shelves[1] = tab.shelf;
                self.shelves[1].dirty = true;
            } else {
                self.search();
            }
        }
    }

    fn save_quick_search(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.advanced.private() {
            self.advanced.error = "Private notes cannot be saved.".into();
            return;
        }
        let filters = match self.checked_filters(cx) {
            Ok(a) => a,
            Err(e) => {
                self.advanced.error = e;
                return;
            }
        };
        let p = &mut self.advanced;
        let feed = match self.feed {
            net::Feed::Newest => QuickFeed::Newest,
            net::Feed::Watched => QuickFeed::Watched,
            net::Feed::Favorites => QuickFeed::Favorites,
            _ => {
                p.error = "Choose Newest, Watched or Favorites for a saved configuration.".into();
                return;
            }
        };
        let name = p.value(Field::Name, cx);
        let item = QuickSearch {
            name: name.clone(),
            query: self.query.clone(),
            filters,
            feed,
            tab: p.tab,
            icon: p.icon,
        };
        let index = p
            .edit
            .as_ref()
            .and_then(|name| self.lib.quick_searches.iter().position(|q| q.name == *name));
        if let Err(e) = self.lib.store_quick(index, item) {
            p.error = e.into();
            return;
        }
        if let Some(old) = p.edit.take() {
            p.tabs.remove(&old);
            if p.active.as_ref() == Some(&old) {
                p.active = None;
            }
        }
        p.set(Field::Name, "", w, cx);
        p.error.clear();
        self.status = format!("Saved {name}.");
        self.save();
    }

    fn advance_field(&self, field: Field) -> Div {
        let label = FIELDS[field as usize];
        column()
            .w(px(156.))
            .gap(px(4.))
            .child(meta(label, self.theme()))
            .child(self.advanced.fields[field as usize].clone())
    }

    fn filter_choice(
        &self,
        cx: &Context<Self>,
        id: impl Into<SharedString>,
        text: impl Caption,
        on: bool,
        change: impl Fn(&mut Advanced) + 'static,
    ) -> AnyElement {
        self.button(cx, id, selected(on), text, move |s, _, _| {
            s.advanced.error.clear();
            change(&mut s.advanced.draft);
        })
    }

    fn term_filters(&self, cx: &Context<Self>) -> Div {
        let a = &self.advanced.draft;
        let mut scopes = row().flex_wrap();
        for (scope, label) in [
            (SearchScope::Anywhere, "Anywhere"),
            (SearchScope::Title, "Title"),
            (SearchScope::Description, "Description"),
            (SearchScope::Tags, "Tags"),
            (SearchScope::Uploader, "Uploader"),
            (SearchScope::Notes, "Favorite note"),
        ] {
            scopes = scopes.child(self.button(
                cx,
                format!("scope-{scope:?}"),
                selected(a.scope == scope),
                label,
                move |s, w, c| {
                    if (s.advanced.draft.scope == SearchScope::Notes)
                        != (scope == SearchScope::Notes)
                    {
                        s.query.text.clear();
                        s.input.update(c, |input, c| input.set("", w, c));
                        s.query_changed();
                        s.advanced.filters.scope = SearchScope::Anywhere;
                    }
                    s.advanced.error.clear();
                    let d = &mut s.advanced.draft;
                    d.scope = scope;
                    if scope != SearchScope::Tags {
                        d.exact = false;
                        d.power = TagPower::Active;
                        d.namespace.clear();
                    }
                },
            ));
        }
        scopes = scopes.child(self.filter_choice(
            cx,
            "scope-exclude",
            "Exclude phrase",
            a.exclude,
            |d| d.exclude = !d.exclude,
        ));
        let mut panel = column()
            .gap_2()
            .child(meta(
                "Match the search bar text as one phrase in a selected field. Chips stay exact.",
                self.theme(),
            ))
            .child(scopes);
        if a.scope == SearchScope::Tags {
            let mut tags = row()
                .flex_wrap()
                .child(self.advance_field(Field::Namespace))
                .child(
                    self.filter_choice(cx, "scope-exact", "Exact tag", a.exact, |d| {
                        d.exact = !d.exact
                    }),
                );
            for (power, label) in [
                (TagPower::Active, "Active"),
                (TagPower::Weak, "Low power"),
                (TagPower::Downvoted, "Include downvoted"),
            ] {
                tags = tags.child(self.filter_choice(
                    cx,
                    format!("power-{power:?}"),
                    label,
                    a.power == power,
                    move |d| d.power = power,
                ));
            }
            panel=panel.child(tags).child(meta("Use artist, group, character or another source namespace. Leave blank for any tag. nhentai needs exact tags.",self.theme()));
        }
        panel = panel.child(
            row()
                .flex_wrap()
                .child(self.advance_field(Field::Language))
                .child(self.advance_field(Field::From))
                .child(self.advance_field(Field::To)),
        );
        let mut inherit = row().flex_wrap().child(meta("Follow a tag", self.theme()));
        for (mode, label) in [
            (Inherit::None, "Tag only"),
            (Inherit::Filters, "Keep filters"),
            (Inherit::All, "Keep query and filters"),
        ] {
            inherit = inherit.child(self.button(
                cx,
                format!("inherit-{mode:?}"),
                selected(self.lib.discovery.inherit == mode),
                label,
                move |s, _, _| {
                    s.lib.discovery.inherit = mode;
                    s.save();
                },
            ));
        }
        panel = panel.child(inherit);
        let mut order = row().flex_wrap().child(meta("Order", self.theme()));
        for (sort, label) in [
            (SearchOrder::Default, "Source default"),
            (SearchOrder::Published, "Published"),
            (SearchOrder::Favorited, "Favorited"),
            (SearchOrder::Popular, "Popular"),
            (SearchOrder::Today, "Today"),
            (SearchOrder::Week, "Week"),
            (SearchOrder::Month, "Month"),
        ] {
            order = order.child(self.filter_choice(
                cx,
                format!("filter-order-{sort:?}"),
                label,
                a.order == sort,
                move |d| d.order = sort,
            ));
        }
        panel = panel.child(order);
        if self.feed == net::Feed::Favorites
            || a.favorite_category.is_some()
            || a.scope == SearchScope::Notes
        {
            let mut categories = row()
                .flex_wrap()
                .child(meta("Remote category", self.theme()))
                .child(self.filter_choice(
                    cx,
                    "fav-all",
                    "All",
                    a.favorite_category.is_none(),
                    |d| d.favorite_category = None,
                ));
            for i in 0..10 {
                categories = categories.child(self.filter_choice(
                    cx,
                    format!("fav-filter-{i}"),
                    i.to_string(),
                    a.favorite_category == Some(i),
                    move |d| d.favorite_category = Some(i),
                ));
            }
            panel=panel.child(categories).child(meta("Notes require one E-Hentai or ExHentai source. Published and Favorited change the source’s Favorites order.",self.theme()));
        }
        panel
    }

    fn gallery_filters(&self, cx: &Context<Self>) -> Div {
        let t = self.theme();
        let a = &self.advanced.draft;
        let mut rating =
            row()
                .flex_wrap()
                .child(meta("Minimum rating", t))
                .child(
                    self.filter_choice(cx, "stars-any", "Any", a.rating.is_none(), |d| {
                        d.rating = None
                    }),
                );
        for i in 2..=5 {
            rating = rating.child(self.filter_choice(
                cx,
                format!("stars-{i}"),
                format!("{i} stars"),
                a.rating == Some(i),
                move |d| d.rating = Some(i),
            ));
        }
        let flags = row()
            .flex_wrap()
            .child(
                self.filter_choice(cx, "filter-torrent", "Has torrents", a.torrent, |d| {
                    d.torrent = !d.torrent
                }),
            )
            .child(
                self.filter_choice(cx, "filter-expunged", "Expunged only", a.expunged, |d| {
                    d.expunged = !d.expunged
                }),
            );
        let overrides = row()
            .flex_wrap()
            .child(meta("Ignore provider filters for", t))
            .child(
                self.filter_choice(cx, "ignore-language", "Language", a.ignore_language, |d| {
                    d.ignore_language = !d.ignore_language
                }),
            )
            .child(
                self.filter_choice(cx, "ignore-tags", "Tags", a.ignore_tags, |d| {
                    d.ignore_tags = !d.ignore_tags
                }),
            )
            .child(
                self.filter_choice(cx, "ignore-uploader", "Uploader", a.ignore_uploader, |d| {
                    d.ignore_uploader = !d.ignore_uploader
                }),
            );
        let mut lookup = row().flex_wrap();
        if self.advanced.lookup.is_some() {
            lookup = lookup.child(meta("Looking up file…", t));
        } else {
            lookup = lookup.child(self.button(
                cx,
                "lookup",
                ButtonKind::Secondary,
                "Exact file or image",
                |s, _, cx| s.choose_lookup(None, cx),
            ));
            if let Some(site @ (Site::Eh | Site::Ex)) = self.query.source
                && self.feed == net::Feed::Newest
            {
                lookup = lookup.child(self.button(
                    cx,
                    "lookup-similar",
                    ButtonKind::Secondary,
                    format!("Upload image to {} for similar results", site.name()),
                    move |s, _, cx| s.choose_lookup(Some(site), cx),
                ));
            }
        }
        if !a.hash.is_empty() {
            lookup = lookup
                .child(meta(
                    format!(
                        "{} · {}…",
                        if a.similar.is_some() {
                            "Similar"
                        } else {
                            "SHA-1"
                        },
                        a.hash.chars().take(10).collect::<String>()
                    ),
                    t,
                ))
                .child(self.button(
                    cx,
                    "remove-lookup",
                    ButtonKind::Quiet,
                    "Remove file",
                    |s, _, _| {
                        s.advanced.draft.hash.clear();
                        s.advanced.draft.similar = None;
                    },
                ));
        }
        column()
            .gap_2()
            .child(rating)
            .child(flags)
            .child(overrides)
            .child(lookup)
            .child(meta(
                "Exact lookup sends only the SHA-1 hash. For similar images, choose Newest and one EH or Ex source. Your selected image will be uploaded.",
                t,
            ))
    }

    fn named_searches(&self, cx: &Context<Self>) -> Div {
        let t = self.theme();
        let p = &self.advanced;
        let mut form = row()
            .flex_wrap()
            .child(self.advance_field(Field::Name))
            .child(self.button(
                cx,
                "pin-search",
                selected(p.tab),
                "Show as tab",
                |s, _, _| s.advanced.tab = !s.advanced.tab,
            ));
        if p.tab {
            for (icon, label) in [
                (QuickIcon::Search, "Search"),
                (QuickIcon::Star, "Bookmark"),
                (QuickIcon::Book, "Book"),
                (QuickIcon::Heart, "Heart"),
            ] {
                form = form.child(
                    div()
                        .rounded(px(4.))
                        .when(p.icon == icon, |d| d.bg(rgb(t.selection)))
                        .child(self.icon_button(
                            cx,
                            format!("quick-icon-{icon:?}"),
                            quick_icon(icon),
                            label,
                            move |s, _, _| s.advanced.icon = icon,
                        )),
                );
            }
        }
        form = form.child(self.button(
            cx,
            "save-configuration",
            ButtonKind::Primary,
            if p.edit.is_some() {
                "Update search"
            } else {
                "Save new search"
            },
            Self::save_quick_search,
        ));
        if let Some(name) = &p.edit {
            form = form.child(self.button(
                cx,
                "cancel-configuration",
                ButtonKind::Quiet,
                format!("Stop editing {name}"),
                |s, w, cx| {
                    s.advanced.edit = None;
                    s.advanced.set(Field::Name, "", w, cx);
                },
            ));
        }
        let mut panel = column()
            .gap_2()
            .child(meta(
                "Save the current source, feed, draft filters and signed terms together.",
                t,
            ))
            .child(form);
        for (i, item) in self.lib.quick_searches.iter().enumerate() {
            let name = item.name.clone();
            let mut controls = row()
                .flex_wrap()
                .child(self.button(
                    cx,
                    format!("quick-open-{name}"),
                    selected(p.active.as_ref() == Some(&name)),
                    name.clone(),
                    {
                        let name = name.clone();
                        move |s, w, cx| s.quick_select(&name, false, w, cx)
                    },
                ))
                .child(self.button(
                    cx,
                    format!("quick-edit-{name}"),
                    ButtonKind::Quiet,
                    "Edit",
                    {
                        let name = name.clone();
                        move |s, w, cx| s.quick_select(&name, true, w, cx)
                    },
                ));
            for (up, icon, label) in [
                (true, Icon::Up, "Move up"),
                (false, Icon::Down, "Move down"),
            ] {
                if (up && i == 0) || (!up && i + 1 == self.lib.quick_searches.len()) {
                    continue;
                }
                let key = name.clone();
                controls = controls.child(self.icon_button(
                    cx,
                    format!("move-{up}-{name}"),
                    icon,
                    format!("{label} · {name}"),
                    move |s, _, _| {
                        if let Some(ix) = s.lib.quick_searches.iter().position(|q| q.name == key)
                            && let Some(j) = ix.checked_add_signed(if up { -1 } else { 1 })
                            && j < s.lib.quick_searches.len()
                        {
                            s.lib.quick_searches.swap(ix, j);
                            s.save();
                        }
                    },
                ));
            }
            let armed = p.pending_delete.as_ref() == Some(&name);
            if armed {
                controls = controls.child(self.button(
                    cx,
                    format!("keep-{name}"),
                    ButtonKind::Quiet,
                    "Keep",
                    |s, _, _| s.advanced.pending_delete = None,
                ));
            }
            controls = controls.child(self.button(
                cx,
                format!("delete-quick-{name}"),
                if armed {
                    ButtonKind::Danger
                } else {
                    ButtonKind::Quiet
                },
                if armed { "Confirm removal" } else { "Remove" },
                move |s, _, _| {
                    if s.advanced.pending_delete.as_ref() != Some(&name) {
                        s.advanced.pending_delete = Some(name.clone());
                        return;
                    }
                    s.lib.quick_searches.retain(|q| q.name != name);
                    s.advanced.pending_delete = None;
                    s.advanced.tabs.remove(&name);
                    if s.advanced.active.as_ref() == Some(&name) {
                        s.advanced.active = None;
                    }
                    if s.advanced.edit.as_ref() == Some(&name) {
                        s.advanced.edit = None;
                    }
                    s.save();
                },
            ));
            let summary = if item.filters.scope == SearchScope::Notes {
                "Private favorite note".to_owned()
            } else {
                item.query.label()
            };
            panel = panel.child(controls).child(meta(summary, t).truncate());
        }
        panel
    }

    fn translation_tools(&self, cx: &Context<Self>) -> Div {
        let mut tools = row()
            .flex_wrap()
            .child(self.button(
                cx,
                "chinese-tags",
                selected(self.lib.chinese_tags),
                "Chinese tags",
                |s, _, cx| {
                    s.lib.chinese_tags = !s.lib.chinese_tags;
                    if s.lib.chinese_tags && s.advanced.translations.is_none() {
                        s.load_translations(true, cx);
                    }
                    s.save();
                },
            ))
            .child(self.button(
                cx,
                "chinese-first",
                selected(self.lib.chinese_first),
                "Prefer Chinese matches",
                |s, _, _| {
                    s.lib.chinese_first = !s.lib.chinese_first;
                    s.save();
                },
            ));
        if self.advanced.loading {
            tools = tools.child(meta("Loading translations…", self.theme()));
        } else {
            tools = tools.child(self.button(
                cx,
                "update-chinese",
                ButtonKind::Secondary,
                "Update translations",
                |s, _, cx| s.load_translations(true, cx),
            ));
        }
        column().gap_2().child(tools).child(meta("EhTagTranslation · Search by translated names on E-Hentai and ExHentai. Exact matches always come first.",self.theme()))
    }

    pub(super) fn render_advanced(&mut self, cx: &mut Context<Self>) -> AnyElement {
        if (self.lib.chinese_tags || self.lib.discovery.translate_history)
            && !self.advanced.attempted
        {
            self.load_translations(false, cx);
        }
        let p = &self.advanced;
        let t = self.theme();
        let active = p.filters
            != Advanced {
                excluded: p.filters.excluded,
                ..Default::default()
            };
        let mut bar = row().flex_shrink_0().child(self.button(
            cx,
            "advanced",
            selected(p.section.is_some() || active),
            if active {
                "Filters applied"
            } else {
                "Advanced"
            },
            |s, _, _| {
                let p = &mut s.advanced;
                p.section = if p.section.is_some() {
                    None
                } else {
                    Some(Section::Terms)
                };
            },
        ));
        bar = bar.child(self.button(
            cx,
            "quick-configs",
            selected(p.section == Some(Section::Named)),
            "Quick searches",
            |s, _, _| s.toggle_quick(),
        ));
        for item in self.lib.quick_searches.iter().filter(|q| q.tab) {
            let key = item.name.clone();
            let on = p.active.as_ref() == Some(&key);
            bar = bar.child(
                self.trigger(
                    format!("saved-tab-{key}"),
                    key.clone(),
                    cx,
                    move |s, w, cx| s.quick_select(&key, false, w, cx),
                )
                .aria_selected(on)
                .flex()
                .gap_1()
                .items_center()
                .h(px(32.))
                .max_w(px(180.))
                .px_2()
                .rounded(px(4.))
                .when(on, |d| d.bg(rgb(t.selection)))
                .hover(move |d| d.bg(rgb(t.surface_2)))
                .child(quick_icon(item.icon).draw(16., if on { t.info } else { t.ink }))
                .child(div().truncate().child(item.name.clone())),
            );
        }
        let mut tabs = row().w_full().gap_1().flex_shrink_0().child(
            div()
                .id("search-tabs")
                .min_w_0()
                .flex_1()
                .overflow_x_scroll()
                .child(bar),
        );
        if self.compact_search() {
            tabs = self.search_icons(tabs, cx);
        }
        let mut result = column().w_full().child(tabs);
        if let Some(section) = p.section {
            let mut nav = row().flex_wrap();
            for (tab, label) in [
                (Section::Terms, "Scope"),
                (Section::Gallery, "EH / Ex"),
                (Section::Numeric, "nhentai"),
                (Section::Named, "Saved"),
                (Section::Chinese, "Translations"),
            ] {
                nav = nav.child(self.button(
                    cx,
                    format!("filters-{tab:?}"),
                    selected(section == tab),
                    label,
                    move |s, _, _| {
                        s.advanced.section = Some(tab);
                        s.advanced.error.clear();
                    },
                ));
            }
            let body=match section {
                Section::Terms=>self.term_filters(cx),
                Section::Gallery=>self.gallery_filters(cx),
                Section::Numeric=>column().gap_2().child(meta("Upload age uses days (7d) or months (1m). Set the result order under Scope.",t)).child(row().flex_wrap().child(self.advance_field(Field::MinFavorites)).child(self.advance_field(Field::MaxFavorites)).child(self.advance_field(Field::Newer)).child(self.advance_field(Field::Older))),
                Section::Named=>self.named_searches(cx),
                Section::Chinese=>self.translation_tools(cx),
            };
            let mut actions = row()
                .flex_wrap()
                .child(self.button(
                    cx,
                    "apply-filters",
                    ButtonKind::Primary,
                    "Apply and search",
                    |s, _, cx| match s.checked_filters(cx) {
                        Ok(a) => {
                            s.advanced.filters = a;
                            s.apply_filters();
                        }
                        Err(e) => s.advanced.error = e,
                    },
                ))
                .child(self.button(
                    cx,
                    "reset-filters",
                    ButtonKind::Secondary,
                    "Reset filters",
                    |s, w, cx| {
                        if s.advanced.private() {
                            s.query.text.clear();
                            s.input.update(cx, |input, cx| input.set("", w, cx));
                        }
                        s.reset_advanced(w, cx);
                        s.query_changed();
                    },
                ));
            if p.edit.is_some() && section != Section::Named {
                actions = actions.child(self.button(
                    cx,
                    "back-to-config",
                    ButtonKind::Quiet,
                    "Edit saved search",
                    |s, _, _| s.advanced.section = Some(Section::Named),
                ));
            }
            let mut inside = column()
                .gap_2()
                .p(px(8.))
                .child(nav)
                .child(body)
                .child(actions);
            if !p.error.is_empty() {
                inside = inside.child(meta(p.error.clone(), t).text_color(rgb(t.danger)));
            }
            let height = (self.viewport.1 * 0.32).clamp(88., 336.);
            result = result.child(
                div()
                    .id(format!("advanced-body-{section:?}"))
                    .bg(rgb(t.surface_1))
                    .max_h(px(height))
                    .overflow_y_scroll()
                    .child(inside),
            );
        }
        result.into_any_element()
    }
}
