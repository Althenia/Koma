use super::*;
use ButtonKind::{Danger, Primary, Quiet, Secondary};
use koma_desktop::book::BookTab;
use net::community::{Change, Favorite, Snapshot, TagSet, Topic, View, Watched};

type Field = Entity<input::TextInput>;
fn set(field: &Field, value: &str, w: &Window, cx: &mut App) {
    field.update(cx, |x, c| x.set(value, w, c));
}
fn read(field: &Field, cx: &App) -> String {
    field.read(cx).content.to_string()
}

fn namespace_name(name: &str, t: Theme) -> Div {
    let (kind, value) = name.split_once(':').unwrap_or(("other", name));
    div()
        .min_w_0()
        .truncate()
        .text_color(rgb(tag_color(kind, t)))
        .child(value.to_owned())
}

fn column_title(label: impl Caption) -> Div {
    heading(label, 18.).mb(px(8.))
}

#[derive(Default, PartialEq, Eq, Clone, Copy)]
enum Confirm {
    #[default]
    None,
    Delete(u64),
    Blacklist(u64, bool),
    Remove,
    RemoveTag(u64),
}

#[derive(Default)]
pub(super) struct DetailsPane {
    pub(super) generation: u64,
    pub(super) versions: Vec<(Gallery, ScrollHandle, usize, Option<net::gallery::Details>)>,
    pub(super) data: Option<net::gallery::Details>,
    pub(super) error: String,
    pub(super) tab: BookTab,
    pub(super) all_comments: bool,
    pub(super) original: Option<bool>,
    pub(super) group: Option<String>,
    pub(super) following: bool,
    pub(super) reading: Option<ReadControl>,
    pub(super) held: bool,
    pub(super) disk: Option<u64>,
}

pub(super) struct Community {
    pub(super) pane: DetailsPane,
    colors_started: bool,
    pub(super) menu: Option<(Gallery, Point<Pixels>)>,
    pub(super) tag_menu: Option<(Tag, Point<Pixels>)>,
    pub(super) seen: Vec<(String, net::gallery::Details)>,
    pub(super) similar: Option<Result<Vec<Gallery>, String>>,
    pub(super) similar_reading: Option<ReadControl>,
    comment_view: Option<Arc<Snapshot>>,
    tag_view: Option<Arc<Snapshot>>,
    favorite: Option<Arc<Snapshot>>,
    sets: Option<Arc<Snapshot>>,
    sets_asked: bool,
    sets_failed: bool,
    sets_note: String,
    hits: Arc<Vec<Watched>>,
    order: Vec<usize>,
    rows: ListState,
    queue: Vec<Topic>,
    ticket: u64,
    account: u64,
    reading: Option<ReadControl>,
    comments: Option<u64>,
    newest: bool,
    adding: bool,
    highlights: std::collections::BTreeMap<u32, HashMap<Tag, u32>>,
    filter: Field,
    filtering: bool,
    query: String,
    set_name: Field,
    suggestions: Vec<Tag>,
    finding: bool,
    saved_note: Option<String>,
    url: String,
    pending: bool,
    snapshot: Option<Arc<Snapshot>>,
    notice: String,
    error: bool,
    draft: Field,
    edit: Option<u64>,
    report: Option<u64>,
    category: &'static str,
    reason: Field,
    note: Field,
    selected: Option<usize>,
    tag: Field,
    local_tag: Field,
    weight: Field,
    color: Field,
    set_color: Field,
    tag_id: u64,
    watch: bool,
    hide: bool,
    enabled: bool,
    confirm: Confirm,
    expanded: Option<u64>,
}
impl Community {
    pub(super) fn busy(&self) -> bool {
        self.pending
    }
    pub(super) fn new(cx: &mut App) -> Self {
        Self {
            pane: DetailsPane::default(),
            colors_started: false,
            menu: None,
            tag_menu: None,
            seen: vec![],
            similar: None,
            similar_reading: None,
            comment_view: None,
            tag_view: None,
            favorite: None,
            sets: None,
            sets_asked: false,
            sets_failed: false,
            sets_note: String::new(),
            hits: Arc::default(),
            order: vec![],
            rows: ListState::new(0, ListAlignment::Top, px(400.)),
            queue: vec![],
            ticket: 0,
            account: 0,
            reading: None,
            comments: None,
            newest: false,
            adding: false,
            highlights: Default::default(),
            filter: input::create(cx, "Find a tag in this set"),
            filtering: false,
            query: String::new(),
            set_name: input::create(cx, "New tag set name"),
            suggestions: vec![],
            finding: false,
            saved_note: None,
            url: String::new(),
            pending: false,
            snapshot: None,
            notice: String::new(),
            error: false,
            draft: input::create(cx, "Public comment"),
            edit: None,
            report: None,
            category: "spam",
            reason: input::create(cx, "Reason for reporting"),
            note: input::create(cx, "Private favorite note"),
            selected: None,
            tag: input::create(cx, "Namespace:tag"),
            local_tag: input::create(cx, "Local tag for this library book"),
            weight: input::create(cx, "Weight (−99 to 99)"),
            color: input::create(cx, "Tag color (hex)"),
            set_color: input::create(cx, "Set color (hex)"),
            tag_id: 0,
            watch: true,
            hide: false,
            enabled: false,
            confirm: Confirm::None,
            expanded: None,
        }
    }
    pub(super) fn select(&mut self, url: &str, cx: &mut App) {
        if self.url == url {
            return;
        }
        self.stop_reading();
        let fresh = Self::new(cx);
        let old = std::mem::replace(self, fresh);
        self.url = url.into();
        self.ticket = old.ticket.wrapping_add(1);
        self.account = old.account;
        self.pane = old.pane;
        self.menu = old.menu;
        self.colors_started = old.colors_started;
        self.highlights = old.highlights;
        self.seen = old.seen;
        self.newest = old.newest;
        self.sets_asked = old.sets.is_some() || old.sets_failed;
        self.sets = old.sets;
        self.sets_failed = old.sets_failed;
        self.sets_note = old.sets_note;
        self.hits = old.hits;
        self.query = old.query;
        self.filtering = old.filtering;
        self.filter = old.filter;
        self.set_name = old.set_name;
        self.tag = old.tag;
        self.weight = old.weight;
        self.color = old.color;
        self.set_color = old.set_color;
        self.tag_id = old.tag_id;
        self.watch = old.watch;
        self.hide = old.hide;
        self.enabled = old.enabled;
    }
    pub(super) fn stop_reading(&mut self) {
        if let Some(control) = self.reading.take() {
            control.cancel();
            self.ticket = self.ticket.wrapping_add(1);
            self.pending = false;
            self.notice.clear();
        }
        if self.queue.iter().any(|t| matches!(t, Topic::TagSet(_))) {
            self.sets_asked = false;
        }
        self.queue.clear();
        if let Some(control) = self.similar_reading.take() {
            control.cancel();
        }
    }
    fn forget(&mut self, account: u64) {
        self.stop_reading();
        self.account = account;
        self.ticket = self.ticket.wrapping_add(1);
        self.pending = false;
        self.url.clear();
        self.snapshot = None;
        self.comment_view = None;
        self.tag_view = None;
        self.favorite = None;
        self.sets = None;
        self.sets_asked = false;
        self.sets_failed = false;
        self.sets_note.clear();
        self.hits = Arc::default();
        self.order.clear();
        self.comments = None;
        self.similar = None;
        self.seen.clear();
        self.highlights.clear();
        self.colors_started = false;
    }
    fn slot(&mut self, topic: Topic) -> &mut Option<Arc<Snapshot>> {
        match topic {
            Topic::Comments(_) => &mut self.comment_view,
            Topic::Tags => &mut self.tag_view,
            Topic::Favorite => &mut self.favorite,
            Topic::TagSet(_) => &mut self.sets,
            _ => &mut self.snapshot,
        }
    }
    fn filter_set(&mut self) {
        self.hits = Arc::new(match self.sets.as_ref().map(|v| &v.view) {
            Some(View::TagSet(set)) => set.search(&self.query).into_iter().cloned().collect(),
            _ => vec![],
        });
    }
    fn edit_tag(&mut self, tag: Option<&Watched>, w: &Window, cx: &mut App) {
        self.tag_id = tag.map_or(0, |t| t.id);
        self.watch = tag.is_none_or(|t| t.watch);
        self.hide = tag.is_some_and(|t| t.hidden);
        set(&self.tag, tag.map_or("", |t| &t.name), w, cx);
        set(
            &self.weight,
            &tag.map_or(10, |t| t.weight).to_string(),
            w,
            cx,
        );
        set(&self.color, tag.map_or("", |t| &t.color), w, cx);
    }
    fn loaded(&mut self, snapshot: Snapshot, options: &DetailOptions, w: &Window, cx: &mut App) {
        self.confirm = Confirm::None;
        self.suggestions.clear();
        match &snapshot.view {
            View::Favorite(f) => {
                self.selected = f
                    .category
                    .or(options.favorite_category.filter(|n| *n < f.names.len()))
                    .or(Some(0));
                if self
                    .saved_note
                    .as_ref()
                    .is_none_or(|v| *v == read(&self.note, cx))
                {
                    set(&self.note, &f.note, w, cx);
                }
                self.saved_note = Some(f.note.clone());
            }
            View::Tags { .. } => set(&self.tag, "", w, cx),
            View::TagSet(set_data) => {
                if let Topic::TagSet(n) = snapshot.topic {
                    self.highlights
                        .retain(|id, _| set_data.sets.iter().any(|(number, _)| number == id));
                    self.highlights.insert(n, set_data.highlights());
                    if self.sets.as_ref().is_none_or(|s| s.topic != snapshot.topic) {
                        self.query.clear();
                        self.filtering = false;
                        set(&self.filter, "", w, cx);
                    }
                }
                self.edit_tag(None, w, cx);
                self.enabled = set_data.enabled;
                set(&self.set_color, &set_data.color, w, cx);
            }
            View::Comments(d) => {
                if self
                    .edit
                    .is_some_and(|id| !d.comments.iter().any(|c| c.id == id && c.own))
                {
                    self.notice = "The selected edit is unavailable. Draft retained.".into();
                }
                self.report = None;
                self.expanded = None;
                self.comments = d.total.or(Some(d.comments.len() as u64));
            }
            _ => {}
        }
        let topic = snapshot.topic;
        *self.slot(topic) = Some(Arc::new(snapshot));
        if matches!(topic, Topic::TagSet(_)) {
            self.filter_set();
        }
    }
}

fn tag_sets_address() -> Gallery {
    Gallery {
        site: Site::Ex,
        url: format!("https://{}/g/1/0000000000/", Site::Ex.host()),
        title: String::new(),
        cover: String::new(),
        pages: 0,
        tags: vec![],
    }
}

enum Job {
    Read(Topic),
    Write(Change),
}
impl Desk {
    fn community_job(&mut self, job: Job, w: &Window, cx: &mut Context<Self>) {
        if self.settings.changing_account() {
            return;
        }
        let topic = match &job {
            Job::Read(topic) => *topic,
            Job::Write(change) => match change {
                Change::Favorite(..) | Change::SortFavorites(_) => Topic::Favorite,
                Change::Rate(_) | Change::Tag(..) => Topic::Tags,
                Change::SaveTag(_)
                | Change::RemoveTag(_)
                | Change::SetOptions(..)
                | Change::ActivateSet(_) => Topic::TagSet(1),
                Change::Blacklist(..) => Topic::Blacklist,
                _ => Topic::Comments(1),
            },
        };
        let account = matches!(topic, Topic::TagSet(_));
        let target = if account {
            Some(tag_sets_address())
        } else {
            self.active.clone().filter(|g| g.site != Site::Local)
        };
        let Some(g) = target else {
            return;
        };
        let state = &mut self.community;
        if !account {
            state.select(&g.url, cx);
        }
        if state.pending {
            if let Job::Read(topic) = job
                && !state.queue.contains(&topic)
            {
                state.queue.push(topic);
            }
            return;
        }
        let writing = matches!(job, Job::Write(_));
        let old = writing.then(|| state.slot(topic).clone()).flatten();
        if writing && old.is_none() {
            return;
        }
        state.pending = true;
        state.confirm = Confirm::None;
        let waiting = if writing {
            "Submitting once…"
        } else {
            "Loading…"
        };
        if account {
            state.sets_note = waiting.into();
            state.sets_failed = false;
        } else {
            state.notice = waiting.into();
            state.error = false;
        }
        state.ticket = state.ticket.wrapping_add(1);
        let ticket = state.ticket;
        let control = ReadControl::default();
        state.reading = (!writing && !account).then(|| control.clone());
        let sort = match &job {
            Job::Write(Change::SortFavorites(published)) => Some(*published),
            _ => None,
        };
        let save_favorite = matches!(job, Job::Write(Change::Favorite(..)));
        let clear_draft = matches!(job, Job::Write(Change::Comment { .. }));
        let clear_reason = matches!(job, Job::Write(Change::Report(..)));
        let task = cx.background_spawn(async move {
            match job {
                Job::Read(topic) => Ok((
                    String::new(),
                    control.run(|| net::community::load(&g, topic)),
                )),
                Job::Write(change) => old.as_ref().expect("checked snapshot").submit(change),
            }
        });
        cx.spawn_in(w, async move |this, c| {
            let result = task.await;
            let _ = this.update_in(c, |s, w, cx| {
                let state = &mut s.community;
                if state.ticket != ticket {
                    return;
                }
                state.pending = false;
                state.reading = None;
                let failure = match result {
                    Err(e) => {
                        state.queue.clear();
                        Some(e.to_string())
                    }
                    Ok((notice, updated)) => {
                        if save_favorite {
                            state.saved_note = None;
                        }
                        if let Some(published) = sort {
                            s.lib.details.published_first = Some(published);
                        }
                        if clear_draft {
                            set(&state.draft, "", w, cx);
                            state.edit = None;
                        }
                        if clear_reason {
                            set(&state.reason, "", w, cx);
                            state.report = None;
                        }
                        let failure = match updated {
                            Ok(view) => {
                                if let View::Favorite(f) = &view.view
                                    && let Some(published) = f.published
                                {
                                    s.lib.details.published_first = Some(published);
                                }
                                if account {
                                    state.sets_note = notice;
                                } else {
                                    state.notice = notice;
                                }
                                state.loaded(view, &s.lib.details, w, cx);
                                None
                            }
                            Err(e) if writing => {
                                *state.slot(topic) = None;
                                Some(format!("{notice} Could not load the latest view. {e}"))
                            }
                            Err(e) => Some(e.to_string()),
                        };
                        if sort.is_some()
                            || state.favorite.as_ref().is_some_and(
                                |v| matches!(&v.view,View::Favorite(f) if f.published.is_some()),
                            )
                        {
                            s.save();
                        }
                        failure
                    }
                };
                if let Some(message) = failure {
                    let state = &mut s.community;
                    if account {
                        state.sets_note = message;
                        state.sets_failed = true;
                    } else {
                        state.notice = message;
                        state.error = true;
                    }
                }
                if matches!(topic, Topic::Comments(_)) {
                    s.order_comments();
                }
                cx.notify();
                if !s.community.queue.is_empty() {
                    let topic = s.community.queue.remove(0);
                    s.community_job(Job::Read(topic), w, cx);
                }
            });
        })
        .detach();
    }
    pub(super) fn check_account(&mut self) {
        if self.community.account != self.sources.account {
            self.community.forget(self.sources.account);
        }
    }
    pub(super) fn open_tab(&mut self, tab: BookTab, w: &mut Window, cx: &mut Context<Self>) {
        self.check_account();
        let Some(g) = self.active.clone() else {
            return;
        };
        if tab != self.community.pane.tab {
            self.reset_book_scroll();
            self.sources.leave_review();
        }
        if tab == BookTab::Download {
            self.reveal_book();
        }
        self.community.pane.tab = tab;
        self.community.pane.all_comments = false;
        self.community.select(&g.url, cx);
        match tab {
            BookTab::Comments if self.community.comment_view.is_none() => {
                self.community_job(Job::Read(Topic::Comments(1)), w, cx)
            }
            BookTab::Comments => self.order_comments(),
            BookTab::Rate if g.site == Site::Ex => {
                for topic in [Topic::Tags, Topic::Favorite] {
                    if self.community.slot(topic).is_none() {
                        self.community_job(Job::Read(topic), w, cx);
                    }
                }
                self.load_tag_sets(w, cx);
            }
            BookTab::Versions => self.load_similar(cx),
            BookTab::Download => self.load_offers(cx),
            _ => {}
        }
    }
    pub(super) fn open_account(&mut self, topic: Topic, w: &mut Window, cx: &mut Context<Self>) {
        self.community.pane.tab = BookTab::Rate;
        self.community_job(Job::Read(topic), w, cx);
    }
    pub(super) fn load_tag_sets(&mut self, w: &Window, cx: &mut Context<Self>) {
        self.check_account();
        if self.community.sets_asked || self.settings.changing_account() {
            return;
        }
        self.community.sets_asked = true;
        let first = self.lib.details.tag_set.unwrap_or(1);
        self.community_job(Job::Read(Topic::TagSet(first)), w, cx);
    }
    fn order_comments(&mut self) {
        let Some(site) = self.active.as_ref().map(|g| g.site) else {
            return;
        };
        let state = &self.community;
        let mut order = vec![];
        if let Some(View::Comments(d)) = state.comment_view.as_ref().map(|v| &v.view) {
            order.extend((0..d.comments.len()).filter(|&index| {
                let c = &d.comments[index];
                !self
                    .lib
                    .blocking
                    .comment_on(site, c.user_id, &c.author, &c.body, c.score)
            }));
            if state.newest {
                order.sort_by(|&a, &b| d.comments[b].id.cmp(&d.comments[a].id));
            } else {
                order.sort_by(|&a, &b| d.comments[b].score.cmp(&d.comments[a].score));
            }
        }
        self.community.order = order;
        self.community.rows.reset(0);
    }
    pub(super) fn comment_count(&self, url: &str) -> Option<u64> {
        self.community
            .comments
            .filter(|_| self.community.url == url)
    }
    fn community_read(&self, cx: &Context<Self>, topic: Topic, label: impl Caption) -> AnyElement {
        self.button(
            cx,
            format!("community-{topic:?}"),
            Quiet,
            label,
            move |s, w, c| s.community_job(Job::Read(topic), w, c),
        )
    }
    fn community_action(
        &self,
        cx: &Context<Self>,
        id: impl Into<SharedString>,
        label: impl Caption,
        kind: ButtonKind,
        change: Change,
    ) -> AnyElement {
        self.button(cx, id, kind, label, move |s, w, c| {
            s.community_job(Job::Write(change.clone()), w, c)
        })
    }
    fn community_remove(
        &self,
        cx: &Context<Self>,
        key: Confirm,
        label: &'static str,
        change: Change,
    ) -> AnyElement {
        let id = match key {
            Confirm::Delete(i) => format!("delete-comment-{i}"),
            Confirm::Blacklist(i, add) => format!("nh-block-{i}-{add}"),
            Confirm::RemoveTag(i) => format!("remove-tag-{i}"),
            _ => "remove-provider-favorite".into(),
        };
        if self.community.confirm == key {
            row()
                .flex_wrap()
                .child(
                    self.community_action(
                        cx,
                        format!("confirm-{id}"),
                        self.tr("Confirm: {label}")
                            .replace("{label}", self.tr(label)),
                        Danger,
                        change,
                    ),
                )
                .child(
                    self.button(cx, "cancel-community-remove", Quiet, "Cancel", |s, _, _| {
                        s.community.confirm = Confirm::None
                    }),
                )
                .into_any_element()
        } else {
            self.button(cx, id, Danger, label, move |s, _, _| {
                s.community.confirm = key
            })
        }
    }
    fn community_status(&self, g: &Gallery, cx: &Context<Self>) -> Option<Div> {
        let state = &self.community;
        let t = self.theme();
        if state.url != g.url {
            return state
                .pending
                .then(|| meta("Another provider request is still running.", t));
        }
        if state.notice.is_empty() {
            return None;
        }
        let color = if state.error {
            t.coral
        } else if state.pending {
            t.amber
        } else {
            t.accent
        };
        let mut line = row().w_full().min_h(px(40.)).flex_none().child(
            told(state.notice.clone(), t)
                .flex_1()
                .min_w_0()
                .when(state.pending, |d| d.truncate())
                .text_color(rgb(color)),
        );
        if state.error && !state.pending && g.site != Site::Local {
            let tab = state.pane.tab;
            line = line.child(self.button(
                cx,
                "community-retry",
                Quiet,
                "Try again",
                move |s, w, c| s.open_tab(tab, w, c),
            ));
        }
        Some(line)
    }
    fn signed_out(&self, site: Site, cx: &Context<Self>) -> Div {
        row()
            .flex_wrap()
            .child(meta(
                self.tr("Sign in to {site} in Settings to submit changes.")
                    .replace("{site}", site.name()),
                self.theme(),
            ))
            .child(self.button(
                cx,
                "community-sign-in",
                Quiet,
                "Open Settings",
                |s, _, c| s.navigate(7, c),
            ))
    }
    fn change_local_tag(&mut self, tag: Tag, add: bool) {
        let Some(active) = self.active.as_mut() else {
            return;
        };
        let Some(saved) = self
            .lib
            .entries
            .iter_mut()
            .find(|book| book.url == active.url)
        else {
            return;
        };
        for book in [active, saved] {
            if add {
                if !book.tags.contains(&tag) {
                    book.tags.push(tag.clone());
                }
            } else {
                book.tags.retain(|old| old != &tag);
            }
        }
        self.community.notice = if add {
            "Local tag saved."
        } else {
            "Local tag removed."
        }
        .into();
        self.community.error = false;
        self.invalidate();
        self.save();
    }
    fn account_panel(&self, g: &Gallery, cx: &Context<Self>) -> Div {
        let state = &self.community;
        let t = self.theme();
        let mut panel = column().gap(px(8.));
        if let Some(snapshot) = &state.favorite
            && let View::Favorite(f) = &snapshot.view
            && g.site == Site::Nh
        {
            panel = panel.child(self.remote_favorite(g.site, f, snapshot.signed_in, cx));
        }
        let Some(snapshot) = &state.snapshot else {
            return panel;
        };
        match &snapshot.view {
            View::RandomFavorite(url) => {
                let url = url.clone();
                panel = panel.child(
                    row()
                        .flex_wrap()
                        .child(self.button(
                            cx,
                            "open-random-favorite",
                            Secondary,
                            "Open random provider favorite",
                            move |s, _, _| s.open_link(url.clone()),
                        ))
                        .child(self.community_read(cx, Topic::RandomFavorite, "Choose another")),
                );
            }
            View::Blacklist { blocked, available } => {
                panel = panel
                    .child(column_title(format!(
                        "{} · {}",
                        self.tr("Tags blocked by your account"),
                        blocked.len()
                    )))
                    .child(meta(
                        "These changes affect the nhentai account, not local blocking rules.",
                        t,
                    ));
                for (items, add) in [(available, true), (blocked, false)] {
                    for (id, name) in items {
                        panel = panel.child(row().flex_wrap().child(name.clone()).child(
                            self.community_remove(
                                cx,
                                Confirm::Blacklist(*id, add),
                                if add {
                                    "Block on nhentai"
                                } else {
                                    "Unblock on nhentai"
                                },
                                Change::Blacklist(*id, add),
                            ),
                        ));
                    }
                }
            }
            _ => {}
        }
        panel
    }
    fn favorite_button(&self, cx: &Context<Self>, site: Site, f: &Favorite) -> AnyElement {
        let saved = f.category.is_some();
        self.button(
            cx,
            "save-provider-favorite",
            if saved { Secondary } else { Primary },
            if saved {
                "Save category and note"
            } else {
                "Add to provider favorites"
            },
            move |s, w, c| {
                let (n, note) = if site == Site::Nh {
                    (0, String::new())
                } else {
                    (
                        s.community.selected.unwrap_or(0),
                        read(&s.community.note, c),
                    )
                };
                s.community_job(Job::Write(Change::Favorite(Some(n), note)), w, c);
            },
        )
    }
    fn remote_favorite(&self, site: Site, f: &Favorite, signed: bool, cx: &Context<Self>) -> Div {
        let state = &self.community;
        let t = self.theme();
        let name = |n: usize| f.names.get(n).cloned().unwrap_or_default();
        let mut panel = column().gap(px(10.)).child(column_title(format!(
            "{} {}",
            site.name(),
            self.tr("favorites")
        )));
        if !signed {
            return panel.child(self.signed_out(site, cx));
        }
        if site == Site::Nh {
            let mut actions = row().flex_wrap();
            if f.category.is_none() {
                actions = actions.child(self.favorite_button(cx, site, f));
            } else {
                actions = actions.child(self.community_remove(
                    cx,
                    Confirm::Remove,
                    "Remove provider favorite",
                    Change::Favorite(None, String::new()),
                ));
            }
            return panel
                .child(meta(
                    if f.category.is_some() {
                        "Saved on nhentai"
                    } else {
                        "Not saved on nhentai"
                    },
                    t,
                ))
                .child(actions.child(self.community_read(
                    cx,
                    Topic::RandomFavorite,
                    "Random provider favorite",
                )));
        }
        let open = self.layer_open("book-favorites");
        let shown = f.category.map_or_else(
            || self.tr("Not in a list").to_owned(),
            |n| self.tr("In list: {name}").replace("{name}", &name(n)),
        );
        let picked = state.selected.filter(|n| Some(*n) != f.category);
        panel = panel.child(div().relative().child(self.dropdown(
            cx,
            "book-favorites",
            picked.map_or(shown, |n| {
                self.tr("Move to: {name}").replace("{name}", &name(n))
            }),
            open,
            |s, w, c| s.toggle_layer("book-favorites", w, c),
        )));
        if open {
            let items = f
                .names
                .iter()
                .enumerate()
                .map(|(n, label)| {
                    let count = f.counts.get(n).map_or(String::new(), |v| format!(" · {v}"));
                    MenuItem::new(
                        format!("fav-cat-{n}"),
                        format!("{label}{count}"),
                        move |s, _, _| s.community.selected = Some(n),
                    )
                    .on(state.selected == Some(n))
                })
                .collect();
            panel = panel.child(deferred(
                anchored()
                    .snap_to_window_with_margin(px(8.))
                    .child(self.popover(Some(260.), self.menu(cx, "book-favorites-menu", items))),
            ));
        }
        let default = self.lib.details.favorite_category.is_some()
            && state.selected == self.lib.details.favorite_category;
        let mut actions = row().flex_wrap().child(self.favorite_button(cx, site, f));
        if f.category.is_some() {
            actions = actions.child(self.community_remove(
                cx,
                Confirm::Remove,
                "Remove provider favorite",
                Change::Favorite(None, String::new()),
            ));
        }
        let order = f.published.or(self.lib.details.published_first);
        panel
            .child(state.note.clone())
            .child(actions)
            .child(self.word(
                cx,
                "default-favorite-category",
                "Use as default",
                None,
                default,
                move |s, _, _| {
                    s.lib.details.favorite_category =
                        if default { None } else { s.community.selected };
                    s.save();
                },
            ))
            .child(meta(f.slots.clone(), t))
            .child(self.segmented(
                cx,
                "fav-sort",
                &["Published first", "Favorited first"].map(|l| self.tr(l).into()),
                order.map_or(2, |published| usize::from(!published)),
                |s, i, w, c| s.community_job(Job::Write(Change::SortFavorites(i == 0)), w, c),
            ))
    }
    fn comment(
        &self,
        g: &Gallery,
        c: &net::community::Comment,
        signed: bool,
        cx: &Context<Self>,
    ) -> Div {
        let state = &self.community;
        let t = self.theme();
        let nh = g.site == Site::Nh;
        let id = c.id;
        let vote = |up: bool| {
            let icon = if up { Icon::Plus } else { Icon::Minus };
            let on = c.vote == if up { 1 } else { -1 };
            let color = if on && up {
                t.accent
            } else if on {
                t.coral
            } else {
                t.second
            };
            self.trigger(
                format!("vote-{id}-{up}"),
                if up { "Upvote" } else { "Downvote" },
                cx,
                move |s, w, c| {
                    if !on {
                        s.community_job(Job::Write(Change::Vote(id, up)), w, c);
                    }
                },
            )
            .size(px(22.))
            .flex()
            .items_center()
            .justify_center()
            .child(icon.draw(15., color))
        };
        let mut tools = row().ml_auto().flex_shrink_0().gap(px(10.));
        let votable = signed && !nh && !c.own;
        if votable {
            tools = tools.child(vote(true));
        }
        if let Some(score) = c.score {
            tools = tools.child(format!("{score:+}"));
        }
        if votable {
            tools = tools.child(vote(false));
        }
        tools = tools.child(self.icon_button(
            cx,
            format!("comment-more-{id}"),
            Icon::More,
            "Comment actions",
            move |s, _, _| s.community.expanded = (s.community.expanded != Some(id)).then_some(id),
        ));
        let mut block = column()
            .py(px(12.))
            .border_b_1()
            .border_color(rgb(t.rule))
            .gap(px(4.))
            .child(
                row()
                    .gap(px(12.))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(t.ink))
                            .child(c.author.clone()),
                    )
                    .child(
                        meta(self.lib.maintenance.provider_time(&c.when), t)
                            .text_color(rgb(t.third)),
                    )
                    .child(tools),
            )
            .child(
                div()
                    .w_full()
                    .text_color(rgb(t.second))
                    .child(c.body.clone()),
            );
        if state.expanded == Some(id) {
            let mut actions = row().flex_wrap();
            for (index, url) in c.links.iter().cloned().enumerate() {
                actions = actions.child(self.button(
                    cx,
                    format!("comment-link-{id}-{index}"),
                    Quiet,
                    format!("{} {}", self.tr("Open gallery link"), index + 1),
                    move |s, _, _| s.open_link(url.clone()),
                ));
            }
            if !c.own && !c.author.is_empty() {
                let author = c.author.clone();
                actions = actions.child(self.button(
                    cx,
                    format!("block-user-{id}"),
                    Quiet,
                    "Block author locally",
                    move |s, _, _| {
                        s.block_author(&author);
                        s.order_comments();
                    },
                ));
            }
            if signed && nh && c.own {
                actions = actions.child(self.community_remove(
                    cx,
                    Confirm::Delete(id),
                    "Delete public comment",
                    Change::Delete(id),
                ));
            } else if signed && nh {
                actions = actions.child(self.button(
                    cx,
                    format!("report-{id}"),
                    Quiet,
                    "Report…",
                    move |s, w, c| {
                        if s.community.report != Some(id) {
                            set(&s.community.reason, "", w, c);
                            s.community.category = "spam";
                        }
                        s.community.report = (s.community.report != Some(id)).then_some(id);
                    },
                ));
            } else if signed && c.own {
                let body = c.body.clone();
                actions = actions.child(self.button(
                    cx,
                    format!("edit-{id}"),
                    Quiet,
                    "Edit",
                    move |s, w, c| {
                        s.community.edit = Some(id);
                        set(&s.community.draft, &body, w, c);
                        s.community.draft.focus_handle(c).focus(w, c);
                    },
                ));
            }
            block = block.child(actions);
            if !c.votes.is_empty() {
                block = block.child(meta(c.votes.clone(), t));
            }
        }
        if state.report == Some(id) && nh && signed {
            let mut reasons = row().flex_wrap().gap(px(18.));
            for (key, label) in [
                ("spam", "Spam"),
                ("doxxing", "Doxxing"),
                ("threats", "Threats"),
                ("csam", "Child abuse"),
                ("other", "Other"),
            ] {
                reasons = reasons.child(self.word(
                    cx,
                    format!("reason-{key}"),
                    label,
                    None,
                    state.category == key,
                    move |s, _, _| s.community.category = key,
                ));
            }
            block = block
                .child(reasons)
                .child(state.reason.clone())
                .child(self.button(
                    cx,
                    "submit-report",
                    Danger,
                    "Send report to nhentai",
                    move |s, w, c| {
                        let change = Change::Report(
                            id,
                            s.community.category.to_owned(),
                            read(&s.community.reason, c),
                        );
                        s.community_job(Job::Write(change), w, c);
                    },
                ));
        }
        block
    }
    fn compose(&self, g: &Gallery, cx: &Context<Self>) -> Div {
        let state = &self.community;
        let t = self.theme();
        let edit = state.edit;
        let mut line = row()
            .gap(px(20.))
            .child(div().flex_1().min_w_0().child(state.draft.clone()))
            .child(self.button(
                cx,
                "post-comment",
                Quiet,
                if edit.is_some() {
                    "Save public edit"
                } else {
                    "Post"
                },
                move |s, w, c| {
                    let body = read(&s.community.draft, c);
                    s.community_job(Job::Write(Change::Comment { edit, body }), w, c);
                },
            ));
        if edit.is_some() {
            line = line.child(self.button(
                cx,
                "cancel-edit-comment",
                Quiet,
                "Cancel edit",
                |s, w, c| {
                    s.community.edit = None;
                    set(&s.community.draft, "", w, c);
                },
            ));
        }
        let mut block = column().gap(px(4.)).child(line);
        if g.site == Site::Nh
            && let Ok(url) = net::community::comment_site(g)
        {
            block = block
                .child(
                    row()
                        .flex_wrap()
                        .child(self.button(
                            cx,
                            "copy-comment-draft",
                            Quiet,
                            "Copy draft",
                            |s, _, c| {
                                let draft = read(&s.community.draft, c);
                                s.status = if draft.trim().is_empty() {
                                    "Enter a draft first."
                                } else if copy_text(&draft, c) {
                                    "Draft copied."
                                } else {
                                    "Could not copy the draft."
                                }
                                .into();
                            },
                        ))
                        .child(self.button(
                            cx,
                            "open-comment-site",
                            Quiet,
                            "Open nhentai",
                            move |s, _, c| s.provider_page(&url, c),
                        ))
                        .children(self.close_provider_control(cx))
                        .child(self.community_read(cx, Topic::Comments(1), "Refresh comments")),
                )
                .child(meta(
                    "If verification is required, post on nhentai. Opening the site does not send or copy your draft. Refresh to see the result.",
                    t,
                ));
        }
        block
    }
    fn comment_row(&self, index: usize, cx: &Context<Self>) -> Div {
        let state = &self.community;
        let narrow = self.band_narrow();
        let mut line = row().items_start().w_full().gap(px(44.));
        let (Some(g), Some(snapshot)) = (&self.active, &state.comment_view) else {
            return line;
        };
        let View::Comments(d) = &snapshot.view else {
            return line;
        };
        let half = if narrow {
            state.order.len()
        } else {
            state.order.len().div_ceil(2)
        };
        for at in [index, index + half]
            .into_iter()
            .take(if narrow { 1 } else { 2 })
        {
            let cell = column().flex_1();
            line = line.child(match state.order.get(at).and_then(|&i| d.comments.get(i)) {
                Some(c) => cell.child(self.comment(g, c, snapshot.signed_in, cx)),
                None => cell,
            });
        }
        line
    }
    pub(super) fn comments_tab(&self, g: &Gallery, cx: &Context<Self>) -> Div {
        let state = &self.community;
        let t = self.theme();
        let all = state.pane.all_comments;
        let newest = state.newest;
        let shown = state
            .comment_view
            .as_ref()
            .filter(|_| state.url == g.url)
            .and_then(|v| match (v.topic, &v.view) {
                (Topic::Comments(page), View::Comments(d)) => Some((page, d, v.signed_in)),
                _ => None,
            });
        let heading_text = koma_desktop::book::link_label(
            BookTab::Comments,
            g.site,
            self.comment_count(&g.url),
            |key| self.tr(key),
        );
        let header = row()
            .gap(px(26.))
            .mb(px(12.))
            .child(heading(heading_text, 18.).flex_1().min_w_0().truncate())
            .child(self.dropdown(
                cx,
                "comment-order",
                if newest { "Newest first" } else { "Best first" },
                false,
                |s, _, _| {
                    s.community.newest = !s.community.newest;
                    s.order_comments();
                },
            ))
            .child(self.button(
                cx,
                "comments-all",
                Quiet,
                if all { "Show less" } else { "Show all" },
                |s, _, _| s.community.pane.all_comments = !s.community.pane.all_comments,
            ));
        let mut panel = column()
            .size_full()
            .min_h_0()
            .child(header)
            .children(self.community_status(g, cx));
        let Some((page, d, signed)) = shown else {
            return panel;
        };
        if d.comments.is_empty() {
            panel = panel.child(meta("No comments yet.", t));
        }
        let hidden = d.comments.len().saturating_sub(state.order.len());
        if hidden > 0 {
            panel = panel.child(meta(
                self.tr("{n} hidden by local rules")
                    .replace("{n}", &hidden.to_string()),
                t,
            ));
        }
        let rows = if self.band_narrow() {
            state.order.len()
        } else {
            state.order.len().div_ceil(2)
        };
        if state.rows.item_count() != rows {
            state.rows.reset(rows);
        }
        panel = panel.child(
            div().flex_1().min_h_0().child(
                list(
                    state.rows.clone(),
                    cx.processor(|s, index: usize, _, cx| {
                        s.comment_row(index, cx).into_any_element()
                    }),
                )
                .size_full(),
            ),
        );
        if d.pages > 1 {
            let mut pages = row().child(meta(
                self.tr("Page {page} of {pages}")
                    .replace("{page}", &page.to_string())
                    .replace("{pages}", &d.pages.to_string()),
                t,
            ));
            if page > 1 {
                pages = pages.child(self.community_read(cx, Topic::Comments(page - 1), "Previous"));
            }
            if page < d.pages {
                pages = pages.child(self.community_read(cx, Topic::Comments(page + 1), "Next"));
            }
            panel = panel.child(pages);
        }
        if signed {
            panel.child(self.compose(g, cx))
        } else {
            panel.child(self.signed_out(g.site, cx))
        }
    }
    fn rating(&self, rating: &str, signed: bool, cx: &Context<Self>) -> Div {
        let t = self.theme();
        let given = rating
            .split(|c: char| !(c.is_ascii_digit() || c == '.'))
            .filter_map(|v| v.parse::<f32>().ok())
            .next_back()
            .unwrap_or(0.);
        let mut picker =
            div()
                .relative()
                .w(px(162.))
                .h(px(30.))
                .child(stars(given.round() as usize, 30., t));
        if signed {
            let mut targets = div().absolute().top_0().left_0().flex().w_full().h_full();
            for n in 1..=10u8 {
                targets = targets.child(
                    self.trigger(
                        format!("rating-{n}"),
                        format!("{} ★", f32::from(n) / 2.),
                        cx,
                        move |s, w, c| s.community_job(Job::Write(Change::Rate(n)), w, c),
                    )
                    .flex_1()
                    .h_full(),
                );
            }
            picker = picker.child(targets);
        }
        column()
            .child(column_title("Your rating"))
            .child(picker)
            .child(meta(rating.to_owned(), t).mt(px(8.)))
    }
    fn tag_votes(&self, tags: &[(String, i8)], signed: bool, cx: &Context<Self>) -> Div {
        let state = &self.community;
        let t = self.theme();
        let mut panel = column().child(column_title("Are these tags right?"));
        if tags.is_empty() {
            panel = panel.child(meta("No tags to vote on.", t));
        }
        for (name, vote) in tags {
            let mut line = row()
                .h(px(36.))
                .gap(px(14.))
                .child(namespace_name(name, t).flex_1());
            if signed {
                for (up, icon, label) in [
                    (true, Icon::Plus, "Upvote"),
                    (false, Icon::Minus, "Downvote"),
                ] {
                    let on = *vote == if up { 1 } else { -1 };
                    let color = match (on, up) {
                        (true, true) => t.accent,
                        (true, false) => t.coral,
                        _ => t.third,
                    };
                    let tag = name.clone();
                    line = line.child(
                        self.trigger(
                            format!("tag-vote-{name}-{up}"),
                            format!("{} {name}", self.tr(label)),
                            cx,
                            move |s, w, c| {
                                if !on {
                                    s.community_job(Job::Write(Change::Tag(tag.clone(), up)), w, c);
                                }
                            },
                        )
                        .size(px(24.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon.draw(16., color)),
                    );
                }
            }
            panel = panel.child(line);
        }
        if !signed {
            return panel;
        }
        panel = panel.child(self.action(
            cx,
            "provider-tag-open",
            Quiet,
            Icon::Plus,
            "Add a tag",
            |s, _, _| s.community.adding = !s.community.adding,
        ));
        if state.adding {
            panel = panel
                .child(state.tag.clone())
                .child(self.tag_finder(cx))
                .child(self.button(
                    cx,
                    "provider-tag-add",
                    Primary,
                    "Add provider tag",
                    |s, w, c| {
                        let tag = read(&s.community.tag, c).trim().to_owned();
                        s.community_job(Job::Write(Change::Tag(tag, true)), w, c);
                    },
                ));
        }
        panel
    }
    fn own_tags(&self, g: &Gallery, cx: &Context<Self>) -> Div {
        let state = &self.community;
        let t = self.theme();
        let mut panel = column().child(column_title("Your own tags"));
        if !self.lib.entries.iter().any(|book| book.url == g.url) {
            return panel
                .child(meta("Save to Library to add your own tags.", t))
                .child(
                    self.button(cx, "keep-for-tags", Quiet, "Add to Library", |s, _, cx| {
                        if let Some(g) = s.active.clone() {
                            s.community.select(&g.url, cx);
                            s.lib.keep(&g);
                            s.invalidate();
                            s.save();
                        }
                    }),
                );
        }
        for tag in g.tags.iter().filter(|tag| tag.kind == "local").cloned() {
            let label = format!("{} {}", self.tr("Remove local tag"), tag.name);
            panel = panel.child(
                row()
                    .h(px(36.))
                    .gap(px(14.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(rgb(t.teal))
                            .child(tag.name.clone()),
                    )
                    .child(
                        self.trigger(
                            format!("remove-local-tag-{}", tag.name),
                            label,
                            cx,
                            move |s, _, _| s.change_local_tag(tag.clone(), false),
                        )
                        .size(px(24.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(Icon::Close.draw(14., t.third)),
                    ),
            );
        }
        panel
            .child(
                row()
                    .child(div().flex_1().min_w_0().child(state.local_tag.clone()))
                    .child(self.action(
                        cx,
                        "add-local-tag",
                        Quiet,
                        Icon::Plus,
                        "Add your own tag",
                        |s, w, cx| {
                            let tag = Tag::new("local", &read(&s.community.local_tag, cx));
                            if tag.name.is_empty() || tag.name.len() > 256 {
                                s.community.notice = "Enter a tag of up to 256 bytes.".into();
                                s.community.error = true;
                                return;
                            }
                            if let Some(url) = s.active.as_ref().map(|g| g.url.clone()) {
                                s.community.select(&url, cx);
                            }
                            s.change_local_tag(tag, true);
                            set(&s.community.local_tag, "", w, cx);
                        },
                    )),
            )
            .child(meta(
                "Only you see these. They work as filters in your library.",
                t,
            ))
    }
    pub(super) fn rate_tab(&self, g: &Gallery, cx: &Context<Self>) -> Div {
        let state = &self.community;
        let current = state.url == g.url;
        let narrow = self.band_narrow();
        let mut panel = column().gap(px(8.)).children(self.community_status(g, cx));
        if g.site == Site::Local {
            return panel.child(self.own_tags(g, cx).max_w(px(420.)));
        }
        if g.site == Site::Nh {
            if current {
                panel = panel.child(self.account_panel(g, cx));
            }
            return panel;
        }
        if let Some(View::Statistics(lines)) =
            state.snapshot.as_ref().filter(|_| current).map(|v| &v.view)
        {
            panel = panel
                .child(self.community_read(cx, Topic::Tags, "Back to rating"))
                .child(column_title("Gallery statistics"));
            for line in lines {
                panel = panel.child(line.clone());
            }
            return panel;
        }
        let mut first = column()
            .gap(px(20.))
            .when(!narrow, |d| d.w(px(300.)).flex_none());
        let mut second = column().when(!narrow, |d| d.flex_1());
        if let Some(snapshot) = state.tag_view.as_ref().filter(|_| current)
            && let View::Tags { rating, tags } = &snapshot.view
        {
            first = first.child(self.rating(rating, snapshot.signed_in, cx));
            second = second.child(self.tag_votes(tags, snapshot.signed_in, cx));
            if !snapshot.signed_in {
                second = second.child(self.signed_out(g.site, cx));
            }
        }
        if let Some(snapshot) = state.favorite.as_ref().filter(|_| current)
            && let View::Favorite(f) = &snapshot.view
        {
            first = first.child(self.remote_favorite(g.site, f, snapshot.signed_in, cx));
        }
        let third = column()
            .gap(px(8.))
            .when(!narrow, |d| d.flex_1())
            .child(self.own_tags(g, cx))
            .child(
                row()
                    .flex_wrap()
                    .child(
                        self.button(cx, "open-tag-sets", Quiet, "My tag sets", |s, _, c| {
                            s.navigate(7, c);
                            s.settings.section = settings::Section::Accounts;
                            s.settings.exhentai = true;
                        }),
                    )
                    .child(self.community_read(cx, Topic::Statistics, "Statistics")),
            );
        let mut columns = row().items_start().gap(px(48.));
        if narrow {
            columns = column().gap(px(20.));
        }
        panel.child(columns.child(first).child(second).child(third))
    }
    pub(super) fn watched_sets(&self, cx: &Context<Self>) -> AnyElement {
        let state = &self.community;
        let t = self.theme();
        let mut panel = column().gap(px(8.));
        if !state.sets_note.is_empty() {
            panel = panel.child(
                told(state.sets_note.clone(), t).text_color(rgb(if state.sets_failed {
                    t.coral
                } else {
                    t.second
                })),
            );
        }
        if let Some(View::TagSet(set_data)) = state.sets.as_ref().map(|v| &v.view) {
            return panel
                .child(self.community_set(set_data, cx))
                .into_any_element();
        }
        if !state.sets_failed {
            return panel.into_any_element();
        }
        let retry = |s: &mut Desk, w: &mut Window, c: &mut Context<Desk>| {
            s.community.sets_asked = false;
            s.community.sets_failed = false;
            s.community.sets_note.clear();
            s.load_tag_sets(w, c);
        };
        let mut actions = row().child(self.button(cx, "tag-sets-retry", Quiet, "Try again", retry));
        if self.lib.details.tag_set.is_some() {
            actions = actions.child(self.button(
                cx,
                "tag-default-reset",
                Quiet,
                "Reset default and open first tag set",
                move |s, w, c| {
                    s.lib.details.tag_set = None;
                    s.save();
                    retry(s, w, c);
                },
            ));
        }
        panel.child(actions).into_any_element()
    }
    fn community_set(&self, data: &TagSet, cx: &Context<Self>) -> Div {
        let state = &self.community;
        let theme = self.theme();
        let Some(Topic::TagSet(n)) = state.sets.as_ref().map(|s| s.topic) else {
            return column();
        };
        let mut sets = row().flex_wrap().gap(px(18.));
        for (id, name) in &data.sets {
            let id = *id;
            sets = sets.child(self.word(
                cx,
                format!("tag-set-{id}"),
                name.clone(),
                None,
                id == n,
                move |s, w, c| s.community_job(Job::Read(Topic::TagSet(id)), w, c),
            ));
        }
        let default = self.lib.details.tag_set == Some(n);
        let options = row()
            .flex_wrap()
            .child(self.button(
                cx,
                "default-tag-set",
                Quiet,
                if default {
                    "Clear default"
                } else {
                    "Use as default"
                },
                move |s, _, _| {
                    s.lib.details.tag_set = (!default).then_some(n);
                    s.save();
                },
            ))
            .child(self.button(
                cx,
                "refresh-tag-set",
                Quiet,
                "Refresh set",
                move |s, w, c| s.community_job(Job::Read(Topic::TagSet(n)), w, c),
            ))
            .child(self.button(
                cx,
                "search-tag-set",
                Quiet,
                if state.filtering {
                    "Close search"
                } else {
                    "Search set"
                },
                |s, w, c| {
                    let state = &mut s.community;
                    state.filtering = !state.filtering;
                    state.query.clear();
                    state.filter_set();
                    set(&state.filter, "", w, c);
                    if state.filtering {
                        state.filter.focus_handle(c).focus(w, c);
                    }
                },
            ));
        let controls = column()
            .child(setting_row(
                "Enabled",
                "",
                self.switch(cx, "set-enabled", "Enabled", state.enabled, |s, _, _| {
                    s.community.enabled = !s.community.enabled
                }),
                theme,
            ))
            .child(
                self.button(cx, "save-set", Secondary, "Save set options", |s, w, c| {
                    let color = read(&s.community.set_color, c);
                    s.community_job(
                        Job::Write(Change::SetOptions(s.community.enabled, color)),
                        w,
                        c,
                    );
                }),
            );
        let mut panel = column()
            .gap(px(8.))
            .child(column_title("My ExHentai tags"))
            .child(sets)
            .child(options)
            .child(meta("Set color", theme))
            .child(state.set_color.clone())
            .child(controls);
        if data.can_activate() {
            panel = panel
                .child(meta("Name and enable this empty provider slot.", theme))
                .child(state.set_name.clone())
                .child(self.button(
                    cx,
                    "create-tag-set",
                    Secondary,
                    "Create set in this slot",
                    |s, w, c| {
                        let name = read(&s.community.set_name, c);
                        s.community_job(Job::Write(Change::ActivateSet(name)), w, c);
                    },
                ));
        } else if data.sets.len() == 1 {
            panel = panel.child(meta("This account has no free tag set slot.", theme));
        } else {
            panel = panel.child(meta(
                "To create a set, select an empty disabled slot.",
                theme,
            ));
        }
        if state.filtering {
            panel = panel.child(self.tag_filter(cx));
        }
        if state.tag_id == 0 {
            panel = panel.child(state.tag.clone()).child(self.tag_finder(cx));
        } else {
            panel = panel.child(meta(format!("Editing {}", read(&state.tag, cx)), theme));
        }
        panel = panel
            .child(setting_row(
                "Weight (−99 to 99)",
                "",
                self.stepper(
                    cx,
                    "tag-weight",
                    read(&state.weight, cx),
                    |s, delta, w, c| {
                        let weight = read(&s.community.weight, c)
                            .trim()
                            .parse::<i32>()
                            .unwrap_or(0);
                        let step = if w.modifiers().shift { 10 } else { 1 };
                        let next = (weight + delta * step).clamp(-99, 99);
                        set(&s.community.weight, &next.to_string(), w, c);
                    },
                ),
                theme,
            ))
            .child(meta("Tag color (hex)", theme))
            .child(state.color.clone());
        let mut actions = row()
            .flex_wrap()
            .child(self.segmented(
                cx,
                "tag-state",
                &["Normal", "Watch", "Hide"].map(|l| self.tr(l).into()),
                if state.watch {
                    1
                } else if state.hide {
                    2
                } else {
                    0
                },
                |s, i, _, _| {
                    s.community.watch = i == 1;
                    s.community.hide = i == 2;
                },
            ))
            .child(self.button(
                cx,
                "save-user-tag",
                Primary,
                if state.tag_id == 0 {
                    "Add to set"
                } else {
                    "Save tag"
                },
                |s, w, c| {
                    let state = &mut s.community;
                    let Ok(weight) = read(&state.weight, c).trim().parse() else {
                        state.sets_note = "Enter a whole number between −99 and 99.".into();
                        state.sets_failed = true;
                        return;
                    };
                    let tag = Watched {
                        id: state.tag_id,
                        name: read(&state.tag, c).trim().to_owned(),
                        weight,
                        color: read(&state.color, c),
                        watch: state.watch,
                        hidden: state.hide,
                    };
                    s.community_job(Job::Write(Change::SaveTag(tag)), w, c);
                },
            ));
        if state.tag_id != 0 {
            actions = actions.child(self.button(
                cx,
                "cancel-tag-edit",
                Quiet,
                "Cancel edit",
                |s, w, c| s.community.edit_tag(None, w, c),
            ));
        }
        panel = panel.child(actions);
        let count = state.hits.len();
        if count == 0 {
            return panel.child(meta(
                if state.query.is_empty() {
                    "No tags in this set."
                } else {
                    "No matching tags."
                },
                theme,
            ));
        }
        panel.child(
            uniform_list(
                "tag-set-rows",
                count,
                cx.processor(|s, range: std::ops::Range<usize>, _, cx| {
                    range
                        .filter_map(|index| s.set_tag_row(index, cx))
                        .collect::<Vec<_>>()
                }),
            )
            .h(px(44. * count.min(8) as f32)),
        )
    }
    fn set_tag_row(&self, index: usize, cx: &Context<Self>) -> Option<Div> {
        let tag = self.community.hits.get(index)?;
        let theme = self.theme();
        let id = tag.id;
        let item = tag.clone();
        let status = self.tr(if tag.watch {
            "Watched"
        } else if tag.hidden {
            "Hidden"
        } else {
            "Normal"
        });
        Some(
            row()
                .w_full()
                .h(px(44.))
                .gap(px(14.))
                .border_b_1()
                .border_color(rgb(theme.rule))
                .child(namespace_name(&tag.name, theme).flex_1())
                .child(meta(
                    format!("{status} · {} · {}", tag.weight, tag.color),
                    theme,
                ))
                .child(self.button(
                    cx,
                    format!("edit-tag-{id}"),
                    Quiet,
                    "Edit",
                    move |s, w, c| s.community.edit_tag(Some(&item), w, c),
                ))
                .child(self.community_remove(
                    cx,
                    Confirm::RemoveTag(id),
                    "Remove tag from set",
                    Change::RemoveTag(id),
                )),
        )
    }
    fn tag_filter(&self, cx: &Context<Self>) -> Div {
        let state = &self.community;
        let mut tools = row()
            .flex_wrap()
            .child(div().flex_1().min_w(px(160.)).child(state.filter.clone()))
            .child(
                self.button(cx, "tag-filter-apply", Secondary, "Find", |s, _, c| {
                    s.community.query = read(&s.community.filter, c).trim().into();
                    s.community.filter_set();
                }),
            )
            .child(
                self.button(cx, "tag-filter-clear", Quiet, "Clear", |s, w, c| {
                    s.community.query.clear();
                    s.community.filter_set();
                    set(&s.community.filter, "", w, c);
                }),
            );
        if !state.query.is_empty() {
            for item in state.hits.iter().take(6) {
                let name = item.name.clone();
                tools = tools.child(self.button(
                    cx,
                    format!("tag-filter-{}", item.id),
                    Quiet,
                    name.clone(),
                    move |s, w, c| {
                        s.community.query = name.clone();
                        s.community.filter_set();
                        set(&s.community.filter, &name, w, c);
                    },
                ));
            }
        }
        tools
    }
    fn tag_finder(&self, cx: &Context<Self>) -> Div {
        let mut tools = row().flex_wrap();
        if self.community.finding {
            return tools.child(meta("Finding provider tags…", self.theme()));
        }
        tools = tools.child(self.button(
            cx,
            "find-provider-tag",
            Secondary,
            "Find provider tags",
            |s, _, cx| {
                let site = s
                    .active
                    .as_ref()
                    .map(|g| g.site)
                    .filter(|site| *site != Site::Local)
                    .unwrap_or(Site::Ex);
                let state = &mut s.community;
                let query = read(&state.tag, cx).trim().to_string();
                if state.finding || state.pending {
                    return;
                }
                if query.is_empty() || query.len() > 120 || query.contains(['@', '/', '\\', '\n']) {
                    state.error = true;
                    state.notice = "Enter a provider tag name of up to 120 bytes.".into();
                    return;
                }
                let marker = state.tag.entity_id();
                let ticket = state.ticket;
                state.finding = true;
                state.suggestions.clear();
                let locale = s.lib.locale.clone();
                let job = cx.background_spawn(async move {
                    let result = net::suggest_localized(site, &query, &locale);
                    (result, query)
                });
                cx.spawn(async move |this, cx| {
                    let (result, query) = job.await;
                    let _ = this.update(cx, |s, c| {
                        let settings = s.place() == Place::Settings;
                        let state = &mut s.community;
                        if marker != state.tag.entity_id() {
                            return;
                        }
                        state.finding = false;
                        c.notify();
                        if state.pending
                            || ticket != state.ticket
                            || read(&state.tag, c).trim() != query
                        {
                            return;
                        }
                        let failed = result.is_err();
                        let message = match result {
                            Ok(tags) if tags.is_empty() => "No matching provider tags.".into(),
                            Ok(tags) => {
                                state.suggestions = tags;
                                String::new()
                            }
                            Err(e) => e.to_string(),
                        };
                        if settings {
                            let state = &mut s.community;
                            state.sets_failed = failed;
                            state.sets_note = message;
                        } else {
                            state.error = failed;
                            state.notice = message;
                        }
                    });
                })
                .detach();
            },
        ));
        for tag in self.community.suggestions.iter().take(6) {
            let namespace = if tag.kind == "tag" {
                "other"
            } else {
                &tag.kind
            };
            let label = format!("{}:{}", namespace, tag.name);
            tools = tools.child(self.button(
                cx,
                format!("tag-pick-{label}"),
                Quiet,
                label.clone(),
                move |s, w, c| {
                    set(&s.community.tag, &label, w, c);
                    s.community.suggestions.clear();
                },
            ));
        }
        tools
    }
    pub(super) fn load_watch_colors(&mut self, cx: &mut Context<Self>) {
        if self.community.colors_started {
            return;
        }
        self.community.colors_started = true;
        let task = cx.background_spawn(async { net::community::watch_colors() });
        cx.spawn(async move |this, c| {
            let result = task.await;
            let _ = this.update(c, |s, c| {
                if let Ok(colors) = result {
                    for (id, tags) in colors {
                        s.community.highlights.entry(id).or_insert(tags);
                    }
                    c.notify();
                }
            });
        })
        .detach();
    }
    pub(super) fn watch_color(&self, site: Site, tag: &Tag) -> Option<u32> {
        if site != Site::Ex {
            return None;
        }
        self.community
            .highlights
            .values()
            .find_map(|tags| tags.get(tag).copied())
    }
    pub(super) fn watched_tags(&self, g: &Gallery, _cx: &Context<Self>) -> AnyElement {
        let mut colors = row().flex_wrap();
        for tag in &g.tags {
            if let Some(color) = self.watch_color(g.site, tag) {
                colors = colors.child(
                    div()
                        .border_l_4()
                        .border_color(rgb(color))
                        .pl(px(8.))
                        .child(self.tag_label(tag)),
                );
            }
        }
        colors.into_any_element()
    }
}
