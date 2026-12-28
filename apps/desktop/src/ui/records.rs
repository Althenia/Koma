use super::*;
use ButtonKind::{Danger, Primary, Quiet, Secondary, Selected};
use std::hash::{DefaultHasher, Hash, Hasher};

enum Picker {
    Sync,
    Export,
    Import,
}

struct Listing {
    path: PathBuf,
    report: FolderReport,
}

struct Review {
    snapshot: Snapshot,
    code: Option<String>,
    changes: RecordReview,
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
            review: None,
            busy: false,
            folder_checked: None,
            last_published: None,
            notice: String::new(),
            error: false,
        }
    }

    fn message(&mut self, text: impl Into<String>, error: bool) {
        self.notice = text.into();
        self.error = error;
    }
}

fn local_backups() -> Result<SnapshotFolder, &'static str> {
    let path = root().join("Backups");
    std::fs::create_dir_all(&path).map_err(|_| "Cannot open local backups. Library unchanged.")?;
    SnapshotFolder::open(&path)
}

fn describe(c: &BlockCondition) -> String {
    format!("{:?} {} {}", c.field, c.pattern.label(), c.value)
}

impl Desk {
    fn save_block(
        &mut self,
        conditions: Vec<BlockCondition>,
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
        let rules = &mut self.lib.blocking.rules;
        if rules
            .iter()
            .any(|r| r.conditions() == rule.conditions() && original != Some(r))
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

    fn quick_block(&mut self, field: BlockField, text: &str) {
        self.save_block(
            vec![BlockCondition {
                field,
                pattern: BlockPattern::Equal,
                value: text.to_owned(),
            }],
            None,
        );
    }

    pub(super) fn block_author(&mut self, author: &str) {
        self.quick_block(BlockField::User, author);
    }

    pub(super) fn block_actions(&self, g: &Gallery, cx: &Context<Self>) -> AnyElement {
        let mut actions = row().flex_wrap();
        if g.site != Site::Local {
            let url = g.url.clone();
            actions = actions.child(self.button(
                cx,
                "block-gallery",
                Quiet,
                "Block gallery",
                move |s, _, _| s.quick_block(BlockField::Gallery, &url),
            ));
        }
        let title = g.title.clone();
        actions =
            actions.child(
                self.button(cx, "block-title", Quiet, "Block title", move |s, _, _| {
                    s.quick_block(BlockField::Title, &title)
                }),
            );
        if let Some(uploader) = g.tags.iter().find(|t| t.kind == "uploader") {
            let name = uploader.name.clone();
            actions = actions.child(self.button(
                cx,
                "block-uploader",
                Quiet,
                "Block uploader",
                move |s, _, _| s.quick_block(BlockField::Uploader, &name),
            ));
        }
        actions.into_any_element()
    }

    fn clear_draft(&mut self, w: &Window, cx: &mut Context<Self>) {
        self.records
            .expression
            .update(cx, |input, cx| input.set("", w, cx));
        self.records.draft.clear();
        self.records.editing = None;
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
            let editing = state.editing.clone();
            if self.save_block(conditions, editing.as_ref()) {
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

    fn rule_settings(&self, cx: &Context<Self>) -> Div {
        let t = self.theme();
        let r = &self.records;
        let on = self.lib.blocking.built_in;
        let mut panel=column().w_full().gap_2().child(heading("Block rules",18.))
            .child(meta("Rules hide matches without removing books. Each condition in a rule must match. Any matching rule hides the item.",t))
            .child(row().child(self.button(cx,"block-built-in",if on{Selected}else{Secondary},if on{"Built-in comment list · On"}else{"Built-in comment list · Off"},|s,_,_|{
                s.lib.blocking.built_in = !s.lib.blocking.built_in;
                s.save();
                s.invalidate();
            })));
        if self.lib.blocking.rules.is_empty() {
            panel = panel.child(meta("No custom rules.", t));
        }
        for rule in &self.lib.blocking.rules {
            let description = rule
                .conditions()
                .iter()
                .map(describe)
                .collect::<Vec<_>>()
                .join("  AND  ");
            let mut identity = DefaultHasher::new();
            rule.conditions().hash(&mut identity);
            let index = identity.finish();
            let toggle = rule.clone();
            let edit = rule.clone();
            let remove = rule.clone();
            let mut actions = row().flex_wrap();
            if r.removing.as_ref() == Some(rule) {
                actions = actions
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
                actions = actions
                    .child(self.button(
                        cx,
                        format!("rule-toggle-{index}"),
                        if rule.enabled { Selected } else { Secondary },
                        if rule.enabled {
                            "On · Disable"
                        } else {
                            "Off · Enable"
                        },
                        move |s, _, _| {
                            if let Some(current) =
                                s.lib.blocking.rules.iter_mut().find(|r| **r == toggle)
                            {
                                current.enabled = !current.enabled;
                                if s.records.editing.as_ref() == Some(&toggle) {
                                    s.records.editing = Some(current.clone());
                                }
                                s.save();
                                s.invalidate();
                                s.status = if toggle.enabled {
                                    "Rule disabled."
                                } else {
                                    "Rule enabled."
                                }
                                .into();
                            }
                        },
                    ))
                    .child(self.button(
                        cx,
                        format!("rule-edit-{index}"),
                        Secondary,
                        "Edit",
                        move |s, w, c| {
                            s.clear_draft(w, c);
                            s.records.draft = edit.conditions().to_vec();
                            s.records.editing = Some(edit.clone());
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
            panel = panel.child(meta(description, t)).child(actions);
        }
        panel = panel.child(title(if r.editing.is_some() {
            "Edit rule"
        } else {
            "New rule"
        }));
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
        let mut fields = row().flex_wrap();
        for field in BlockField::ALL {
            fields = fields.child(self.button(
                cx,
                format!("block-field-{field:?}"),
                if field == r.field { Selected } else { Quiet },
                if field == BlockField::UserId {
                    "User ID".to_string()
                } else {
                    format!("{field:?}")
                },
                move |s, _, _| {
                    s.records.field = field;
                    if !field.patterns().contains(&s.records.pattern) {
                        s.records.pattern = field.patterns()[0];
                    }
                },
            ));
        }
        let mut patterns = row().flex_wrap();
        for &pattern in r.field.patterns() {
            patterns = patterns.child(self.button(
                cx,
                format!("block-pattern-{pattern:?}"),
                if pattern == r.pattern {
                    Selected
                } else {
                    Quiet
                },
                pattern.label(),
                move |s, _, _| s.records.pattern = pattern,
            ));
        }
        panel.child(fields).child(patterns)
            .child(meta("Exact tags use namespace:name. Gallery accepts a gallery link or numeric ID. Regex is case-sensitive.",t))
            .child(r.expression.clone()).child(row().flex_wrap()
                .child(self.button(cx,"block-add",Secondary,"Add condition",|s,w,c|s.submit_rule(false,w,c)))
                .child(self.button(cx,"block-save",Primary,"Save rule",|s,w,c|s.submit_rule(true,w,c)))
                .child(self.button(cx,"block-cancel",Quiet,"Cancel",|s,w,c|s.clear_draft(w,c))))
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
        self.records.listing = None;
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
                Ok(report.map(|report| Listing { path, report }))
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
                s.records.message(
                    format!("Folder available · {} snapshots", list.report.files.len()),
                    false,
                );
                s.records.listing = Some(list);
            },
        );
    }

    fn publish_records(&mut self, path: PathBuf, backup: bool, cx: &mut Context<Self>) {
        let types = if backup {
            RecordType::ALL.to_vec()
        } else {
            self.records.selected.clone()
        };
        let lib = self.lib.clone();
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
                let code = if synced {
                    folder.publish_selected(&lib, &types, previous.as_deref())?
                } else {
                    folder.publish(&lib, &types)?
                };
                Ok((path, code, folder.inspect()))
            },
            move |s, (path, code, report), _| {
                let mut notice = format!("Saved {code}.koma.json on this device.");
                if synced {
                    if s.records.last_published.as_ref() == Some(&code) {
                        notice = format!("Already saved as {code}. No duplicate created.");
                    }
                    s.records.last_published = Some(code);
                    s.records.folder_checked =
                        Some(report.as_ref().map(|r| r.provider).map_err(|_| ()));
                    notice.push_str(" Check your sync app for delivery.");
                }
                if synced
                    || s.records
                        .listing
                        .as_ref()
                        .is_some_and(|list| list.path == path)
                {
                    s.records.listing = report.ok().map(|report| Listing { path, report });
                    if s.records.listing.is_none() {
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
                Ok((path, code, result, folder.inspect()))
            },
            |s, (path, code, result, report), _| {
                s.records.folder_checked =
                    Some(report.as_ref().map(|r| r.provider).map_err(|_| ()));
                s.records.listing = report.ok().map(|report| Listing { path, report });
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
        match snapshot.review(
            if deletion.is_some() {
                &empty
            } else {
                &self.lib
            },
            types,
        ) {
            Ok(changes) => {
                self.records.review = Some(Review {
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
                if let Some(list) = &mut s.records.listing {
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
                        if let Some(list) = &mut s.records.listing
                            && list.path == root().join("Backups")
                        {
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
        let local = (resolution == Resolution::UseIncoming).then(|| self.lib.clone());
        self.record_job(
            cx,
            move || {
                review.snapshot.verify_source()?;
                let saved = if let Some(lib) = local {
                    Some(local_backups()?.preserve_conflicts(&lib, &review.changes)?)
                } else {
                    None
                };
                Ok((review, saved))
            },
            move |s, (review, saved), _| {
                match review.snapshot.merge(
                    &mut s.lib,
                    &s.records.selected,
                    &review.changes,
                    resolution,
                ) {
                    Ok(()) => {
                        s.invalidate();
                        s.save();
                        s.records
                            .message("Merged selected records into the library.", false);
                    }
                    Err(msg) => s.records.message(msg, true),
                }
                if let Some(code) = saved {
                    s.records
                        .notice
                        .push_str(&format!(" Prior records saved as {code} in Local backups."));
                    if let Some(list) = &mut s.records.listing
                        && list.path == root().join("Backups")
                    {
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
            panel = panel.child(title(code.clone()));
        }
        for kind in RecordType::ALL {
            if let Some(n) = review.snapshot.count(kind)
                && (review.deletion.is_some() || self.records.selected.contains(&kind))
            {
                panel = panel.child(meta(format!("{} · {n}", kind.label()), t));
            }
        }
        let mut actions = row().flex_wrap();
        if let Some((_, code)) = &review.deletion {
            panel = panel.child(format!(
                "Delete {code} permanently? This may remove it from other devices."
            ));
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
                panel=panel.child(meta("Using incoming changes saves a recovery copy of the affected local records first.",t));
            }
            for (conditions, enabled) in &changes.rule_changes {
                let name = conditions
                    .iter()
                    .map(describe)
                    .collect::<Vec<_>>()
                    .join(" AND ");
                panel = panel.child(format!(
                    "{name} · Incoming rule is {}",
                    if *enabled { "on" } else { "off" }
                ));
            }
            for search in &changes.search_changes {
                panel = panel.child(format!("Incoming quick search replaces {}", search.name));
            }
            panel = panel.child(meta(
                "New records are added once. Existing books and unselected data stay in place.",
                t,
            ));
            for p in &changes.positions {
                panel = panel.child(format!(
                    "{} · Local page {} · Incoming page {}",
                    p.title, p.local, p.incoming
                ));
            }
            if let Some(on) = changes.built_in {
                panel = panel.child(if on {
                    "Incoming rules enable the built-in list."
                } else {
                    "Incoming rules disable the built-in list."
                });
            }
            if changes.history_overflow > 0 {
                panel=panel.child(format!("Search history holds 50 entries. The last {} searches from the lower-priority set will be omitted.",changes.history_overflow));
            }
            actions = actions.child(self.button(
                cx,
                "merge-keep",
                Primary,
                if conflict {
                    "Merge · Keep local conflicts"
                } else {
                    "Merge records"
                },
                |s, _, c| s.merge_records(Resolution::KeepLocal, c),
            ));
            if conflict {
                actions = actions.child(self.button(
                    cx,
                    "merge-use",
                    Danger,
                    "Merge · Use incoming conflicts",
                    |s, _, c| s.merge_records(Resolution::UseIncoming, c),
                ));
            }
            actions = actions.child(self.button(
                cx,
                "snapshot-local-copy",
                Secondary,
                "Save selected locally",
                |s, _, c| s.save_reviewed(c),
            ));
        }
        panel.child(actions.child(self.button(
            cx,
            "snapshot-cancel",
            Quiet,
            "Cancel",
            |s, _, _| {
                s.records.review = None;
                s.records.message("No changes made.", false);
            },
        )))
    }

    pub(super) fn record_settings(&self, cx: &Context<Self>) -> AnyElement {
        let r = &self.records;
        let t = self.theme();
        if self.protected {
            return meta("Recover the library before changing records.", t).into_any_element();
        }
        let mut panel=column().gap_2().w_full().child(self.rule_settings(cx))
            .child(heading("Backup and recovery",18.))
            .child(meta("Snapshots are readable JSON. Account data, local books and device settings stay here. Back up all five types locally or select types for export, import and sync.",t));
        if !r.notice.is_empty() {
            panel = panel.child(meta(r.notice.clone(), t).text_color(rgb(if r.error {
                t.danger
            } else {
                t.info
            })));
        }
        if r.busy {
            return panel.into_any_element();
        }
        if let Some(review) = &r.review {
            return panel
                .child(self.review_panel(review, cx))
                .into_any_element();
        }
        let mut types = row().flex_wrap();
        for kind in RecordType::ALL {
            types = types.child(self.button(
                cx,
                format!("records-type-{kind:?}"),
                if r.selected.contains(&kind) {
                    Selected
                } else {
                    Secondary
                },
                kind.label(),
                move |s, _, _| {
                    if s.records.selected.contains(&kind) {
                        s.records.selected.retain(|t| *t != kind);
                    } else {
                        s.records.selected.push(kind);
                    }
                },
            ));
        }
        panel=panel.child(types).child(row().flex_wrap()
            .child(self.button(cx,"records-backup",Primary,"Back up all",|s,_,c|s.publish_records(root().join("Backups"),true,c)))
            .child(self.button(cx,"records-local",Secondary,"Local backups",|s,_,c|s.list_records(root().join("Backups"),false,c)))
            .child(self.button(cx,"records-export",Secondary,"Export…",|s,_,c|s.choose_records(Picker::Export,c)))
            .child(self.button(cx,"records-import",Secondary,"Import…",|s,_,c|s.choose_records(Picker::Import,c))))
            .child(heading("Synchronized folder",18.))
            .child(meta("Choose a trusted folder already synced by another app. Publish writes a new file that anyone with folder access can read. A code works only in that folder. Check your sync app for service health and delivery. Koma does not sign in or upload.",t));
        if self.lib.sync_folder.is_empty() {
            panel = panel.child(row().child(self.button(
                cx,
                "records-connect",
                Secondary,
                "Enable folder sync…",
                |s, _, c| s.choose_records(Picker::Sync, c),
            )));
        } else {
            panel = panel
                .child(meta(self.lib.sync_folder.clone(), t).w_full().truncate())
                .child(meta(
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
                        .child(
                            self.button(cx, "records-publish", Primary, "Publish", |s, _, c| {
                                s.publish_records(PathBuf::from(&s.lib.sync_folder), false, c)
                            }),
                        )
                        .child(self.button(
                            cx,
                            "records-refresh",
                            Secondary,
                            "Refresh",
                            |s, _, c| s.list_records(PathBuf::from(&s.lib.sync_folder), false, c),
                        ))
                        .child(self.button(
                            cx,
                            "records-disable",
                            Quiet,
                            "Disconnect",
                            |s, w, c| {
                                s.records.last_published = None;
                                s.records.folder_checked = None;
                                s.lib.sync_folder.clear();
                                s.save();
                                s.records.listing = None;
                                s.records.code.update(c, |i, c| i.set("", w, c));
                                s.records
                                    .message("Disconnected. Files remain in the folder.", false);
                            },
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
            let local = list.path == root().join("Backups");
            panel = panel.child(title(if local {
                "Local backups"
            } else {
                "Folder snapshots"
            }));
            if list.report.files.is_empty() {
                panel = panel.child(meta("No snapshots yet.", t));
            }
            for file in &list.report.files {
                let code = &file.code;
                panel = panel.child(meta(code.clone(), t));
                if !local || !file.state.ready() {
                    panel = panel.child(meta(file.state.description(), t));
                }
                if !local && file.state == SnapshotState::OnlineOnly {
                    let path = list.path.clone();
                    let id = code.clone();
                    panel = panel.child(row().child(self.button(
                        cx,
                        format!("download-snapshot-{code}"),
                        Secondary,
                        "Download for review",
                        move |s, _, c| s.download_records(path.clone(), id.clone(), c),
                    )));
                }
                if !file.state.ready() {
                    continue;
                }

                let (path, id) = (list.path.clone(), code.clone());
                let (target, key) = (path.clone(), id.clone());
                let mut actions = row().flex_wrap().child(self.button(
                    cx,
                    format!("restore-{code}"),
                    Secondary,
                    "Review",
                    move |s, _, c| s.open_records(path.clone(), id.clone(), false, c),
                ));
                if !local {
                    let share = code.clone();
                    actions = actions.child(self.button(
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
                    actions = actions.child(self.button(
                        cx,
                        format!("delete-{code}"),
                        Quiet,
                        "Delete…",
                        move |s, _, c| s.open_records(target.clone(), key.clone(), true, c),
                    ));
                } else {
                    actions = actions.child(meta("Refresh after sync settles to delete.", t));
                }
                panel = panel.child(actions);
            }
        }
        panel.into_any_element()
    }
}
