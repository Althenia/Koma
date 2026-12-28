use super::*;

fn active(yes: bool) -> ButtonKind {
    if yes {
        ButtonKind::Selected
    } else {
        ButtonKind::Secondary
    }
}
fn on(yes: bool) -> &'static str {
    if yes { "On" } else { "Off" }
}
fn cycle(n: u64, choices: &[u64]) -> u64 {
    choices
        .iter()
        .copied()
        .find(|v| *v > n)
        .unwrap_or(choices[0])
}
fn group_label(name: &str) -> &str {
    if name.is_empty() { "Ungrouped" } else { name }
}

impl Desk {
    fn download_option(
        &self,
        cx: &Context<Self>,
        id: &'static str,
        label: String,
        change: fn(&mut TransferOptions),
    ) -> AnyElement {
        self.button(cx, id, ButtonKind::Secondary, label, move |s, _, _| {
            if !s.can_modify_downloads() {
                return;
            }
            change(&mut s.lib.transfer_options);
            s.pump_downloads();
            if id == "save-metadata" {
                s.persist_downloads();
            }
        })
    }
    fn download_options(&self, cx: &Context<Self>) -> Div {
        let o = &self.lib.transfer_options;
        let t = self.theme();
        let rate = if o.images == 0 {
            "Unlimited".into()
        } else {
            format!("{} images", o.images)
        };
        let controls = row()
            .flex_wrap()
            .child(self.download_option(
                cx,
                "first-download-tab",
                format!("Open · {}", o.initial.label()),
                |p| p.initial = p.initial.next(),
            ))
            .child(self.download_option(
                cx,
                "queue-restore",
                format!(
                    "Restart · {}",
                    if o.manual {
                        "Wait for resume"
                    } else {
                        "Continue queue"
                    }
                ),
                |p| p.manual = !p.manual,
            ))
            .child(self.download_option(
                cx,
                "queue-workers",
                format!("Gallery workers · {}", o.workers.clamp(1, 2)),
                |p| p.workers = if p.workers == 1 { 2 } else { 1 },
            ))
            .child(self.download_option(
                cx,
                "zip-workers",
                format!("ZIP writers · {}", o.zip_workers.clamp(1, 2)),
                |p| p.zip_workers = if p.zip_workers == 1 { 2 } else { 1 },
            ))
            .child(self.download_option(
                cx,
                "equal-jobs",
                format!(
                    "Equal priority in group · {}",
                    if o.parallel_equal {
                        "Parallel"
                    } else {
                        "One at a time"
                    }
                ),
                |p| p.parallel_equal = !p.parallel_equal,
            ))
            .child(
                self.download_option(cx, "image-rate", format!("Rate · {rate}"), |p| {
                    p.images = cycle(p.images as u64, &[0, 1, 2, 5, 10, 20, 50]) as usize
                }),
            )
            .child(self.download_option(
                cx,
                "image-period",
                format!("Per · {} seconds", o.period),
                |p| p.period = cycle(p.period, &[1, 5, 10, 30, 60, 300]),
            ))
            .child(self.download_option(
                cx,
                "job-timeout",
                format!("Page timeout · {} s", o.timeout),
                |p| p.timeout = cycle(p.timeout, &[5, 10, 15, 30, 60, 120]),
            ))
            .child(self.download_option(
                cx,
                "job-original",
                format!(
                    "New galleries · {}",
                    if o.original { "Original" } else { "Resampled" }
                ),
                |p| p.original = !p.original,
            ))
            .child(self.download_option(
                cx,
                "ask-quality",
                format!("Choose quality for each gallery · {}", on(o.ask_quality)),
                |p| p.ask_quality = !p.ask_quality,
            ))
            .child(self.download_option(
                cx,
                "hash-lookup",
                format!("Extra provider hash checks · {}", on(o.lookup_hashes)),
                |p| p.lookup_hashes = !p.lookup_hashes,
            ))
            .child(self.download_option(
                cx,
                "ask-group",
                format!("Pick group before download · {}", on(o.choose_group)),
                |p| p.choose_group = !p.choose_group,
            ))
            .child(self.download_option(
                cx,
                "recent-group",
                format!("Prefer recent group · {}", on(o.prefer_recent)),
                |p| p.prefer_recent = !p.prefer_recent,
            ))
            .child(self.download_option(
                cx,
                "group-columns",
                format!("Group columns · {}", o.group_columns),
                |p| p.group_columns = p.group_columns % 6 + 1,
            ))
            .child(self.download_option(
                cx,
                "book-columns",
                format!("Book columns · {}", o.book_columns),
                |p| p.book_columns = p.book_columns % 6 + 1,
            ))
            .child(self.download_option(
                cx,
                "auto-refresh-tags",
                format!("Refresh tags on startup · {}", on(o.refresh_tags)),
                |p| p.refresh_tags = !p.refresh_tags,
            ))
            .child(self.download_option(
                cx,
                "save-metadata",
                format!("Store recovery metadata · {}", on(o.remember)),
                |p| p.remember = !p.remember,
            ))
            .child(self.button(
                cx,
                "recover-files",
                ButtonKind::Secondary,
                "Restore saved tasks",
                |s, _, _| s.recover_saved_downloads(),
            ))
            .child(self.button(
                cx,
                "tag-refresh-all",
                ButtonKind::Secondary,
                "Refresh all tags",
                |s, _, _| s.refresh_download_tags(None),
            ));
        let mut pane=div().flex().flex_col().gap_2().bg(rgb(t.surface_1)).p_3().child(controls)
            .child(meta("Quality and timeout apply to new galleries. Connection limits still apply. nhentai provides original images only. Optional hash checks use the gallery provider, never a third party.",t));
        if self.transfers.tab != DownloadTab::Local {
            pane = pane
                .child(meta(
                    format!(
                        "New galleries · {}   /   Site archives · {}",
                        group_label(&o.default_group),
                        group_label(&o.archive_group)
                    ),
                    t,
                ))
                .child(self.group_editor(cx));
        }
        pane
    }
    fn group_editor(&self, cx: &Context<Self>) -> Div {
        let mut edit = row()
            .flex_wrap()
            .child(div().w(px(176.)).child(self.transfers.name.clone()))
            .child(self.button(
                cx,
                "new-group",
                ButtonKind::Secondary,
                "Create group",
                |s, w, cx| s.edit_download_group(None, w, cx),
            ));
        let Some(group) = self.transfers.group.as_deref() else {
            return edit;
        };
        for (scope, id, label) in [
            (false, "gallery-default", "Default for galleries"),
            (true, "archive-default", "Default for archives"),
        ] {
            let name = group.to_owned();
            edit = edit.child(
                self.button(cx, id, ButtonKind::Secondary, label, move |s, _, _| {
                    if !s.can_modify_downloads() {
                        return;
                    }
                    if scope {
                        s.lib.transfer_options.archive_group.clone_from(&name);
                    } else {
                        s.lib.transfer_options.default_group.clone_from(&name);
                    }
                    s.save();
                }),
            );
        }
        if group.is_empty() {
            return edit;
        }
        let old = group.to_owned();
        edit = edit.child(self.button(
            cx,
            "rename-group",
            ButtonKind::Secondary,
            "Rename",
            move |s, w, cx| s.edit_download_group(Some(&old), w, cx),
        ));
        for (step, label) in [(-1, "Move group earlier"), (1, "Move group later")] {
            let name = group.to_owned();
            edit = edit.child(self.button(
                cx,
                format!("move-group-{step}"),
                ButtonKind::Quiet,
                label,
                move |s, _, _| {
                    s.move_download_row(&name, true, step);
                },
            ));
        }
        let name = group.to_owned();
        edit.child(self.button(
            cx,
            "remove-group",
            ButtonKind::Quiet,
            "Remove group",
            move |s, _, _| s.transfers.confirm = Some(Confirmation::Group(name.clone())),
        ))
    }
    pub(super) fn download_picker(&self, g: &Gallery, cx: &Context<Self>) -> Div {
        let t = self.theme();
        let opts = &self.lib.transfer_options;
        let mut settings = row().flex_wrap().child(self.button(
            cx,
            "picker-timeout",
            ButtonKind::Secondary,
            format!("Timeout · {} s", self.transfers.pending_timeout),
            |s, _, _| {
                s.transfers.pending_timeout =
                    cycle(s.transfers.pending_timeout, &[5, 10, 15, 30, 60, 120])
            },
        ));
        if g.site != Site::Nh {
            settings = settings.child(self.button(
                cx,
                "picker-quality",
                ButtonKind::Secondary,
                if self.transfers.pending_original {
                    "Original"
                } else {
                    "Resampled"
                },
                |s, _, _| s.transfers.pending_original = !s.transfers.pending_original,
            ));
        }
        let mut buttons = row().flex_wrap();
        if !opts.choose_group {
            let book = g.clone();
            buttons = buttons.child(self.button(
                cx,
                "queue-selected-quality",
                ButtonKind::Primary,
                format!("Queue in {}", group_label(opts.preferred_group())),
                move |s, _, _| s.enqueue_download(book.clone(), None),
            ));
        } else {
            for group in
                std::iter::once("").chain(self.transfers.groups(opts).iter().map(String::as_str))
            {
                let book = g.clone();
                let name = group.to_owned();
                buttons = buttons.child(self.button(
                    cx,
                    format!("pick-group-{group}"),
                    active(opts.preferred_group() == group),
                    group_label(group).to_owned(),
                    move |s, _, _| s.enqueue_download(book.clone(), Some(&name)),
                ));
            }
            buttons = buttons.child(self.group_pager("picker", cx));
        }
        buttons = buttons.child(self.button(
            cx,
            "cancel-picker",
            ButtonKind::Quiet,
            "Cancel",
            |s, _, _| s.transfers.pending = None,
        ));
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(meta(format!("Download · {}", g.title), t))
            .child(settings)
            .child(buttons)
    }
    fn group_pager(&self, place: &str, cx: &Context<Self>) -> Div {
        let mut pager = row().flex_wrap();
        let pages = self.lib.transfer_options.groups.len().div_ceil(GROUP_PAGE);
        if pages < 2 {
            return pager;
        }
        let current = self.transfers.group_page.min(pages - 1);
        pager = pager.child(meta(
            format!("Groups · {} of {pages}", current + 1),
            self.theme(),
        ));
        for (step, label) in [(-1, "Previous groups"), (1, "Next groups")] {
            if let Some(next) = current.checked_add_signed(step).filter(|n| *n < pages) {
                pager = pager.child(self.button(
                    cx,
                    format!("{place}-groups-{step}"),
                    ButtonKind::Secondary,
                    label,
                    move |s, _, _| s.transfers.group_page = next,
                ));
            }
        }
        pager
    }
    pub(super) fn download_header(&self, cx: &Context<Self>) -> Div {
        let state = &self.transfers;
        let o = &self.lib.transfer_options;
        let t = self.theme();
        let mut tabs = row().flex_wrap();
        for tab in [
            DownloadTab::Galleries,
            DownloadTab::Archives,
            DownloadTab::Local,
        ] {
            tabs = tabs.child(self.button(
                cx,
                format!("download-tab-{tab:?}"),
                active(tab == state.tab),
                tab.label(),
                move |s, _, _| s.transfers.change_tab(tab),
            ));
        }
        let grid = o.grid_for(state.tab);
        let tools = row()
            .flex_wrap()
            .child(div().w(px(176.)).child(state.search.clone()))
            .child(self.button(
                cx,
                "clear-download-search",
                ButtonKind::Quiet,
                "Clear",
                |s, w, cx| {
                    s.transfers
                        .search
                        .update(cx, |field, cx| field.set("", w, cx))
                },
            ))
            .child(self.button(
                cx,
                "transfer-regex",
                active(state.regex),
                "Regex",
                |s, _, _| s.transfers.regex = !s.transfers.regex,
            ))
            .child(self.button(
                cx,
                "transfer-layout",
                ButtonKind::Quiet,
                if grid { "List" } else { "Grid" },
                |s, _, _| {
                    s.lib.transfer_options.toggle_grid(s.transfers.tab);
                    s.save();
                },
            ))
            .child(self.button(
                cx,
                "transfer-options",
                active(state.options),
                "Groups and options",
                |s, _, _| s.transfers.options = !s.transfers.options,
            ))
            .child(self.button(
                cx,
                "transfer-help",
                active(state.help),
                "Help",
                |s, _, _| s.transfers.help = !s.transfers.help,
            ));
        let mut body = div().flex().flex_col().gap_2().child(tabs).child(tools);
        if state.help {
            body=body.child(meta(format!("Files: {}. Pause keeps finished pages. Cancel clears partial pages. Select rows for batch actions. Use More, right-click, hold or Shift+F10 for job and group options. Alt+Up or Alt+Down moves a focused group or book. Removing tasks keeps finished files. Re-download keeps the old ZIP beside its replacement.",self.downloads_dir().display()),t));
        }
        if state.options {
            body = body.child(self.download_options(cx));
        }
        if state.tab != DownloadTab::Local && !o.groups.is_empty() {
            let columns = o
                .group_columns
                .clamp(1, 6)
                .min(((self.available / 132.) as usize).max(1));
            let mut groups = row().flex_wrap();
            for name in [None, Some("")]
                .into_iter()
                .chain(state.groups(o).iter().map(|g| Some(g.as_str())))
            {
                let label = name.map_or("All groups", group_label);
                let choice = name.map(str::to_owned);
                let chosen = state.group == choice;
                let tab = self.button(
                    cx,
                    format!("download-group-{choice:?}"),
                    active(chosen),
                    label.to_owned(),
                    move |s, _, _| s.transfers.choose_group(choice.clone()),
                );
                let item = div()
                    .flex()
                    .w(px(self.available / columns as f32 - 8.))
                    .child(tab);
                groups = groups.child(if let Some(name) = name {
                    self.download_context(item, name, true, cx)
                } else {
                    item
                });
            }
            body = body.child(groups).child(self.group_pager("header", cx));
        }
        body
    }
}
