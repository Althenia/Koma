use super::*;
use crate::ui::settings::actions;
use ButtonKind::{Danger, Primary, Quiet, Secondary};
use std::{
    collections::BTreeSet,
    hash::{DefaultHasher, Hash, Hasher},
};

enum Picker {
    Sync,
    Export,
    Import,
}

struct Listing {
    path: PathBuf,
    report: FolderReport,
    holds: HashMap<String, (usize, usize)>,
}

fn listing(path: PathBuf, report: FolderReport) -> Listing {
    let holds = SnapshotFolder::open(&path).map_or_else(
        |_| HashMap::new(),
        |folder| {
            report
                .files
                .iter()
                .filter(|file| file.state.ready() && path == root().join("Backups"))
                .filter_map(|file| {
                    let snapshot = folder.read(&file.code).ok()?;
                    let count = |kind| snapshot.count(kind).unwrap_or_default();
                    Some((
                        file.code.clone(),
                        (count(RecordType::Books), count(RecordType::Searches)),
                    ))
                })
                .collect()
        },
    );
    Listing {
        path,
        report,
        holds,
    }
}

struct Review {
    snapshot: Snapshot,
    code: Option<String>,
    changes: RecordReview,
    differing: HashMap<&'static str, usize>,
    deletion: Option<(PathBuf, String)>,
}

pub(super) struct Records {
    expression: Entity<input::TextInput>,
    code: Entity<input::TextInput>,
    field: BlockField,
    pattern: BlockPattern,
    draft: Vec<BlockCondition>,
    editing: Option<BlockRule>,
    removing: Option<BlockRule>,
    selected: Vec<RecordType>,
    listing: Option<Listing>,
    backups: Option<Listing>,
    listed: bool,
    found: (String, Vec<String>),
    site: Option<Site>,
    take: bool,
    review: Option<Review>,
    busy: bool,
    folder_checked: Option<Result<SyncHealth, ()>>,
    last_published: Option<String>,
    notice: String,
    error: bool,
}

impl Records {
    pub(super) fn new(cx: &mut App) -> Self {
        Self {
            expression: input::create(cx, "Rule expression"),
            code: input::create(cx, "Share code"),
            field: BlockField::Title,
            pattern: BlockPattern::Contains,
            draft: Vec::new(),
            editing: None,
            removing: None,
            selected: RecordType::ALL.to_vec(),
            listing: None,
            backups: None,
            listed: false,
            found: Default::default(),
            site: None,
            take: false,
            review: None,
            busy: false,
            folder_checked: None,
            last_published: None,
            notice: String::new(),
            error: false,
        }
    }

    fn place(&mut self, path: PathBuf, found: Option<Listing>) {
        if path == root().join("Backups") {
            self.backups = found;
        } else {
            self.listing = found;
        }
    }

    fn listed_at(&mut self, path: &std::path::Path) -> Option<&mut Listing> {
        [&mut self.backups, &mut self.listing]
            .into_iter()
            .flatten()
            .find(|list| list.path == path)
    }

    fn message(&mut self, text: impl Into<String>, error: bool) {
        self.notice = text.into();
        self.error = error;
    }
}

fn whole_library(copy: &async_channel::Receiver<Library>) -> Result<Library, &'static str> {
    copy.recv_blocking()
        .map_err(|_| "Could not read the library. Try again.")
}

struct Merge {
    snapshot: Snapshot,
    types: Vec<RecordType>,
    changes: Option<RecordReview>,
    resolution: Resolution,
}

impl Merge {
    fn apply(&self, lib: &mut Library) -> Result<(), &'static str> {
        let reviewed;
        let changes = match &self.changes {
            Some(changes) => changes,
            None => {
                reviewed = self.snapshot.review(lib, &self.types)?;
                &reviewed
            }
        };
        self.snapshot
            .merge(lib, &self.types, changes, self.resolution)
    }

    fn merged(&self, mut lib: Library) -> Result<Library, &'static str> {
        self.apply(&mut lib)?;
        Ok(lib)
    }
}

fn local_backups() -> Result<SnapshotFolder, &'static str> {
    let path = root().join("Backups");
    std::fs::create_dir_all(&path).map_err(|_| "Cannot open local backups. Library unchanged.")?;
    SnapshotFolder::open(&path)
}

const ROW: f32 = 66.;

fn line(name: String, note: String, controls: Div, t: Theme) -> AnyElement {
    row()
        .w_full()
        .h(px(ROW))
        .gap(px(18.))
        .border_b_1()
        .border_color(rgb(t.rule))
        .child(
            column()
                .flex_1()
                .min_w_0()
                .child(title(name).truncate())
                .child(meta(note, t).truncate()),
        )
        .child(controls)
        .into_any_element()
}

const PLACES: [(Option<Site>, &str); 3] = [
    (None, "Both sites"),
    (Some(Site::Ex), "ExHentai"),
    (Some(Site::Nh), "nhentai"),
];

fn describe(c: &BlockCondition) -> String {
    format!("{:?} {} {}", c.field, c.pattern.label(), c.value)
}

impl Desk {
    fn save_block(
        &mut self,
        conditions: Vec<BlockCondition>,
        site: Option<Site>,
        original: Option<&BlockRule>,
    ) -> bool {
        if self.protected {
            self.status = "Recover the library before changing rules.".into();
            return false;
        }
        let mut rule = match BlockRule::try_from(conditions) {
            Ok(rule) => rule,
            Err(message) => {
                self.status = message.into();
                return false;
            }
        };
        rule.site = site;
        let rules = &mut self.lib.blocking.rules;
        if rules
            .iter()
            .any(|r| r.same_as(&rule) && original != Some(r))
        {
            self.status = "That rule already exists.".into();
            return false;
        }
        if let Some(old) = original {
            let Some(slot) = rules.iter_mut().find(|r| *r == old) else {
                self.status = "Rule changed. Cancel and edit it again.".into();
                return false;
            };
            rule.enabled = old.enabled;
            *slot = rule;
        } else {
            rules.push(rule);
        }
        self.invalidate();
        self.save();
        self.status = if original.is_some() {
            "Rule saved."
        } else {
            "Blocked locally. Manage rules in Settings."
        }
        .into();
        true
    }

    pub(super) fn quick_block(&mut self, field: BlockField, text: &str) {
        self.save_block(
            vec![BlockCondition {
                field,
                pattern: BlockPattern::Equal,
                value: text.to_owned(),
            }],
            None,
            None,
        );
    }

    pub(super) fn block_author(&mut self, author: &str) {
        self.quick_block(BlockField::User, author);
    }

    fn clear_draft(&mut self, w: &Window, cx: &mut Context<Self>) {
        self.records
            .expression
            .update(cx, |input, cx| input.set("", w, cx));
        self.records.draft.clear();
        self.records.editing = None;
        self.records.site = None;
    }

    fn submit_rule(&mut self, save: bool, w: &Window, cx: &mut Context<Self>) {
        let state = &self.records;
        let mut conditions = state.draft.clone();
        let text = state.expression.read(cx).content.trim();
        if !save || !text.is_empty() {
            conditions.push(BlockCondition {
                field: state.field,
                pattern: state.pattern,
                value: text.into(),
            });
        }
        if save {
            let (editing, site) = (state.editing.clone(), state.site);
            if self.save_block(conditions, site, editing.as_ref()) {
                self.clear_draft(w, cx);
            }
        } else if let Err(msg) = BlockRule::try_from(conditions.clone()) {
            self.status = msg.into();
        } else {
            self.records.draft = conditions;
            self.records
                .expression
                .update(cx, |input, cx| input.set("", w, cx));
            self.status.clear();
        }
    }

    pub(super) fn watch_rule_input(&self, cx: &mut Context<Self>) {
        cx.observe(&self.records.expression, |_, _, cx| cx.notify())
            .detach();
    }

    pub(super) fn find_tags(&mut self, cx: &mut Context<Self>) {
        let typed = if self.records.field == BlockField::Tag {
            let text = &self.records.expression.read(cx).content;
            text.trim().to_lowercase()
        } else {
            String::new()
        };
        if typed == self.records.found.0 {
            return;
        }
        let mut names = BTreeSet::new();
        if !typed.is_empty() {
            for tag in self.lib.entries.iter().flat_map(|book| &book.tags) {
                if tag.kind == "uploader" {
                    continue;
                }
                let name = format!("{}:{}", tag.kind, tag.name);
                let low = name.to_lowercase();
                if low != typed && low.contains(&typed) {
                    names.insert(name);
                }
            }
        }
        self.records.found = (typed, names.into_iter().take(8).collect());
    }

    fn rule_row(&self, at: usize, cx: &Context<Self>) -> Option<AnyElement> {
        let t = self.theme();
        let rule = self.lib.blocking.rules.get(at)?;
        let description = rule
            .conditions()
            .iter()
            .map(describe)
            .collect::<Vec<_>>()
            .join("  AND  ");
        let mut identity = DefaultHasher::new();
        rule.conditions().hash(&mut identity);
        rule.site.hash(&mut identity);
        let index = identity.finish();
        let toggle = rule.clone();
        let edit = rule.clone();
        let remove = rule.clone();
        let mut controls = actions().flex_shrink_0();
        if self.records.removing.as_ref() == Some(rule) {
            controls = controls
                .child("Remove this rule?")
                .child(self.button(
                    cx,
                    format!("rule-remove-confirm-{index}"),
                    Danger,
                    "Remove rule",
                    move |s, w, c| {
                        if s.records.editing.as_ref() == Some(&remove) {
                            s.clear_draft(w, c);
                        }
                        s.lib.blocking.rules.retain(|other| other != &remove);
                        s.records.removing = None;
                        s.save();
                        s.invalidate();
                        s.status = "Rule removed.".into();
                    },
                ))
                .child(
                    self.button(cx, "rule-remove-cancel", Quiet, "Cancel", |s, _, _| {
                        s.records.removing = None
                    }),
                );
        } else {
            controls = controls
                .child(self.button(
                    cx,
                    format!("rule-edit-{index}"),
                    Secondary,
                    "Edit",
                    move |s, w, c| {
                        s.clear_draft(w, c);
                        s.records.draft = edit.conditions().to_vec();
                        s.records.editing = Some(edit.clone());
                        s.records.site = edit.site;
                        s.records.removing = None;
                    },
                ))
                .child(self.button(
                    cx,
                    format!("rule-remove-{index}"),
                    Quiet,
                    "Remove",
                    move |s, _, _| s.records.removing = Some(remove.clone()),
                ));
        }
        let switch = self.switch(
            cx,
            format!("rule-toggle-{index}"),
            "Rule on",
            rule.enabled,
            move |s, _, _| {
                if let Some(current) = s.lib.blocking.rules.iter_mut().find(|r| **r == toggle) {
                    current.enabled = !current.enabled;
                    if s.records.editing.as_ref() == Some(&toggle) {
                        s.records.editing = Some(current.clone());
                    }
                    s.save();
                    s.invalidate();
                }
            },
        );
        let place = PLACES
            .iter()
            .find(|(site, _)| *site == rule.site)
            .map_or("Both sites", |(_, name)| *name);
        Some(line(
            description,
            self.tr(place).to_owned(),
            controls.child(switch),
            t,
        ))
    }

    pub(super) fn rule_settings(&self, cx: &Context<Self>) -> Div {
        let t = self.theme();
        let r = &self.records;
        let on = self.lib.blocking.built_in;
        let intro = format!(
            "{} {} {}",
            self.tr("Books that match stay out of every list."),
            self.lib.blocking.hidden_today(),
            self.tr("were hidden today.")
        );
        let mut panel = column().w_full().child(meta(intro, t));
        let count = self.lib.blocking.rules.len();
        let list = if count == 0 {
            meta("No custom rules.", t).into_any_element()
        } else {
            uniform_list(
                "block-rules",
                count,
                cx.processor(|s, range: std::ops::Range<usize>, _, cx| {
                    range
                        .filter_map(|at| s.rule_row(at, cx))
                        .collect::<Vec<_>>()
                }),
            )
            .h(px(ROW * count.min(8) as f32))
            .into_any_element()
        };
        if r.editing.is_some() {
            panel = panel.child(title("Edit rule"));
        }
        for (i, c) in r.draft.iter().enumerate() {
            let condition = c.clone();
            panel = panel.child(
                row()
                    .flex_wrap()
                    .child(describe(c))
                    .child(self.button(
                        cx,
                        format!("condition-edit-{i}"),
                        Quiet,
                        "Revise",
                        move |s, w, cx| {
                            s.records.field = condition.field;
                            s.records.pattern = condition.pattern;
                            s.records
                                .expression
                                .update(cx, |input, cx| input.set(&condition.value, w, cx));
                            s.records.draft.remove(i);
                        },
                    ))
                    .child(self.button(
                        cx,
                        format!("condition-remove-{i}"),
                        Quiet,
                        "Drop",
                        move |s, _, _| {
                            s.records.draft.remove(i);
                        },
                    )),
            );
        }
        let field_name = |field: BlockField| {
            if field == BlockField::UserId {
                "User ID".to_string()
            } else {
                format!("{field:?}")
            }
        };
        let fields = self.pick(
            cx,
            "block-field",
            "Field",
            BlockField::ALL
                .iter()
                .map(|f| (format!("block-field-{f:?}"), field_name(*f)))
                .collect(),
            BlockField::ALL
                .iter()
                .position(|f| *f == r.field)
                .unwrap_or_default(),
            |s, i, _, _| {
                let field = BlockField::ALL[i];
                s.records.field = field;
                if !field.patterns().contains(&s.records.pattern) {
                    s.records.pattern = field.patterns()[0];
                }
            },
        );
        let choices = r.field.patterns();
        let patterns = self.pick(
            cx,
            "block-pattern",
            "Match",
            choices
                .iter()
                .map(|p| {
                    (
                        format!("block-pattern-{p:?}"),
                        self.tr(p.label()).to_owned(),
                    )
                })
                .collect(),
            choices
                .iter()
                .position(|p| *p == r.pattern)
                .unwrap_or_default(),
            move |s, i, _, _| s.records.pattern = choices[i],
        );
        let places = self.pick(
            cx,
            "block-site",
            "Both sites",
            PLACES
                .iter()
                .map(|(_, name)| (format!("block-site-{name}"), self.tr(name).to_owned()))
                .collect(),
            PLACES
                .iter()
                .position(|(site, _)| *site == r.site)
                .unwrap_or_default(),
            |s, i, _, _| s.records.site = PLACES[i].0,
        );
        let mut found = row().flex_wrap().gap(px(18.));
        for name in &r.found.1 {
            let value = name.clone();
            found = found.child(self.button(
                cx,
                format!("block-found-{name}"),
                Quiet,
                name.clone(),
                move |s, w, c| {
                    s.records.pattern = BlockPattern::Equal;
                    s.records
                        .expression
                        .update(c, |input, c| input.set(&value, w, c));
                },
            ));
        }
        panel
            .child(
                row()
                    .flex_wrap()
                    .items_center()
                    .py(px(10.))
                    .child(fields)
                    .child(patterns)
                    .child(div().flex_1().min_w(px(160.)).child(r.expression.clone()))
                    .child(places)
                    .child(self.button(cx, "block-save", Primary, "Block", |s, w, c| {
                        s.submit_rule(true, w, c)
                    })),
            )
            .child(found)
            .child(
                actions()
                    .justify_start()
                    .child(
                        self.button(cx, "block-add", Secondary, "Add condition", |s, w, c| {
                            s.submit_rule(false, w, c)
                        }),
                    )
                    .child(self.button(cx, "block-cancel", Quiet, "Cancel", |s, w, c| {
                        s.clear_draft(w, c)
                    })),
            )
            .child(list)
            .child(self.toggle_row(
                cx,
                "block-built-in",
                "Hide comments with links and insults",
                "Uses the list that comes with Koma",
                on,
                |s, _, _| {
                    s.lib.blocking.built_in = !s.lib.blocking.built_in;
                    s.save();
                    s.invalidate();
                },
            ))
    }

    fn record_job<T: Send + 'static>(
        &mut self,
        cx: &mut Context<Self>,
        task: impl FnOnce() -> Result<T, &'static str> + Send + 'static,
        done: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    ) {
        if self.records.busy {
            return;
        }
        self.records.busy = true;
        self.records.message("Working…", false);
        let job = cx.background_spawn(async move { task() });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |s, cx| {
                s.records.busy = false;
                match result {
                    Ok(value) => done(s, value, cx),
                    Err(msg) => s.records.message(msg, true),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn choose_records(&mut self, mode: Picker, cx: &mut Context<Self>) {
        if self.records.busy {
            return;
        }
        let file = matches!(mode, Picker::Import);
        let prompt = match mode {
            Picker::Import => "Choose Koma snapshot",
            Picker::Export => "Export to folder",
            Picker::Sync => "Use trusted synchronized folder",
        };
        let selection = cx.prompt_for_paths(PathPromptOptions {
            files: file,
            directories: !file,
            multiple: false,
            prompt: Some(prompt.into()),
        });
        self.records.busy = true;
        self.records.message(prompt, false);
        cx.spawn(async move |this, cx| {
            let result = selection.await;
            let _ = this.update(cx, |s, cx| {
                s.records.busy = false;
                match result {
                    Ok(Ok(Some(mut paths))) if !paths.is_empty() => {
                        let path = paths.remove(0);
                        match mode {
                            Picker::Sync => s.list_records(path, true, cx),
                            Picker::Import => s.record_job(
                                cx,
                                move || SnapshotFolder::import(&path),
                                |s, snapshot, _| s.review_records(snapshot, None, None),
                            ),
                            Picker::Export => s.publish_records(path, false, cx),
                        }
                    }
                    Ok(Ok(_)) => s.records.message("No changes made.", false),
                    _ => s
                        .records
                        .message("Cannot open the picker. Try again.", true),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn list_records(&mut self, path: PathBuf, connect: bool, cx: &mut Context<Self>) {
        let local = path == root().join("Backups");
        if !local {
            self.records.listing = None;
        }
        let checking = path == std::path::Path::new(&self.lib.sync_folder);
        self.record_job(
            cx,
            move || {
                if connect && path.starts_with(root()) {
                    return Err("Choose a synchronized folder outside the Koma profile.");
                }
                if path == root().join("Backups") {
                    std::fs::create_dir_all(&path).map_err(|_| "Cannot open local backups.")?;
                }
                let report = SnapshotFolder::open(&path).and_then(|folder| folder.inspect());
                Ok(report.map(|report| listing(path, report)))
            },
            move |s, result, _| {
                if checking || (connect && result.is_ok()) {
                    s.records.folder_checked = Some(
                        result
                            .as_ref()
                            .map(|list| list.report.provider)
                            .map_err(|_| ()),
                    );
                }
                let list = match result {
                    Ok(list) => list,
                    Err(msg) => {
                        s.records.message(msg, true);
                        return;
                    }
                };
                if connect {
                    let Some(path) = list.path.to_str() else {
                        s.records
                            .message("Choose a folder with a readable name.", true);
                        return;
                    };
                    s.lib.sync_folder = path.into();
                    s.save();
                }
                if local {
                    s.records.message("", false);
                } else {
                    s.records.message(
                        format!("Folder available · {} snapshots", list.report.files.len()),
                        false,
                    );
                }
                s.records.place(list.path.clone(), Some(list));
            },
        );
    }

    fn publish_records(&mut self, path: PathBuf, backup: bool, cx: &mut Context<Self>) {
        let types = if backup {
            RecordType::ALL.to_vec()
        } else {
            self.records.selected.clone()
        };
        let copy = self.writer.copy();
        let synced = !backup && path == std::path::Path::new(&self.lib.sync_folder);
        let previous = self.records.last_published.clone();
        self.record_job(
            cx,
            move || {
                if backup {
                    std::fs::create_dir_all(&path)
                        .map_err(|_| "Cannot create local backup folder.")?;
                }
                let folder = SnapshotFolder::open(&path)?;
                let lib = whole_library(&copy)?;
                let code = if backup {
                    folder.back_up(&lib)?
                } else if synced {
                    folder.publish_selected(&lib, &types, previous.as_deref())?
                } else {
                    folder.publish(&lib, &types)?
                };
                let report = folder.inspect().map(|report| listing(path.clone(), report));
                Ok((path, code, report))
            },
            move |s, (path, code, report), _| {
                let mut notice = format!("Saved {code}.koma.json on this device.");
                if synced {
                    if s.records.last_published.as_ref() == Some(&code) {
                        notice = format!("Already saved as {code}. No duplicate created.");
                    }
                    s.records.last_published = Some(code);
                    s.records.folder_checked =
                        Some(report.as_ref().map(|r| r.report.provider).map_err(|_| ()));
                    notice.push_str(" Check your sync app for delivery.");
                }
                if synced || s.records.listed_at(&path).is_some() {
                    let found = report.ok();
                    let missing = found.is_none();
                    s.records.place(path, found);
                    if missing {
                        notice.push_str(" Cannot refresh the folder.");
                    }
                }
                s.records.message(notice, false);
            },
        );
    }

    fn download_records(&mut self, path: PathBuf, code: String, cx: &mut Context<Self>) {
        if self.records.busy || path != std::path::Path::new(&self.lib.sync_folder) {
            return;
        }
        self.record_job(
            cx,
            move || {
                let folder = SnapshotFolder::open(&path)?;
                let result = folder.download(&code);
                let report = folder.inspect().map(|report| listing(path.clone(), report));
                Ok((path, code, result, report))
            },
            |s, (path, code, result, report), _| {
                s.records.folder_checked =
                    Some(report.as_ref().map(|r| r.report.provider).map_err(|_| ()));
                s.records.place(path, report.ok());
                match result {
                    Ok(snapshot) => s.review_records(snapshot, Some(code), None),
                    Err(msg) => s.records.message(msg, true),
                }
            },
        );
        self.records
            .message("Downloading the selected snapshot for review…", false);
    }

    fn open_records(&mut self, path: PathBuf, code: String, delete: bool, cx: &mut Context<Self>) {
        self.record_job(
            cx,
            move || {
                let snapshot = SnapshotFolder::open(&path)?.read(&code)?;
                Ok((snapshot, code.clone(), delete.then_some((path, code))))
            },
            |s, (snapshot, code, deletion), _| s.review_records(snapshot, Some(code), deletion),
        );
    }

    fn review_records(
        &mut self,
        snapshot: Snapshot,
        code: Option<String>,
        deletion: Option<(PathBuf, String)>,
    ) {
        let types = if deletion.is_some() {
            &RecordType::ALL[..]
        } else {
            self.records.selected.as_slice()
        };
        let empty = Library::default();
        self.records.take = false;
        match snapshot.review(
            if deletion.is_some() {
                &empty
            } else {
                &self.lib
            },
            types,
        ) {
            Ok(changes) => {
                let differing = RecordType::ALL
                    .into_iter()
                    .map(|kind| (kind.label(), snapshot.differing(&self.lib, kind)))
                    .collect();
                self.records.review = Some(Review {
                    differing,
                    snapshot,
                    code,
                    changes,
                    deletion,
                });
                self.records.message("Review snapshot", false);
            }
            Err(message) => self.records.message(message, true),
        }
    }

    pub(super) fn load_backups(&mut self, cx: &mut Context<Self>) {
        if !self.records.listed && !self.records.busy && !self.protected {
            self.records.listed = true;
            self.list_records(root().join("Backups"), false, cx);
        }
    }

    fn bring_in(
        &mut self,
        merge: &Merge,
        merged: Result<Library, &'static str>,
        seen: u64,
        cx: &Context<Self>,
    ) -> Result<(), &'static str> {
        let unused = if self.writer.changes() == seen {
            let mut lib = merged?;
            std::mem::swap(&mut lib.transfers, &mut self.lib.transfers);
            std::mem::swap(&mut lib.transfer_options, &mut self.lib.transfer_options);
            Some(std::mem::replace(&mut self.lib, lib))
        } else {
            merge.apply(&mut self.lib)?;
            merged.ok()
        };
        cx.background_spawn(async move { drop(unused) }).detach();
        self.writer.start_over();
        self.invalidate();
        self.save();
        Ok(())
    }

    fn restore_records(&mut self, path: PathBuf, code: String, cx: &mut Context<Self>) {
        let seen = self.writer.changes();
        let copy = self.writer.copy();
        self.record_job(
            cx,
            move || {
                let snapshot = SnapshotFolder::open(&path)?.read(&code)?;
                let types = RecordType::ALL
                    .into_iter()
                    .filter(|kind| snapshot.count(*kind).is_some())
                    .collect();
                let merge = Merge {
                    snapshot,
                    types,
                    changes: None,
                    resolution: Resolution::KeepLocal,
                };
                let merged = merge.merged(whole_library(&copy)?);
                Ok((merge, merged))
            },
            move |s, (merge, merged), cx| match s.bring_in(&merge, merged, seen, cx) {
                Ok(()) => s
                    .records
                    .message("Restored. Current places were kept.", false),
                Err(msg) => s.records.message(msg, true),
            },
        );
    }

    fn delete_records(&mut self, cx: &mut Context<Self>) {
        let Some(Review {
            snapshot,
            deletion: Some((path, code)),
            ..
        }) = self.records.review.take()
        else {
            return;
        };
        self.record_job(
            cx,
            move || {
                SnapshotFolder::open(&path)?.delete(&code, &snapshot)?;
                Ok(code)
            },
            |s, code, _| {
                for list in [&mut s.records.backups, &mut s.records.listing]
                    .into_iter()
                    .flatten()
                {
                    list.report.files.retain(|file| file.code != code);
                }
                if s.records.last_published.as_ref() == Some(&code) {
                    s.records.last_published = None;
                }
                s.records
                    .message("Snapshot removed locally. Library unchanged.", false);
            },
        );
    }

    fn save_reviewed(&mut self, cx: &mut Context<Self>) {
        if self.records.busy {
            return;
        }
        let Some(review) = self.records.review.take() else {
            return;
        };
        let types = self.records.selected.clone();
        self.record_job(
            cx,
            move || {
                let result = local_backups()
                    .and_then(|folder| folder.save_selected(&review.snapshot, &types));
                Ok((review, result))
            },
            |s, (review, result), _| {
                s.records.review = Some(review);
                match result {
                    Ok(code) => {
                        s.records.message(
                            format!("Saved {code} in Local backups. Library unchanged."),
                            false,
                        );
                        if let Some(list) = s.records.listed_at(&root().join("Backups")) {
                            list.report.files.insert(
                                0,
                                SnapshotFile {
                                    code,
                                    state: SnapshotState::Local,
                                },
                            );
                        }
                    }
                    Err(msg) => s.records.message(msg, true),
                }
            },
        );
    }

    fn merge_records(&mut self, resolution: Resolution, cx: &mut Context<Self>) {
        if self.records.busy {
            return;
        }
        let Some(review) = self.records.review.take() else {
            return;
        };
        let merge = Merge {
            snapshot: review.snapshot,
            types: self.records.selected.clone(),
            changes: Some(review.changes),
            resolution,
        };
        let seen = self.writer.changes();
        let copy = self.writer.copy();
        self.record_job(
            cx,
            move || {
                merge.snapshot.verify_source()?;
                let lib = whole_library(&copy)?;
                let saved = match &merge.changes {
                    Some(changes) if resolution == Resolution::UseIncoming => {
                        Some(local_backups()?.preserve_conflicts(&lib, changes)?)
                    }
                    _ => None,
                };
                let merged = merge.merged(lib);
                Ok((merge, saved, merged))
            },
            move |s, (merge, saved, merged), cx| {
                match s.bring_in(&merge, merged, seen, cx) {
                    Ok(()) => s
                        .records
                        .message("Merged selected records into the library.", false),
                    Err(msg) => s.records.message(msg, true),
                }
                if let Some(code) = saved {
                    s.records.notice = format!(
                        "{} {}",
                        s.translated(&s.records.notice),
                        s.tr("Prior records saved as {code} in Local backups.")
                            .replace("{code}", &code)
                    );
                    if let Some(list) = s.records.listed_at(&root().join("Backups")) {
                        list.report.files.insert(
                            0,
                            SnapshotFile {
                                code,
                                state: SnapshotState::Local,
                            },
                        );
                    }
                }
            },
        );
    }

    fn review_panel(&self, review: &Review, cx: &Context<Self>) -> Div {
        let t = self.theme();
        let mut panel = column().gap_2();
        if let Some(code) = &review.code {
            let when = snapshot_title(code).unwrap_or_else(|| code.clone());
            panel = panel.child(meta(
                format!("{when}. {}", self.tr("Choose what comes back.")),
                t,
            ));
        }
        for kind in RecordType::ALL {
            let Some(n) = review.snapshot.count(kind) else {
                continue;
            };
            if review.deletion.is_some() {
                panel = panel.child(meta(format!("{} · {n}", self.tr(kind.label())), t));
                continue;
            }
            let differing = review
                .differing
                .get(kind.label())
                .copied()
                .unwrap_or_default();
            let status = match (kind, differing) {
                (_, 0) => self.tr("Same as now").to_owned(),
                (RecordType::Books, n) => format!("{n} {}", self.tr("are not in your library now")),
                (RecordType::Positions, n) => format!("{n} {}", self.tr("are different from now")),
                (_, n) => format!("{n} {}", self.tr("are new")),
            };
            let chosen = self.check(
                cx,
                format!("records-type-{kind:?}"),
                format!("{} {n}", self.tr(kind.label())),
                self.records.selected.contains(&kind),
                move |s, _, _| {
                    if s.records.selected.contains(&kind) {
                        s.records.selected.retain(|t| *t != kind);
                    } else {
                        s.records.selected.push(kind);
                    }
                },
            );
            panel = panel.child(
                row()
                    .flex_wrap()
                    .justify_between()
                    .min_h(px(56.))
                    .py(px(6.))
                    .child(chosen)
                    .child(meta(status, t)),
            );
        }
        let mut actions = row().flex_wrap();
        if let Some((_, code)) = &review.deletion {
            panel = panel.child(
                self.tr("Delete {code} permanently? This may remove it from other devices.")
                    .replace("{code}", code),
            );
            actions = actions.child(self.button(
                cx,
                "snapshot-delete-confirm",
                Danger,
                "Delete snapshot",
                |s, _, c| s.delete_records(c),
            ));
        } else {
            let changes = &review.changes;
            let conflict = changes.conflicts();
            if conflict {
                let choice = self.choices(
                    cx,
                    "backup-differences",
                    &["Keep now", "Take the backup"],
                    usize::from(self.records.take),
                    |s, i, _, _| s.records.take = i == 1,
                );
                let first = changes.positions.first().map_or_else(String::new, |p| {
                    format!(
                        "{}: {} {} {}, {} {} {}",
                        p.title,
                        self.tr("page"),
                        p.local,
                        self.tr("now"),
                        self.tr("page"),
                        p.incoming,
                        self.tr("in the backup")
                    )
                });
                panel = panel.child(setting_row("Some places are different", first, choice, t));
                panel = panel.child(meta(
                    "Taking the backup first saves a copy of what it replaces.",
                    t,
                ));
            }
            for (conditions, enabled) in &changes.rule_changes {
                let name = conditions
                    .iter()
                    .map(describe)
                    .collect::<Vec<_>>()
                    .join(" AND ");
                panel = panel.child(
                    self.tr(if *enabled {
                        "{name} · Incoming rule is on"
                    } else {
                        "{name} · Incoming rule is off"
                    })
                    .replace("{name}", &name),
                );
            }
            for search in &changes.search_changes {
                panel = panel.child(
                    self.tr("Incoming quick search replaces {name}")
                        .replace("{name}", &search.name),
                );
            }
            panel = panel.child(meta(
                "New records are added once. Existing books and unselected data stay in place.",
                t,
            ));
            for p in changes.positions.iter().skip(1) {
                panel = panel.child(
                    self.tr("{title} · Local page {here} · Incoming page {there}")
                        .replace("{here}", &p.local.to_string())
                        .replace("{there}", &p.incoming.to_string())
                        .replace("{title}", &p.title),
                );
            }
            if let Some(on) = changes.built_in {
                panel = panel.child(self.tr(if on {
                    "Incoming rules enable the built-in list."
                } else {
                    "Incoming rules disable the built-in list."
                }));
            }
            if changes.history_overflow > 0 {
                panel = panel.child(self.tr("Search history holds 50 entries. The last {n} searches from the lower-priority set will be omitted.").replace("{n}", &changes.history_overflow.to_string()));
            }
            let kinds = self
                .records
                .selected
                .iter()
                .filter(|kind| review.snapshot.count(**kind).is_some())
                .count();
            actions = actions.child(self.button(
                cx,
                "merge",
                Primary,
                format!("{} {kinds} {}", self.tr("Bring back"), self.tr("kinds")),
                |s, _, c| {
                    let resolution = if s.records.take {
                        Resolution::UseIncoming
                    } else {
                        Resolution::KeepLocal
                    };
                    s.merge_records(resolution, c);
                },
            ));
            actions = actions.child(self.button(
                cx,
                "snapshot-local-copy",
                Secondary,
                "Save selected locally",
                |s, _, c| s.save_reviewed(c),
            ));
        }
        panel.child(actions.child(
            self.button(cx, "snapshot-cancel", Quiet, "Back", |s, _, _| {
                s.records.review = None;
                s.records.message("No changes made.", false);
            }),
        ))
    }

    pub(super) fn reviewing_backup(&self) -> bool {
        self.records.review.is_some()
    }

    pub(super) fn record_settings(&self, cx: &Context<Self>) -> AnyElement {
        let r = &self.records;
        let t = self.theme();
        if self.protected {
            return meta("Recover the library before changing records.", t).into_any_element();
        }
        let mut panel = column().gap_2().w_full().child(
            told(r.notice.clone(), t)
                .w_full()
                .min_h(px(19.))
                .when(r.busy, |d| d.truncate())
                .text_color(rgb(if r.error { t.coral } else { t.accent })),
        );
        if r.busy {
            return panel.into_any_element();
        }
        if let Some(review) = &r.review {
            return panel
                .child(self.review_panel(review, cx))
                .into_any_element();
        }
        panel = panel.child(section_title("Backup", t)).child(setting_row(
            "Back up now",
            "Library, places, searches, rules. No passwords.",
            actions()
                .child(
                    self.button(cx, "records-backup", Primary, "Back up", |s, _, c| {
                        s.publish_records(root().join("Backups"), true, c)
                    }),
                )
                .child(
                    self.button(cx, "records-export", Secondary, "Export…", |s, _, c| {
                        s.choose_records(Picker::Export, c)
                    }),
                )
                .child(
                    self.button(cx, "records-import", Secondary, "Import…", |s, _, c| {
                        s.choose_records(Picker::Import, c)
                    }),
                )
                .into_any_element(),
            t,
        ));
        if let Some(list) = &r.backups {
            panel = panel.child(self.snapshot_rows(list, true, cx));
        }
        let connected = !self.lib.sync_folder.is_empty();
        let shared = self.switch(
            cx,
            "records-shared",
            "Shared folder",
            connected,
            move |s, w, c| {
                if !connected {
                    s.choose_records(Picker::Sync, c);
                    return;
                }
                s.records.last_published = None;
                s.records.folder_checked = None;
                s.lib.sync_folder.clear();
                s.save();
                s.records.listing = None;
                s.records.code.update(c, |i, c| i.set("", w, c));
                s.records
                    .message("Disconnected. Files remain in the folder.", false);
            },
        );
        panel = panel.child(setting_row(
            "Shared folder",
            "Use the same library on another computer through a folder another app already syncs",
            shared,
            t,
        ));
        if connected {
            panel = panel
                .child(meta("Anyone with access to the folder can read what you publish. Koma does not sign in or upload.", t))
                .child(meta(self.lib.sync_folder.clone(), t).w_full().truncate())
                .child(told(
                    match r.folder_checked {
                        None => "Folder not checked yet. Refresh to check access.".to_owned(),
                        Some(Ok(provider)) => {
                            format!("Last check: folder readable. {}", provider.description())
                        }
                        Some(Err(())) => {
                            "Last check: folder unavailable. Reconnect and refresh.".to_owned()
                        }
                    },
                    t,
                ))
                .child(
                    row()
                        .flex_wrap()
                        .child(self.button(
                            cx,
                            "records-publish",
                            Secondary,
                            "Publish",
                            |s, _, c| {
                                s.publish_records(PathBuf::from(&s.lib.sync_folder), false, c)
                            },
                        ))
                        .child(self.button(
                            cx,
                            "records-refresh",
                            Secondary,
                            "Refresh",
                            |s, _, c| s.list_records(PathBuf::from(&s.lib.sync_folder), false, c),
                        )),
                )
                .child(r.code.clone())
                .child(row().child(self.button(
                    cx,
                    "records-code",
                    Secondary,
                    "Review share code",
                    |s, _, c| {
                        let code = s.records.code.read(c).content.trim().to_owned();
                        s.open_records(PathBuf::from(&s.lib.sync_folder), code, false, c);
                    },
                )));
        }
        if let Some(list) = &r.listing {
            panel = panel
                .child(title("Folder snapshots"))
                .child(self.snapshot_rows(list, false, cx));
        }
        panel.into_any_element()
    }

    fn snapshot_rows(&self, list: &Listing, local: bool, cx: &Context<Self>) -> AnyElement {
        let count = list.report.files.len();
        if count == 0 {
            return meta("No snapshots yet.", self.theme()).into_any_element();
        }
        uniform_list(
            if local {
                "local-backups"
            } else {
                "folder-snapshots"
            },
            count,
            cx.processor(move |s, range: std::ops::Range<usize>, _, cx| {
                range
                    .filter_map(|at| s.snapshot_row(at, local, cx))
                    .collect::<Vec<_>>()
            }),
        )
        .h(px(ROW * count.min(8) as f32))
        .into_any_element()
    }

    fn snapshot_row(&self, at: usize, local: bool, cx: &Context<Self>) -> Option<AnyElement> {
        let t = self.theme();
        let list = if local {
            self.records.backups.as_ref()?
        } else {
            self.records.listing.as_ref()?
        };
        let file = list.report.files.get(at)?;
        let code = &file.code;
        let when = snapshot_title(code).unwrap_or_else(|| code.clone());
        let note = if !file.state.ready() {
            file.state.description().to_string()
        } else {
            list.holds.get(code).map_or_else(
                || code.clone(),
                |(books, searches)| {
                    format!(
                        "{books} {}, {searches} {}",
                        self.tr("books"),
                        self.tr("saved searches")
                    )
                },
            )
        };
        let mut controls = actions().flex_shrink_0();
        if !local && file.state == SnapshotState::OnlineOnly {
            let path = list.path.clone();
            let id = code.clone();
            controls = controls.child(self.button(
                cx,
                format!("download-snapshot-{code}"),
                Secondary,
                "Download for review",
                move |s, _, c| s.download_records(path.clone(), id.clone(), c),
            ));
        }
        if file.state.ready() {
            let (path, id) = (list.path.clone(), code.clone());
            let (target, key) = (path.clone(), id.clone());
            controls = controls.child(self.button(
                cx,
                format!("restore-{code}"),
                Secondary,
                "Look inside",
                move |s, _, c| s.open_records(path.clone(), id.clone(), false, c),
            ));
            if local {
                let (from, kept) = (list.path.clone(), code.clone());
                controls = controls.child(self.button(
                    cx,
                    format!("bring-back-{code}"),
                    Secondary,
                    "Restore",
                    move |s, _, c| s.restore_records(from.clone(), kept.clone(), c),
                ));
            }
            if !local {
                let share = code.clone();
                controls = controls.child(self.button(
                    cx,
                    format!("copy-{code}"),
                    Quiet,
                    "Copy code",
                    move |s, _, c| {
                        let code = share.clone();
                        let path = PathBuf::from(&s.lib.sync_folder);
                        s.record_job(
                            c,
                            move || {
                                SnapshotFolder::open(&path)?.read(&code)?;
                                Ok(code)
                            },
                            |s, code, c| {
                                if copy_text(&code, c) {
                                    s.records.message("Share code copied.", false);
                                } else {
                                    s.records.message(
                                        "Clipboard unavailable. Try copying the code again.",
                                        true,
                                    );
                                }
                            },
                        );
                    },
                ));
            }
            if list.report.provider.can_delete() {
                controls = controls.child(self.button(
                    cx,
                    format!("delete-{code}"),
                    Quiet,
                    "Delete…",
                    move |s, _, c| s.open_records(target.clone(), key.clone(), true, c),
                ));
            } else {
                controls = controls.child(meta("Refresh after sync settles to delete.", t));
            }
        }
        Some(line(when, note, controls, t))
    }
}
