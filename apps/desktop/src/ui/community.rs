use super::*;
use ButtonKind::{Danger, Primary, Quiet, Secondary, Selected};
use net::community::{Change, Discussion, Favorite, Snapshot, TagSet, Topic, View, Watched};

type Field = Entity<input::TextInput>;
fn set(field: &Field, value: &str, w: &Window, cx: &mut App) {
    field.update(cx, |x, c| x.set(value, w, c));
}
fn read(field: &Field, cx: &App) -> String {
    field.read(cx).content.to_string()
}
fn choice(yes: bool) -> ButtonKind {
    if yes { Selected } else { Secondary }
}

fn namespace_pill(name: &str, t: Theme) -> Div {
    let (kind, value) = name.split_once(':').unwrap_or(("other", name));
    let (fg, bg, border) = t.tag_colors(kind);
    div()
        .flex()
        .items_center()
        .gap(px(6.))
        .px(px(8.))
        .py(px(3.))
        .rounded(px(5.))
        .bg(rgb(bg))
        .border_1()
        .border_color(rgb(border))
        .text_size(px(12.))
        .text_color(rgb(fg))
        .child(div().size(px(6.)).rounded_full().bg(rgb(fg)))
        .when(name.contains(':'), |el| {
            el.child(
                div()
                    .text_size(px(11.))
                    .text_color(rgb(t.muted))
                    .child(format!("{kind}:")),
            )
        })
        .child(value.to_owned())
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
    pub(super) menu: bool,
    pub(super) history: bool,
    pub(super) thread: bool,
    pub(super) following: bool,
}

pub(super) struct Community {
    pub(super) pane: DetailsPane,
    colors_started: bool,
    was_open: bool,
    highlights: std::collections::BTreeMap<u32, HashMap<Tag, u32>>,
    filter: Field,
    filtering: bool,
    query: String,
    set_name: Field,
    suggestions: Vec<Tag>,
    finding: bool,
    saved_note: Option<String>,
    url: String,
    open: bool,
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
    votes: Option<u64>,
    show_status: bool,
    limit: usize,
}
impl Community {
    pub(super) fn busy(&self) -> bool {
        self.pending
    }
    pub(super) fn new(cx: &mut App) -> Self {
        Self {
            pane: DetailsPane::default(),
            colors_started: false,
            was_open: false,
            highlights: Default::default(),
            filter: input::create(cx, "Find a tag in this set"),
            filtering: false,
            query: String::new(),
            set_name: input::create(cx, "New tag set name"),
            suggestions: vec![],
            finding: false,
            saved_note: None,
            url: String::new(),
            open: false,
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
            votes: None,
            show_status: true,
            limit: 25,
        }
    }
    pub(super) fn close_thread(&mut self) {
        self.pane.thread = false;
        self.open = self.was_open;
        self.confirm = Confirm::None;
    }
    fn select(&mut self, url: &str, cx: &mut App) {
        if self.url != url {
            *self = Self {
                url: url.into(),
                pane: std::mem::take(&mut self.pane),
                colors_started: self.colors_started,
                highlights: std::mem::take(&mut self.highlights),
                ..Self::new(cx)
            };
        }
        self.open = true;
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
        self.limit = 25;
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
                    if self
                        .snapshot
                        .as_ref()
                        .is_none_or(|s| s.topic != snapshot.topic)
                    {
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
                self.votes = None;
            }
            _ => {}
        }
        self.snapshot = Some(Arc::new(snapshot));
    }
}

enum Job {
    Read(Topic),
    Write(Change),
}
impl Desk {
    fn community_job(&mut self, job: Job, w: &mut Window, cx: &mut Context<Self>) {
        let Some(g) = self.active.clone().filter(|g| g.site != Site::Local) else {
            return;
        };
        let state = &mut self.community;
        if state.pending || self.settings.changing_account() {
            return;
        }
        let writing = matches!(job, Job::Write(_));
        if writing && (state.url != g.url || !state.open || state.snapshot.is_none()) {
            return;
        }
        state.select(&g.url, cx);
        state.pending = true;
        state.confirm = Confirm::None;
        state.notice = if writing {
            "Submitting once…"
        } else {
            "Loading…"
        }
        .into();
        state.error = false;
        let marker = state.draft.entity_id();
        let old = state.snapshot.clone();
        let sort = match &job {
            Job::Write(Change::SortFavorites(published)) => Some(*published),
            _ => None,
        };
        let save_favorite = matches!(job, Job::Write(Change::Favorite(..)));
        let clear_draft = matches!(job, Job::Write(Change::Comment { .. }));
        let clear_reason = matches!(job, Job::Write(Change::Report(..)));
        let task = cx.background_spawn(async move {
            match job {
                Job::Read(topic) => Ok((String::new(), net::community::load(&g, topic))),
                Job::Write(change) => old.as_ref().expect("checked snapshot").submit(change),
            }
        });
        cx.spawn_in(w, async move |this, c| {
            let result = task.await;
            let _ = this.update_in(c, |s, w, cx| {
                let state = &mut s.community;
                if state.draft.entity_id() != marker {
                    return;
                }
                state.pending = false;
                match result {
                    Err(e) => {
                        state.error = true;
                        state.notice = e.to_string();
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
                        match updated {
                            Ok(view) => {
                                if let View::Favorite(f) = &view.view
                                    && let Some(published) = f.published
                                {
                                    s.lib.details.published_first = Some(published);
                                }
                                state.notice = notice;
                                state.loaded(view, &s.lib.details, w, cx);
                            }
                            Err(e) => {
                                if writing {
                                    state.snapshot = None;
                                }
                                state.error = true;
                                state.notice =
                                    format!("{notice} Could not load the latest view. {e}");
                            }
                        }
                        if sort.is_some()
                            || state.snapshot.as_ref().is_some_and(
                                |v| matches!(&v.view,View::Favorite(f) if f.published.is_some()),
                            )
                        {
                            s.save();
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn community_read(&self, cx: &Context<Self>, topic: Topic, label: impl Caption) -> AnyElement {
        self.button(
            cx,
            format!("community-{topic:?}"),
            Secondary,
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
                .child(self.community_action(
                    cx,
                    format!("confirm-{id}"),
                    format!("Confirm: {label}"),
                    Danger,
                    change,
                ))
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
    pub(super) fn community_bar(&self, g: &Gallery, cx: &Context<Self>) -> AnyElement {
        let state = &self.community;
        let t = self.theme();
        let current = state.url == g.url;
        let open = current && state.open;
        let mut panel = column()
            .w_full()
            .gap(px(10.))
            .p(px(16.))
            .rounded(px(8.))
            .bg(rgb(t.surface_1))
            .border_1()
            .border_color(rgb(t.rule))
            .flex_shrink_0();
        if state.pending && !current {
            return panel
                .child(meta("Another provider request is still running.", t))
                .into_any_element();
        }
        let mut controls = row()
            .flex_wrap()
            .child(heading(g.site.name(), 18.))
            .child(self.button(
                cx,
                "community-toggle",
                Secondary,
                if g.site == Site::Local {
                    if open {
                        "Hide local tags"
                    } else {
                        "Edit local tags"
                    }
                } else if open {
                    "Hide community"
                } else {
                    "Show community"
                },
                move |s, _, cx| {
                    if open {
                        s.community.open = false;
                        s.community.confirm = Confirm::None;
                    } else if let Some(g) = &s.active {
                        s.community.select(&g.url, cx);
                    }
                },
            ));
        if !state.pending && g.site != Site::Local {
            controls = controls.child(self.button(
                cx,
                "all-comments",
                Secondary,
                "All comments",
                move |s, w, c| {
                    s.community_job(Job::Read(Topic::Comments(1)), w, c);
                    s.community.was_open = open;
                    s.community.pane.thread = true;
                },
            ));
            if open {
                controls = controls
                    .child(self.community_read(cx, Topic::Comments(1), "Comments here"))
                    .child(self.community_read(cx, Topic::Favorite, "Provider favorite"));
                if g.site == Site::Nh {
                    controls = controls.child(self.community_read(
                        cx,
                        Topic::Blacklist,
                        "Provider blacklist",
                    ));
                } else {
                    controls = controls
                        .child(self.community_read(cx, Topic::Tags, "Tags and rating"))
                        .child(self.community_read(
                            cx,
                            Topic::TagSet(self.lib.details.tag_set.unwrap_or(1)),
                            "My tag sets",
                        ))
                        .child(self.community_read(cx, Topic::Statistics, "Statistics"));
                }
            }
        }
        panel = panel.child(controls);
        if !open {
            return panel.into_any_element();
        }
        if !state.notice.is_empty() {
            panel = panel.child(
                meta(state.notice.clone(), t).text_color(rgb(if state.error {
                    t.danger
                } else if state.pending {
                    t.attention
                } else {
                    t.primary
                })),
            );
        }
        if state.pending {
            return panel.into_any_element();
        }
        if self.lib.entries.iter().any(|book| book.url == g.url) {
            panel = panel.child(
                row()
                    .flex_wrap()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(160.))
                            .child(state.local_tag.clone()),
                    )
                    .child(self.button(
                        cx,
                        "add-local-tag",
                        Secondary,
                        "Add local tag",
                        |s, w, cx| {
                            let tag = Tag::new("local", &read(&s.community.local_tag, cx));
                            if tag.name.is_empty() || tag.name.len() > 256 {
                                s.community.notice = "Enter a tag of up to 256 bytes.".into();
                                s.community.error = true;
                                return;
                            }
                            s.change_local_tag(tag, true);
                            set(&s.community.local_tag, "", w, cx);
                        },
                    )),
            );
            for tag in g.tags.iter().filter(|tag| tag.kind == "local").cloned() {
                panel = panel.child(row().child(tag.name.clone()).child(self.button(
                    cx,
                    format!("remove-local-tag-{}", tag.name),
                    Quiet,
                    "Remove local tag",
                    move |s, _, _| s.change_local_tag(tag.clone(), false),
                )));
            }
        }
        if g.site == Site::Local {
            if !self.lib.entries.iter().any(|book| book.url == g.url) {
                panel = panel.child(meta("Save to Library to add local tags.", t));
            }
            return panel.into_any_element();
        }
        if state.error
            && self.lib.details.tag_set.is_some()
            && matches!(g.site, Site::Eh | Site::Ex)
        {
            panel = panel.child(self.button(
                cx,
                "tag-default-reset",
                Quiet,
                "Reset default and open first tag set",
                |s, w, c| {
                    s.lib.details.tag_set = None;
                    s.save();
                    s.community_job(Job::Read(Topic::TagSet(1)), w, c);
                },
            ));
        }
        let Some(snapshot) = &state.snapshot else {
            return panel
                .child(meta(
                    "Provider changes do not change your local shelves.",
                    t,
                ))
                .into_any_element();
        };
        if !snapshot.signed_in {
            panel = panel.child(meta(
                format!(
                    "Sign in to {} in Settings to submit changes.",
                    g.site.name()
                ),
                t,
            ));
        }
        let signed = snapshot.signed_in;
        match &snapshot.view {
            View::Comments(d) => {
                if let Topic::Comments(page) = snapshot.topic {
                    panel = panel.child(self.discussion(g, d, page, signed, cx));
                }
            }
            View::Favorite(f) => panel = panel.child(self.remote_favorite(g.site, f, cx)),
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
            View::Statistics(lines) => {
                panel = panel.child(heading("Gallery statistics", 18.));
                for line in lines {
                    panel = panel.child(line.clone());
                }
            }
            View::Tags { rating, tags } => {
                panel = panel.child(self.community_tags(rating, tags, signed, cx))
            }
            View::TagSet(set) => panel = panel.child(self.community_set(set, cx)),
            View::Blacklist { blocked, available } => {
                panel = panel
                    .child(heading(
                        format!("Provider blacklist · {}", blocked.len()),
                        18.,
                    ))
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
        }
        panel.into_any_element()
    }
    fn change_local_tag(&mut self, tag: Tag, add: bool) {
        let Some(active) = self
            .active
            .as_mut()
            .filter(|book| book.url == self.community.url)
        else {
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
    fn remote_favorite(&self, site: Site, f: &Favorite, cx: &Context<Self>) -> Div {
        let state = &self.community;
        let t = self.theme();
        let status = if let Some(n) = f.category {
            format!(
                "Saved on {}{}",
                site.name(),
                f.names.get(n).map_or(String::new(), |v| format!(" · {v}"))
            )
        } else {
            format!("Not saved on {}", site.name())
        };
        let mut panel = column()
            .gap(px(8.))
            .child(heading(status, 18.))
            .child(meta("Your local Favorites shelf stays separate.", t));
        let mut actions = row().flex_wrap();
        if site != Site::Nh {
            let mut options = row().flex_wrap();
            for (n, name) in f.names.iter().enumerate() {
                let count = f.counts.get(n).map_or(String::new(), |v| format!(" · {v}"));
                options = options.child(self.button(
                    cx,
                    format!("fav-cat-{n}"),
                    choice(state.selected == Some(n)),
                    format!("{name}{count}"),
                    move |s, _, _| s.community.selected = Some(n),
                ));
            }
            let default = self.lib.details.favorite_category.is_some()
                && state.selected == self.lib.details.favorite_category;
            panel = panel
                .child(options)
                .child(
                    row()
                        .flex_wrap()
                        .child(self.button(
                            cx,
                            "default-favorite-category",
                            Quiet,
                            if default {
                                "Clear default"
                            } else {
                                "Use as default"
                            },
                            move |s, _, _| {
                                s.lib.details.favorite_category =
                                    if default { None } else { s.community.selected };
                                s.save();
                            },
                        ))
                        .child(meta(f.slots.clone(), t)),
                )
                .child(state.note.clone());
            panel = panel.child(
                row()
                    .flex_wrap()
                    .child(meta("Provider favorites order", t))
                    .child(self.community_action(
                        cx,
                        "fav-sort-date",
                        "Set published first",
                        choice(f.published.or(self.lib.details.published_first) == Some(true)),
                        Change::SortFavorites(true),
                    ))
                    .child(self.community_action(
                        cx,
                        "fav-sort-saved",
                        "Set favorited first",
                        choice(f.published.or(self.lib.details.published_first) == Some(false)),
                        Change::SortFavorites(false),
                    )),
            );
        }
        if site == Site::Nh {
            actions = actions.child(self.community_read(
                cx,
                Topic::RandomFavorite,
                "Random provider favorite",
            ));
        }
        if site != Site::Nh || f.category.is_none() {
            actions = actions.child(self.button(
                cx,
                "save-provider-favorite",
                Primary,
                if f.category.is_none() {
                    "Add to provider favorites"
                } else {
                    "Save category and note"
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
            ));
        }
        if f.category.is_some() {
            actions = actions.child(self.community_remove(
                cx,
                Confirm::Remove,
                "Remove provider favorite",
                Change::Favorite(None, String::new()),
            ));
        }
        panel.child(actions)
    }
    fn discussion(
        &self,
        g: &Gallery,
        d: &Discussion,
        page: u32,
        signed: bool,
        cx: &Context<Self>,
    ) -> Div {
        let state = &self.community;
        let t = self.theme();
        let nh = g.site == Site::Nh;
        let mut panel = column().gap(px(8.));
        let mut pager = row().flex_wrap().child(heading(
            d.total
                .map_or_else(|| "Comments".into(), |n| format!("Comments · {n}")),
            18.,
        ));
        if d.pages > 1 {
            pager = pager.child(meta(format!("Page {page} of {}", d.pages), t));
            if page > 1 {
                pager = pager.child(self.button(
                    cx,
                    "comments-previous",
                    Secondary,
                    "Previous",
                    move |s, w, c| s.community_job(Job::Read(Topic::Comments(page - 1)), w, c),
                ));
            }
            if page < d.pages {
                pager = pager.child(self.community_read(cx, Topic::Comments(page + 1), "Next"));
            }
        }
        panel = panel.child(pager);
        if signed {
            let edit = state.edit;
            let mut actions = row().flex_wrap().child(self.button(
                cx,
                "post-comment",
                Primary,
                if edit.is_some() {
                    "Save public edit"
                } else {
                    "Post public comment"
                },
                move |s, w, c| {
                    let body = read(&s.community.draft, c);
                    s.community_job(Job::Write(Change::Comment { edit, body }), w, c);
                },
            ));
            if edit.is_some() {
                actions = actions.child(self.button(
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
            if nh {
                if let Ok(url) = net::community::comment_site(g) {
                    actions = actions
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
                            Secondary,
                            "Open nhentai",
                            move |s, _, c| s.provider_page(&url, c),
                        ));
                }
                actions = actions
                    .children(self.close_provider_control(cx))
                    .child(self.button(
                        cx,
                        "refresh-comment-status",
                        Quiet,
                        "Refresh comments",
                        |s, w, c| s.community_job(Job::Read(Topic::Comments(1)), w, c),
                    ));
                panel=panel.child(meta(
                    "If verification is required, post on nhentai. Opening the site does not send or copy your draft. Refresh to see the result.",
                    t,
                ));
            }
            panel = panel.child(state.draft.clone()).child(actions);
        }
        let visible = d
            .comments
            .iter()
            .filter(|c| {
                !self
                    .lib
                    .blocking
                    .comment_on(g.site, c.user_id, &c.author, &c.body, c.score)
            })
            .collect::<Vec<_>>();
        if d.comments.is_empty() {
            return panel.child(meta("No comments on this page.", t));
        }
        if visible.len() < d.comments.len() {
            panel = panel.child(meta(
                format!("{} hidden by local rules", d.comments.len() - visible.len()),
                t,
            ));
        }
        for c in visible.iter().take(state.limit) {
            let id = c.id;
            let mut header = row()
                .flex_wrap()
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(c.author.clone()),
                )
                .child(meta(self.lib.maintenance.provider_time(&c.when), t));
            if let Some(score) = c.score {
                header = header.child(meta(format!("Score {score}"), t));
            }
            if !c.votes.is_empty() {
                header = header.child(self.button(
                    cx,
                    format!("votes-{id}"),
                    Quiet,
                    "Vote details",
                    move |s, _, _| {
                        s.community.votes = (s.community.votes != Some(id)).then_some(id)
                    },
                ));
            }
            panel = panel
                .child(header)
                .child(div().w_full().child(c.body.clone()));
            if state.votes == Some(id) {
                panel = panel.child(meta(c.votes.clone(), t));
            }
            let mut tools = row().flex_wrap();
            for (index, url) in c.links.iter().cloned().enumerate() {
                tools = tools.child(self.button(
                    cx,
                    format!("comment-link-{id}-{index}"),
                    Quiet,
                    format!("Open gallery link {}", index + 1),
                    move |s, _, _| s.open_link(url.clone()),
                ));
            }
            if !c.own && !c.author.is_empty() {
                let author = c.author.clone();
                tools = tools.child(self.button(
                    cx,
                    format!("block-user-{id}"),
                    Quiet,
                    "Block author locally",
                    move |s, _, _| {
                        s.block_author(&author);
                    },
                ));
            }
            if signed {
                match (nh, c.own) {
                    (true, true) => {
                        tools = tools.child(self.community_remove(
                            cx,
                            Confirm::Delete(id),
                            "Delete public comment",
                            Change::Delete(id),
                        ))
                    }
                    (true, false) => {
                        tools = tools.child(self.button(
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
                        ))
                    }
                    (false, true) => {
                        let body = c.body.clone();
                        tools = tools.child(self.button(
                            cx,
                            format!("edit-{id}"),
                            Secondary,
                            "Edit",
                            move |s, w, c| {
                                s.community.edit = Some(id);
                                set(&s.community.draft, &body, w, c);
                                s.community.draft.focus_handle(c).focus(w, c);
                            },
                        ));
                    }
                    (false, false) => {
                        for (up, name) in [(true, "Upvote"), (false, "Downvote")] {
                            if c.vote == if up { 1 } else { -1 } {
                                tools = tools.child(meta(format!("{name} recorded"), t));
                            } else {
                                tools = tools.child(self.community_action(
                                    cx,
                                    format!("vote-{id}-{up}"),
                                    name,
                                    Secondary,
                                    Change::Vote(id, up),
                                ));
                            }
                        }
                    }
                }
            }
            panel = panel.child(tools);
            if state.report == Some(id) && nh && signed {
                let mut reasons = row().flex_wrap();
                for (key, name) in [
                    ("spam", "Spam"),
                    ("doxxing", "Doxxing"),
                    ("threats", "Threats"),
                    ("csam", "Child abuse"),
                    ("other", "Other"),
                ] {
                    reasons = reasons.child(self.button(
                        cx,
                        format!("reason-{key}"),
                        choice(state.category == key),
                        name,
                        move |s, _, _| s.community.category = key,
                    ));
                }
                panel = panel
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
        }
        if visible.len() > state.limit {
            panel = panel.child(self.button(
                cx,
                "more-comments",
                Secondary,
                "Show more comments",
                |s, _, _| s.community.limit += 25,
            ));
        }
        panel
    }
    fn community_tags(
        &self,
        rating: &str,
        tags: &[(String, i8)],
        signed: bool,
        cx: &Context<Self>,
    ) -> Div {
        let state = &self.community;
        let theme = self.theme();
        let mut panel = column()
            .gap(px(8.))
            .child(heading("Provider rating", 18.))
            .child(meta(rating.to_owned(), theme));
        if signed {
            let mut stars = row().flex_wrap().child(meta("Rate this gallery", theme));
            for n in 1..=10 {
                stars = stars.child(self.community_action(
                    cx,
                    format!("rating-{n}"),
                    format!("{} ★", f32::from(n) / 2.),
                    Secondary,
                    Change::Rate(n),
                ));
            }
            panel = panel
                .child(stars)
                .child(state.tag.clone())
                .child(self.find_tags(cx))
                .child(
                    row()
                        .flex_wrap()
                        .child(self.button(
                            cx,
                            "provider-tag-add",
                            Primary,
                            "Add provider tag",
                            |s, w, c| {
                                let tag = read(&s.community.tag, c).trim().to_owned();
                                s.community_job(Job::Write(Change::Tag(tag, true)), w, c);
                            },
                        ))
                        .child(self.button(
                            cx,
                            "show-tag-votes",
                            Quiet,
                            if state.show_status {
                                "Hide vote status"
                            } else {
                                "Show vote status"
                            },
                            |s, _, _| s.community.show_status = !s.community.show_status,
                        )),
                );
        }
        for (name, vote) in tags {
            let mut line = row().flex_wrap().child(name.clone());
            if signed {
                for (up, label) in [(true, "Upvote"), (false, "Downvote")] {
                    if *vote == if up { 1 } else { -1 } {
                        if state.show_status {
                            line = line.child(meta(format!("{label} recorded"), theme));
                        }
                    } else {
                        line = line.child(self.community_action(
                            cx,
                            format!("tag-vote-{name}-{up}"),
                            label,
                            Secondary,
                            Change::Tag(name.clone(), up),
                        ));
                    }
                }
            }
            panel = panel.child(line);
        }
        panel
    }
    fn community_set(&self, data: &TagSet, cx: &Context<Self>) -> Div {
        let state = &self.community;
        let theme = self.theme();
        let Some(Topic::TagSet(n)) = state.snapshot.as_ref().map(|s| s.topic) else {
            return column();
        };
        let mut options = row().flex_wrap();
        for (id, name) in &data.sets {
            let id = *id;
            options = options.child(self.button(
                cx,
                format!("tag-set-{id}"),
                choice(id == n),
                name.clone(),
                move |s, w, c| s.community_job(Job::Read(Topic::TagSet(id)), w, c),
            ));
        }
        let default = self.lib.details.tag_set == Some(n);
        options = options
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
                    state.limit = 25;
                    set(&state.filter, "", w, c);
                    if state.filtering {
                        state.filter.focus_handle(c).focus(w, c);
                    }
                },
            ));
        let controls = row()
            .flex_wrap()
            .child(self.button(
                cx,
                "set-enabled",
                choice(state.enabled),
                if state.enabled { "Enabled" } else { "Disabled" },
                |s, _, _| s.community.enabled = !s.community.enabled,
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
            .child(heading("My E-Hentai tags", 18.))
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
            panel = panel.child(self.tag_filter(data, cx));
        }
        if state.tag_id == 0 {
            panel = panel.child(state.tag.clone()).child(self.find_tags(cx));
        } else {
            panel = panel.child(meta(format!("Editing {}", read(&state.tag, cx)), theme));
        }
        panel = panel
            .child(meta("Weight (−99 to 99) and tag color", theme))
            .child(
                row()
                    .child(div().flex_1().child(state.weight.clone()))
                    .child(div().flex_1().child(state.color.clone())),
            );
        let mut actions = row()
            .flex_wrap()
            .child(
                self.button(cx, "tag-watch", choice(state.watch), "Watch", |s, _, _| {
                    s.community.watch = !s.community.watch;
                    if s.community.watch {
                        s.community.hide = false;
                    }
                }),
            )
            .child(
                self.button(cx, "tag-hide", choice(state.hide), "Hide", |s, _, _| {
                    s.community.hide = !s.community.hide;
                    if s.community.hide {
                        s.community.watch = false;
                    }
                }),
            )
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
                        state.notice = "Enter a whole number between −99 and 99.".into();
                        state.error = true;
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
        let hits = data.search(&state.query);
        if hits.is_empty() {
            panel = panel.child(meta(
                if state.query.is_empty() {
                    "No tags in this set."
                } else {
                    "No matching tags."
                },
                theme,
            ));
        }
        for &tag in hits.iter().take(state.limit) {
            let id = tag.id;
            let item = tag.clone();
            let status = if tag.watch {
                "Watched"
            } else if tag.hidden {
                "Hidden"
            } else {
                "Normal"
            };
            panel = panel.child(
                row()
                    .flex_wrap()
                    .p(px(8.))
                    .rounded(px(6.))
                    .bg(rgb(theme.surface_2))
                    .border_1()
                    .border_color(rgb(theme.rule))
                    .child(namespace_pill(&tag.name, theme))
                    .child(meta(
                        format!("{status} · {} · {}", tag.weight, tag.color),
                        theme,
                    ))
                    .child(self.button(
                        cx,
                        format!("edit-tag-{id}"),
                        Secondary,
                        "Edit",
                        move |s, w, c| s.community.edit_tag(Some(&item), w, c),
                    ))
                    .child(self.community_remove(
                        cx,
                        Confirm::RemoveTag(id),
                        "Remove tag from set",
                        Change::RemoveTag(id),
                    )),
            );
        }
        if hits.len() > state.limit {
            panel = panel.child(self.button(
                cx,
                "more-tags",
                Secondary,
                "Show more tags",
                |s, _, _| s.community.limit += 25,
            ));
        }
        panel
    }
}

impl Desk {
    pub(super) fn comment_thread(&self, g: &Gallery, cx: &Context<Self>) -> AnyElement {
        let state = &self.community;
        let mut body = column().gap(px(12.)).child(
            row()
                .child(self.icon_button(
                    cx,
                    "thread-back",
                    Icon::Back,
                    "Back to gallery",
                    Self::back,
                ))
                .child(heading("All comments", 24.)),
        );
        if !state.notice.is_empty() {
            body = body.child(meta(state.notice.clone(), self.theme()));
        }
        if !state.pending && state.url == g.url {
            if let Some(snapshot) = &state.snapshot
                && let (Topic::Comments(page), View::Comments(d)) = (snapshot.topic, &snapshot.view)
            {
                if !snapshot.signed_in {
                    body = body.child(meta("Sign in to comment.", self.theme()));
                }
                body = body.child(self.discussion(g, d, page, snapshot.signed_in, cx));
            } else {
                body = body.child(self.community_read(cx, Topic::Comments(1), "Retry comments"));
            }
        }
        div()
            .id("gallery-comment-thread")
            .size_full()
            .min_h_0()
            .overflow_y_scroll()
            .child(body)
            .into_any_element()
    }
    fn tag_filter(&self, data: &TagSet, cx: &Context<Self>) -> Div {
        let state = &self.community;
        let mut tools = row()
            .flex_wrap()
            .child(div().flex_1().min_w(px(160.)).child(state.filter.clone()))
            .child(
                self.button(cx, "tag-filter-apply", Secondary, "Find", |s, _, c| {
                    s.community.query = read(&s.community.filter, c).trim().into();
                    s.community.limit = 25;
                }),
            )
            .child(
                self.button(cx, "tag-filter-clear", Quiet, "Clear", |s, w, c| {
                    s.community.query.clear();
                    s.community.limit = 25;
                    set(&s.community.filter, "", w, c);
                }),
            );
        if !state.query.is_empty() {
            for item in data.search(&state.query).into_iter().take(6) {
                let name = item.name.clone();
                tools = tools.child(self.button(
                    cx,
                    format!("tag-filter-{}", item.id),
                    Quiet,
                    name.clone(),
                    move |s, w, c| {
                        s.community.query = name.clone();
                        set(&s.community.filter, &name, w, c);
                        s.community.limit = 25;
                    },
                ));
            }
        }
        tools
    }
    fn find_tags(&self, cx: &Context<Self>) -> Div {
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
                let Some(site) = s.active.as_ref().map(|g| g.site) else {
                    return;
                };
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
                let topic = state.snapshot.as_ref().map(|v| v.topic);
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
                        let state = &mut s.community;
                        if marker != state.tag.entity_id() {
                            return;
                        }
                        state.finding = false;
                        c.notify();
                        if state.pending
                            || topic != state.snapshot.as_ref().map(|v| v.topic)
                            || read(&state.tag, c).trim() != query
                        {
                            return;
                        }
                        state.error = result.is_err();
                        state.notice = match result {
                            Ok(tags) if tags.is_empty() => "No matching provider tags.".into(),
                            Ok(tags) => {
                                state.suggestions = tags;
                                String::new()
                            }
                            Err(e) => e.to_string(),
                        };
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
        if !matches!(site, Site::Eh | Site::Ex) {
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
