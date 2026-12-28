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

struct StepperSpec {
    prefix: &'static str,
    label: &'static str,
    display: String,
    small: i32,
    big: i32,
    has_value: bool,
}

type TranslatedHints = (Query, bool, Vec<(Tag, u8)>);
struct TabResults {
    session: u64,
    catalog: Catalog,
    shelf: collections::Shelf,
}

pub(super) struct Panel {
    pub(super) filters: Advanced,
    pub(super) browse: discover::Browse,
    pub(super) draft: Advanced,
    name_input: Entity<input::TextInput>,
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
    pub(super) error: String,
}

impl Panel {
    pub(super) fn new(cx: &mut App) -> Self {
        Self {
            filters: Advanced::default(),
            browse: discover::Browse::new(cx),
            draft: Advanced::default(),
            name_input: input::create(cx, "Search name"),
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

    pub(super) fn is_open(&self) -> bool {
        self.section.is_some()
    }

    fn name_value(&self, cx: &App) -> String {
        self.name_input.read(cx).content.trim().to_owned()
    }

    fn set_name(&self, value: &str, w: &Window, cx: &mut App) {
        self.name_input
            .update(cx, |entry, cx| entry.set(value, w, cx));
    }

    pub(super) fn set_draft(&mut self, a: Advanced, _w: &Window, _cx: &mut App) {
        self.lookup = None;
        self.error.clear();
        self.draft = a;
    }

    fn read(&self) -> Advanced {
        let mut a = self.draft.clone();
        a.language.clear();
        if a.scope != SearchScope::Tags {
            a.namespace.clear();
            a.exact = false;
            a.power = TagPower::Active;
        }
        a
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

fn parse_age(raw: &str) -> Option<(u32, char)> {
    let trimmed = raw.trim();
    let unit = trimmed.chars().last().filter(|u| matches!(u, 'd' | 'm'))?;
    let count = trimmed[..trimmed.len() - 1]
        .parse::<u32>()
        .ok()
        .filter(|&n| n > 0)?;
    Some((count, unit))
}

fn step_age(current: &str, delta: i32) -> String {
    match parse_age(current) {
        Some((n, unit)) => {
            let next = (n as i32 + delta).max(0) as u32;
            if next == 0 {
                String::new()
            } else {
                format!("{next}{unit}")
            }
        }
        None if delta > 0 => format!("{}d", delta as u32),
        None => String::new(),
    }
}

fn set_age_unit(current: &str, unit: char) -> String {
    match parse_age(current) {
        Some((n, _)) => format!("{n}{unit}"),
        None => format!("1{unit}"),
    }
}

fn step_opt(current: Option<u32>, delta: i32, min_val: u32) -> Option<u32> {
    let base = current.unwrap_or(0) as i32;
    let next = base + delta;
    if next < min_val as i32 {
        None
    } else {
        Some(next as u32)
    }
}

impl Desk {
    pub(super) fn toggle_advanced(&mut self) {
        self.hint_open = false;
        self.search_tools = discover::Tools::Closed;
        self.advanced.section = if self.advanced.section.is_some() {
            None
        } else {
            Some(Section::Terms)
        };
    }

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
                if site == Some(Site::Nh) && filters.language_status == LanguageStatus::Rewrite {
                    filters.language_status = LanguageStatus::Any;
                }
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
        p.set_name("", w, cx);
    }

    fn checked_filters(&self) -> Result<Advanced, String> {
        if self.advanced.lookup.is_some() {
            return Err("Wait for the file lookup to finish.".into());
        }
        let a = self.advanced.read();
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
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |s, cx| {
                s.advanced.loading = false;
                match result {
                    Ok(dict) => {
                        s.advanced.translations = Some(dict);
                        s.advanced.hints.replace(None);
                        if update {
                            s.status = "Chinese tag translations updated.".into();
                        }
                    }
                    Err(_) => {
                        s.advanced.error = if s.advanced.translations.is_some() {
                            "Update failed. Previous translations are still available."
                        } else {
                            "No translation data available. Choose Update translations to download it."
                        }
                        .into();
                    }
                }
                cx.notify();
            });
        })
        .detach();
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
        p.set_name(if edit { &item.name } else { "" }, w, cx);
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
        let filters = match self.checked_filters() {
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
        let name = p.name_value(cx);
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
        p.set_name("", w, cx);
        p.error.clear();
        self.status = format!("Saved {name}.");
        self.save();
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

    fn stepper_group(
        &self,
        cx: &Context<Self>,
        spec: StepperSpec,
        step: impl Fn(&mut Advanced, i32) + Clone + 'static,
        clear: impl Fn(&mut Advanced) + 'static,
    ) -> Div {
        let StepperSpec {
            prefix,
            label,
            display,
            small,
            big,
            has_value,
        } = spec;
        let t = self.theme();
        let s1 = step.clone();
        let s2 = step.clone();
        let s3 = step.clone();
        let s4 = step;
        let mut bar = row()
            .gap(px(4.))
            .child(section_kicker(label, t).w(px(76.)).flex_shrink_0())
            .child(self.button(
                cx,
                format!("{prefix}-dec-big"),
                ButtonKind::Quiet,
                format!("−{big}"),
                move |s, _, _| {
                    s.advanced.error.clear();
                    s1(&mut s.advanced.draft, -big);
                },
            ))
            .child(self.button(
                cx,
                format!("{prefix}-dec"),
                ButtonKind::Quiet,
                format!("−{small}"),
                move |s, _, _| {
                    s.advanced.error.clear();
                    s2(&mut s.advanced.draft, -small);
                },
            ))
            .child(
                div()
                    .min_w(px(64.))
                    .h(px(30.))
                    .px(px(8.))
                    .rounded(px(6.))
                    .bg(rgb(t.surface_2))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(folio_num(display, 12.)),
            )
            .child(self.button(
                cx,
                format!("{prefix}-inc"),
                ButtonKind::Quiet,
                format!("+{small}"),
                move |s, _, _| {
                    s.advanced.error.clear();
                    s3(&mut s.advanced.draft, small);
                },
            ))
            .child(self.button(
                cx,
                format!("{prefix}-inc-big"),
                ButtonKind::Quiet,
                format!("+{big}"),
                move |s, _, _| {
                    s.advanced.error.clear();
                    s4(&mut s.advanced.draft, big);
                },
            ));
        if has_value {
            bar = bar.child(self.button(
                cx,
                format!("{prefix}-clear"),
                ButtonKind::Quiet,
                "Clear",
                move |s, _, _| {
                    s.advanced.error.clear();
                    clear(&mut s.advanced.draft);
                },
            ));
        }
        bar
    }

    fn age_stepper(
        &self,
        cx: &Context<Self>,
        prefix: &str,
        label: &'static str,
        current: &str,
        is_newer: bool,
    ) -> Div {
        let t = self.theme();
        let parsed = parse_age(current);
        let display = parsed
            .map(|(n, u)| format!("{n}{u}"))
            .unwrap_or_else(|| "Any".into());
        let current_unit = parsed.map(|(_, u)| u).unwrap_or('d');
        let update = move |a: &mut Advanced, delta: i32| {
            let slot = if is_newer { &mut a.newer } else { &mut a.older };
            *slot = step_age(slot, delta);
        };
        let mut bar = row()
            .flex_wrap()
            .gap(px(4.))
            .child(section_kicker(label, t).w(px(82.)).flex_shrink_0())
            .child(self.button(
                cx,
                format!("{prefix}-dec-10"),
                ButtonKind::Quiet,
                "−10",
                move |s, _, _| {
                    s.advanced.error.clear();
                    update(&mut s.advanced.draft, -10);
                },
            ))
            .child(self.button(
                cx,
                format!("{prefix}-dec-1"),
                ButtonKind::Quiet,
                "−1",
                move |s, _, _| {
                    s.advanced.error.clear();
                    update(&mut s.advanced.draft, -1);
                },
            ))
            .child(
                div()
                    .min_w(px(56.))
                    .h(px(30.))
                    .px(px(8.))
                    .rounded(px(6.))
                    .bg(rgb(t.surface_2))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(folio_num(display, 12.)),
            )
            .child(self.button(
                cx,
                format!("{prefix}-inc-1"),
                ButtonKind::Quiet,
                "+1",
                move |s, _, _| {
                    s.advanced.error.clear();
                    update(&mut s.advanced.draft, 1);
                },
            ))
            .child(self.button(
                cx,
                format!("{prefix}-inc-10"),
                ButtonKind::Quiet,
                "+10",
                move |s, _, _| {
                    s.advanced.error.clear();
                    update(&mut s.advanced.draft, 10);
                },
            ));
        for (unit, caption) in [('d', "Days"), ('m', "Months")] {
            bar = bar.child(self.button(
                cx,
                format!("{prefix}-unit-{unit}"),
                selected(parsed.is_some() && current_unit == unit),
                caption,
                move |s, _, _| {
                    s.advanced.error.clear();
                    let slot = if is_newer {
                        &mut s.advanced.draft.newer
                    } else {
                        &mut s.advanced.draft.older
                    };
                    *slot = set_age_unit(slot, unit);
                },
            ));
        }
        if parsed.is_some() {
            bar = bar.child(self.button(
                cx,
                format!("{prefix}-clear"),
                ButtonKind::Quiet,
                "Clear",
                move |s, _, _| {
                    s.advanced.error.clear();
                    if is_newer {
                        s.advanced.draft.newer.clear();
                    } else {
                        s.advanced.draft.older.clear();
                    }
                },
            ));
        }
        bar
    }

    fn term_filters(&self, cx: &Context<Self>) -> Div {
        let t = self.theme();
        let a = &self.advanced.draft;
        let nh_only = self.query.source == Some(Site::Nh);
        let mut scopes = row().flex_wrap().gap(px(6.));
        for (scope, label) in [
            (SearchScope::Anywhere, "Anywhere"),
            (SearchScope::Title, "Title"),
            (SearchScope::Tags, "Tags"),
            (SearchScope::Description, "Description"),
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
            .gap(px(10.))
            .child(section_kicker("QUERY SCOPE", t))
            .child(scopes);
        if a.scope == SearchScope::Tags {
            let mut ns_row = row().flex_wrap().gap(px(4.)).child(self.filter_choice(
                cx,
                "adv-ns-any",
                "Any namespace",
                a.namespace.is_empty(),
                |d| d.namespace.clear(),
            ));
            for &(slug, label) in namespaces_for(self.query.source) {
                let on = a.namespace == slug;
                let (fg, bg, border) = t.tag_colors(slug);
                ns_row = ns_row.child(
                    self.trigger(format!("adv-ns-{slug}"), label, cx, move |s, _, _| {
                        s.advanced.error.clear();
                        s.advanced.draft.namespace = if s.advanced.draft.namespace == slug {
                            String::new()
                        } else {
                            slug.to_owned()
                        };
                    })
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .h(px(28.))
                    .px(px(8.))
                    .rounded(px(6.))
                    .bg(rgb(if on { bg } else { t.surface_2 }))
                    .border_1()
                    .border_color(rgb(if on { border } else { t.rule }))
                    .text_color(rgb(if on { fg } else { t.ink }))
                    .text_size(px(12.))
                    .when(on, |d| {
                        d.aria_selected(true).font_weight(FontWeight::SEMIBOLD)
                    })
                    .hover(move |d| d.bg(rgb(bg)).text_color(rgb(fg)))
                    .child(div().size(px(6.)).rounded_full().bg(rgb(fg)))
                    .child(label),
                );
            }
            let mut tag_opts = row().flex_wrap().gap(px(6.)).child(self.filter_choice(
                cx,
                "scope-exact",
                "Exact match",
                a.exact,
                |d| d.exact = !d.exact,
            ));
            for (power, label) in [
                (TagPower::Active, "Active"),
                (TagPower::Weak, "Weak"),
                (TagPower::Downvoted, "Downvoted"),
            ] {
                tag_opts = tag_opts.child(self.filter_choice(
                    cx,
                    format!("power-{power:?}"),
                    label,
                    a.power == power,
                    move |d| d.power = power,
                ));
            }
            panel = panel
                .child(section_kicker("NAMESPACE & TAG POWER", t))
                .child(ns_row)
                .child(tag_opts);
        }
        let langs = a.effective_languages();
        let lang_summary = if langs.is_empty() {
            "Any language".to_owned()
        } else {
            langs
                .iter()
                .map(|l| language_label(l))
                .collect::<Vec<_>>()
                .join(", ")
        };
        let mut lang_bar = row()
            .flex_wrap()
            .gap(px(6.))
            .child(meta(lang_summary, t).text_color(rgb(t.ink)))
            .child(self.button(
                cx,
                "adv-open-languages",
                ButtonKind::Secondary,
                "Choose languages…",
                |s, _, _| {
                    s.advanced.section = None;
                    s.open_languages_tool();
                },
            ));
        for status in LanguageStatus::ALL {
            if nh_only && status == LanguageStatus::Rewrite {
                continue;
            }
            lang_bar = lang_bar.child(self.filter_choice(
                cx,
                format!("adv-lang-status-{status:?}"),
                status.label(),
                a.language_status == status,
                move |d| d.language_status = status,
            ));
        }
        if a.has_language_filter() {
            lang_bar =
                lang_bar.child(
                    self.filter_choice(cx, "adv-lang-clear", "Clear", false, |d| {
                        d.clear_languages()
                    }),
                );
        }
        panel = panel
            .child(section_kicker("LANGUAGE & STATUS", t))
            .child(lang_bar);
        let mut inherit = row()
            .flex_wrap()
            .gap(px(6.))
            .child(section_kicker("FOLLOW TAG", t));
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
        panel.child(inherit)
    }

    fn gallery_filters(&self, cx: &Context<Self>) -> Div {
        let t = self.theme();
        let a = &self.advanced.draft;
        let mut categories = row().flex_wrap().gap(px(4.)).child(self.filter_choice(
            cx,
            "adv-cat-all",
            "All",
            a.excluded == 0,
            |d| d.excluded = 0,
        ));
        for &(label, bit) in &CATEGORIES {
            let on = a.category_selected(bit);
            let dot = t.category_color(bit);
            categories = categories.child(
                self.trigger(format!("adv-cat-{bit}"), label, cx, move |s, _, _| {
                    s.advanced.error.clear();
                    s.advanced.draft.toggle_category(bit);
                })
                .flex()
                .items_center()
                .gap(px(6.))
                .h(px(30.))
                .px(px(9.))
                .rounded(px(6.))
                .bg(rgb(if on { t.selection } else { t.surface_2 }))
                .border_1()
                .border_color(rgb(if on { t.focus } else { t.rule }))
                .text_color(rgb(t.ink))
                .text_size(px(12.))
                .when(on, |d| {
                    d.aria_selected(true).font_weight(FontWeight::SEMIBOLD)
                })
                .hover(move |d| d.bg(rgb(t.selection)))
                .child(div().size(px(8.)).rounded_full().bg(rgb(dot)))
                .child(label),
            );
        }
        let mut rating = row().flex_wrap().gap(px(6.)).child(self.filter_choice(
            cx,
            "stars-any",
            "Any",
            a.rating.is_none(),
            |d| d.rating = None,
        ));
        for i in 2..=5 {
            let caption = if i == 5 {
                "5★".to_owned()
            } else {
                format!("{i}★+")
            };
            rating = rating.child(self.filter_choice(
                cx,
                format!("stars-{i}"),
                caption,
                a.rating == Some(i),
                move |d| d.rating = Some(i),
            ));
        }
        let mut page_presets = row().flex_wrap().gap(px(4.));
        for &(label, lo, hi) in PAGE_PRESETS {
            let on = a.min_pages == lo && a.max_pages == hi;
            page_presets = page_presets.child(self.filter_choice(
                cx,
                format!("adv-pages-{lo:?}-{hi:?}"),
                label,
                on,
                move |d| {
                    d.min_pages = lo;
                    d.max_pages = hi;
                },
            ));
        }
        let page_min = self.stepper_group(
            cx,
            StepperSpec {
                prefix: "adv-pmin",
                label: "MIN PAGES",
                display: a
                    .min_pages
                    .map(|n| n.to_string())
                    .unwrap_or_else(|| "Any".into()),
                small: 10,
                big: 50,
                has_value: a.min_pages.is_some(),
            },
            |d, delta| {
                d.min_pages = step_opt(d.min_pages, delta, 1);
                if let (Some(lo), Some(hi)) = (d.min_pages, d.max_pages)
                    && lo > hi
                {
                    d.max_pages = Some(lo);
                }
            },
            |d| d.min_pages = None,
        );
        let page_max = self.stepper_group(
            cx,
            StepperSpec {
                prefix: "adv-pmax",
                label: "MAX PAGES",
                display: a
                    .max_pages
                    .map(|n| n.to_string())
                    .unwrap_or_else(|| "Any".into()),
                small: 10,
                big: 50,
                has_value: a.max_pages.is_some(),
            },
            |d, delta| {
                d.max_pages = step_opt(d.max_pages, delta, 1);
                if let (Some(lo), Some(hi)) = (d.min_pages, d.max_pages)
                    && hi < lo
                {
                    d.min_pages = Some(hi);
                }
            },
            |d| d.max_pages = None,
        );
        let flags = row()
            .flex_wrap()
            .gap(px(6.))
            .child(
                self.filter_choice(cx, "filter-torrent", "Torrents only", a.torrent, |d| {
                    d.torrent = !d.torrent
                }),
            )
            .child(
                self.filter_choice(cx, "filter-expunged", "Show expunged", a.expunged, |d| {
                    d.expunged = !d.expunged
                }),
            )
            .child(self.filter_choice(
                cx,
                "ignore-language",
                "Ignore site language filter",
                a.ignore_language,
                |d| d.ignore_language = !d.ignore_language,
            ))
            .child(self.filter_choice(
                cx,
                "ignore-uploader",
                "Ignore uploader filter",
                a.ignore_uploader,
                |d| d.ignore_uploader = !d.ignore_uploader,
            ))
            .child(self.filter_choice(
                cx,
                "ignore-tags",
                "Ignore tag filter",
                a.ignore_tags,
                |d| d.ignore_tags = !d.ignore_tags,
            ));
        let mut lookup = row().flex_wrap().gap(px(6.));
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
        let mut panel = column()
            .gap(px(10.))
            .child(section_kicker("CATEGORIES", t))
            .child(categories)
            .child(section_kicker("MINIMUM RATING", t))
            .child(rating)
            .child(section_kicker("PAGE RANGE", t))
            .child(page_presets)
            .child(
                row()
                    .flex_wrap()
                    .gap(px(12.))
                    .child(page_min)
                    .child(page_max),
            );
        if !valid_eh_page_range(a.min_pages, a.max_pages) {
            panel = panel.child(
                row()
                    .flex_wrap()
                    .gap(px(8.))
                    .p(px(8.))
                    .rounded(px(6.))
                    .bg(rgb(t.attention_subtle))
                    .child(
                        meta(
                            "E-Hentai requires a wider page span (at least 20 pages or ≤80% ratio).",
                            t,
                        )
                        .text_color(rgb(t.attention)),
                    )
                    .child(self.button(
                        cx,
                        "adv-widen-pages",
                        ButtonKind::Secondary,
                        "Widen range",
                        |s, _, _| {
                            if let Some(lo) = s.advanced.draft.min_pages {
                                let hi = s.advanced.draft.max_pages.unwrap_or(lo);
                                s.advanced.draft.max_pages = Some((lo + 20).max(hi));
                            }
                        },
                    )),
            );
        }
        panel = panel
            .child(section_kicker("PROVIDER OPTIONS", t))
            .child(flags);
        if self.feed == net::Feed::Favorites
            || a.favorite_category.is_some()
            || a.scope == SearchScope::Notes
        {
            let mut favs = row().flex_wrap().gap(px(4.)).child(self.filter_choice(
                cx,
                "fav-all",
                "All",
                a.favorite_category.is_none(),
                |d| d.favorite_category = None,
            ));
            for i in 0..10 {
                favs = favs.child(self.filter_choice(
                    cx,
                    format!("fav-filter-{i}"),
                    i.to_string(),
                    a.favorite_category == Some(i),
                    move |d| d.favorite_category = Some(i),
                ));
            }
            panel = panel
                .child(section_kicker("FAVORITE CATEGORY", t))
                .child(favs);
        }
        panel
            .child(section_kicker("FILE & IMAGE LOOKUP", t))
            .child(lookup)
    }

    fn numeric_filters(&self, cx: &Context<Self>) -> Div {
        let t = self.theme();
        let a = &self.advanced.draft;
        let mut fav_presets = row().flex_wrap().gap(px(4.));
        for &(label, min_val) in FAVORITE_PRESETS {
            let on = a.min_favorites == min_val && a.max_favorites.is_none();
            fav_presets = fav_presets.child(self.filter_choice(
                cx,
                format!("adv-fav-preset-{min_val:?}"),
                label,
                on,
                move |d| {
                    d.min_favorites = min_val;
                    d.max_favorites = None;
                },
            ));
        }
        let fav_min = self.stepper_group(
            cx,
            StepperSpec {
                prefix: "adv-fmin",
                label: "MIN FAVS",
                display: a
                    .min_favorites
                    .map(|n| n.to_string())
                    .unwrap_or_else(|| "Any".into()),
                small: 100,
                big: 500,
                has_value: a.min_favorites.is_some(),
            },
            |d, delta| {
                d.min_favorites = step_opt(d.min_favorites, delta, 1);
                if let (Some(lo), Some(hi)) = (d.min_favorites, d.max_favorites)
                    && lo > hi
                {
                    d.max_favorites = Some(lo);
                }
            },
            |d| d.min_favorites = None,
        );
        let fav_max = self.stepper_group(
            cx,
            StepperSpec {
                prefix: "adv-fmax",
                label: "MAX FAVS",
                display: a
                    .max_favorites
                    .map(|n| n.to_string())
                    .unwrap_or_else(|| "Any".into()),
                small: 100,
                big: 500,
                has_value: a.max_favorites.is_some(),
            },
            |d, delta| {
                d.max_favorites = step_opt(d.max_favorites, delta, 1);
                if let (Some(lo), Some(hi)) = (d.min_favorites, d.max_favorites)
                    && hi < lo
                {
                    d.min_favorites = Some(hi);
                }
            },
            |d| d.max_favorites = None,
        );
        let mut age_presets = row().flex_wrap().gap(px(4.));
        for &(label, spec) in UPLOAD_AGE_PRESETS {
            let on = a.newer == spec && a.older.is_empty();
            age_presets = age_presets.child(self.filter_choice(
                cx,
                format!("adv-age-{spec}"),
                label,
                on,
                move |d| {
                    d.newer = spec.to_owned();
                    d.older.clear();
                },
            ));
        }
        let newer = self.age_stepper(cx, "adv-newer", "NEWER THAN", &a.newer, true);
        let older = self.age_stepper(cx, "adv-older", "OLDER THAN", &a.older, false);
        let mut order = row().flex_wrap().gap(px(4.));
        for (sort, label) in [
            (SearchOrder::Default, "Default"),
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
        column()
            .gap(px(10.))
            .child(section_kicker("FAVORITES", t))
            .child(fav_presets)
            .child(row().flex_wrap().gap(px(12.)).child(fav_min).child(fav_max))
            .child(section_kicker("UPLOAD WINDOW", t))
            .child(age_presets)
            .child(newer)
            .child(older)
            .child(section_kicker("RESULT ORDER", t))
            .child(order)
    }

    fn named_searches(&self, cx: &Context<Self>) -> Div {
        let t = self.theme();
        let p = &self.advanced;
        let name_field = column()
            .w(px(200.))
            .gap(px(4.))
            .child(section_kicker("SEARCH NAME", t))
            .child(p.name_input.clone());
        let mut form = row()
            .flex_wrap()
            .items_end()
            .gap(px(8.))
            .child(name_field)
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
                        .rounded(px(6.))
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
                    s.advanced.set_name("", w, cx);
                },
            ));
        }
        let mut panel = column()
            .gap(px(10.))
            .child(meta(
                "Save the current source, feed, draft filters and signed terms together.",
                t,
            ))
            .child(form);
        for (i, item) in self.lib.quick_searches.iter().enumerate() {
            let name = item.name.clone();
            let mut controls = row()
                .flex_wrap()
                .gap(px(6.))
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
            panel = panel.child(
                column()
                    .gap(px(4.))
                    .p(px(8.))
                    .rounded(px(6.))
                    .bg(rgb(t.surface))
                    .border_1()
                    .border_color(rgb(t.surface_2))
                    .child(controls)
                    .child(meta(summary, t).truncate()),
            );
        }
        panel
    }

    fn translation_tools(&self, cx: &Context<Self>) -> Div {
        let t = self.theme();
        let mut tools = row()
            .flex_wrap()
            .gap(px(6.))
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
            tools = tools.child(meta("Loading translations…", t));
        } else {
            tools = tools.child(self.button(
                cx,
                "update-chinese",
                ButtonKind::Secondary,
                "Update translations",
                |s, _, cx| s.load_translations(true, cx),
            ));
        }
        column()
            .gap(px(8.))
            .child(section_kicker("EHTAGTRANSLATION", t))
            .child(tools)
            .child(meta(
                "Search by translated names on E-Hentai and ExHentai. Exact matches always come first.",
                t,
            ))
    }

    pub(super) fn render_advanced(&mut self, cx: &mut Context<Self>) -> AnyElement {
        if (self.lib.chinese_tags || self.lib.discovery.translate_history)
            && !self.advanced.attempted
        {
            self.load_translations(false, cx);
        }
        let p = &self.advanced;
        let t = self.theme();
        let mut result = column().w_full().gap(px(6.));
        let pinned: Vec<_> = self
            .lib
            .quick_searches
            .iter()
            .filter(|q| q.tab)
            .cloned()
            .collect();
        if !pinned.is_empty() {
            let mut bar = row().flex_shrink_0().gap(px(6.));
            for item in pinned {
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
                    .gap(px(6.))
                    .items_center()
                    .h(px(30.))
                    .max_w(px(184.))
                    .px(px(10.))
                    .rounded(px(6.))
                    .bg(rgb(if on { t.selection } else { t.surface_1 }))
                    .border_1()
                    .border_color(rgb(if on { t.focus } else { t.rule }))
                    .hover(move |d| d.bg(rgb(t.surface_2)))
                    .child(quick_icon(item.icon).draw(14., if on { t.primary } else { t.muted }))
                    .child(div().truncate().text_size(px(12.)).child(item.name)),
                );
            }
            result = result.child(
                div()
                    .id("search-tabs")
                    .w_full()
                    .overflow_x_scroll()
                    .child(bar),
            );
        }
        if let Some(section) = p.section {
            let mut nav = row().flex_wrap().gap(px(6.));
            for (tab, label) in [
                (Section::Terms, "Scope"),
                (Section::Gallery, "EH / Ex"),
                (Section::Numeric, "nHentai"),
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
            let body = match section {
                Section::Terms => self.term_filters(cx),
                Section::Gallery => self.gallery_filters(cx),
                Section::Numeric => self.numeric_filters(cx),
                Section::Named => self.named_searches(cx),
                Section::Chinese => self.translation_tools(cx),
            };
            let mut actions = row()
                .flex_wrap()
                .gap(px(8.))
                .pt(px(4.))
                .border_t_1()
                .border_color(rgb(t.surface_2))
                .child(self.button(
                    cx,
                    "apply-filters",
                    ButtonKind::Primary,
                    "Apply and search",
                    |s, _, _| match s.checked_filters() {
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
                ))
                .child(self.button(
                    cx,
                    "close-advanced",
                    ButtonKind::Quiet,
                    "Close",
                    |s, _, _| s.advanced.section = None,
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
                .gap(px(10.))
                .p(px(12.))
                .child(nav)
                .child(body)
                .child(actions);
            if !p.error.is_empty() {
                inside = inside.child(meta(p.error.clone(), t).text_color(rgb(t.danger)));
            }
            let height = (self.viewport.1 * 0.42).clamp(120., 420.);
            result = result.child(
                div()
                    .id(format!("advanced-body-{section:?}"))
                    .bg(rgb(t.surface_1))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(rgb(t.rule))
                    .max_h(px(height))
                    .overflow_y_scroll()
                    .child(inside),
            );
        }
        result.into_any_element()
    }
}
