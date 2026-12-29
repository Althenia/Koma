use super::*;

const TIMEOUTS: [u64; 6] = [5, 10, 15, 30, 60, 120];
const RATES: [u64; 7] = [0, 1, 2, 5, 10, 20, 50];
const PERIODS: [u64; 6] = [1, 5, 10, 30, 60, 300];

pub(super) fn stepped(values: &[u64], current: u64, delta: i32) -> u64 {
    if delta < 0 {
        values.iter().rev().find(|v| **v < current)
    } else {
        values.iter().find(|v| **v > current)
    }
    .copied()
    .unwrap_or(current)
}
fn bounded(value: usize, delta: i32, top: usize) -> usize {
    value.saturating_add_signed(delta as isize).clamp(1, top)
}

impl Desk {
    pub(super) fn group_name(&self, name: &str) -> String {
        if name.is_empty() {
            self.tr("No group").to_owned()
        } else {
            name.to_owned()
        }
    }
    pub(super) fn ordered_groups(&self) -> Vec<String> {
        let mut groups = self.lib.transfer_options.groups.clone();
        if self.lib.transfer_options.newest_group_first {
            groups.reverse();
        }
        groups
    }
    pub(super) fn change_option(&mut self, change: impl FnOnce(&mut TransferOptions)) -> bool {
        if !self.can_modify_downloads() {
            return false;
        }
        change(&mut self.lib.transfer_options);
        self.pump_downloads();
        true
    }
    fn option_switch(
        &self,
        cx: &Context<Self>,
        id: &'static str,
        label: &'static str,
        hint: &'static str,
        on: bool,
        change: fn(&mut TransferOptions),
    ) -> AnyElement {
        let control = self.switch(cx, id, label, on, move |s, _, _| {
            if s.change_option(change) && id == "save-metadata" {
                s.persist_downloads();
            }
        });
        setting_row(label, hint, control, self.theme())
    }
    fn option_stepper(
        &self,
        cx: &Context<Self>,
        id: &'static str,
        label: &'static str,
        hint: &'static str,
        value: String,
        change: fn(&mut TransferOptions, i32),
    ) -> AnyElement {
        let control = self.stepper(cx, id, value, move |s, delta, _, _| {
            s.change_option(|options| change(options, delta));
        });
        setting_row(label, hint, control, self.theme())
    }
    fn option_rows(&self, cx: &Context<Self>) -> Div {
        let o = &self.lib.transfer_options;
        let t = self.theme();
        let pages = self.stepper(
            cx,
            "page-workers",
            self.sources.limits()[1].to_string(),
            |s, delta, _, cx| s.step_archive_limit(false, delta, cx),
        );
        let pictures = self.choices(
            cx,
            "job-original",
            &["Original", "Smaller"],
            usize::from(!o.original),
            |s, i, _, _| {
                s.change_option(|p| p.original = i == 0);
            },
        );
        let png = self.switch(
            cx,
            "option-png",
            "Turn WebP into PNG",
            self.lib.png,
            |s, _, _| {
                s.lib.png = !s.lib.png;
                s.save();
            },
        );
        let restart = self.choices(
            cx,
            "queue-restore",
            &["Go on", "Wait"],
            usize::from(o.manual),
            |s, i, _, _| {
                s.change_option(|p| p.manual = i == 1);
            },
        );
        let layout = self.choices(
            cx,
            "transfer-layout",
            &["List", "Grid"],
            usize::from(o.grid_for(self.transfers.tab)),
            |s, i, _, _| {
                if s.lib.transfer_options.grid_for(s.transfers.tab) != (i == 1) {
                    s.lib.transfer_options.toggle_grid(s.transfers.tab);
                    s.save();
                }
            },
        );
        let first = self.choices(
            cx,
            "first-download-tab",
            &["Galleries", "Archives", "Local books"],
            o.initial.index(),
            |s, i, _, _| {
                let tabs = [
                    DownloadTab::Galleries,
                    DownloadTab::Archives,
                    DownloadTab::Local,
                ];
                s.change_option(|p| p.initial = tabs[i]);
            },
        );
        let regex = self.switch(
            cx,
            "transfer-regex",
            "Search with regular expressions",
            self.transfers.regex,
            |s, _, _| s.transfers.regex = !s.transfers.regex,
        );
        let speed = if o.images == 0 {
            self.tr("No limit").to_owned()
        } else {
            o.images.to_string()
        };
        let mut rows = column()
            .w_full()
            .child(setting_row(
                "Pages at the same time",
                "For one site archive",
                pages,
                t,
            ))
            .child(self.option_stepper(
                cx,
                "image-rate",
                "Speed limit",
                "Pictures in each period",
                speed,
                |p, d| p.images = stepped(&RATES, p.images as u64, d) as usize,
            ));
        if o.images != 0 {
            rows = rows.child(self.option_stepper(
                cx,
                "image-period",
                "Rate period",
                "",
                format!("{} s", o.period),
                |p, d| p.period = stepped(&PERIODS, p.period, d),
            ));
        }
        rows.child(setting_row(
            "Pictures",
            "Used for new downloads",
            pictures,
            t,
        ))
        .child(setting_row("Turn WebP into PNG", "", png, t))
        .child(self.option_stepper(
            cx,
            "job-timeout",
            "Give up on a page after",
            "",
            format!("{} s", o.timeout),
            |p, d| p.timeout = stepped(&TIMEOUTS, p.timeout, d),
        ))
        .child(setting_row("After a restart", "", restart, t))
        .child(self.option_switch(
            cx,
            "ask-group",
            "Ask for a group each time",
            "",
            o.choose_group,
            |p| p.choose_group = !p.choose_group,
        ))
        .child(self.option_switch(
            cx,
            "recent-group",
            "Prefer recent group",
            "",
            o.prefer_recent,
            |p| p.prefer_recent = !p.prefer_recent,
        ))
        .child(self.option_switch(
            cx,
            "ask-quality",
            "Choose quality for each gallery",
            "",
            o.ask_quality,
            |p| p.ask_quality = !p.ask_quality,
        ))
        .child(self.option_stepper(
            cx,
            "zip-workers",
            "ZIP writers",
            "",
            o.zip_workers.clamp(1, 2).to_string(),
            |p, d| p.zip_workers = bounded(p.zip_workers, d, 2),
        ))
        .child(self.option_switch(
            cx,
            "equal-jobs",
            "Run equal priorities together",
            "",
            o.parallel_equal,
            |p| p.parallel_equal = !p.parallel_equal,
        ))
        .child(self.option_switch(
            cx,
            "hash-lookup",
            "Extra provider hash checks",
            "Uses the gallery site, never a third party",
            o.lookup_hashes,
            |p| p.lookup_hashes = !p.lookup_hashes,
        ))
        .child(self.option_switch(
            cx,
            "auto-refresh-tags",
            "Refresh tags on startup",
            "",
            o.refresh_tags,
            |p| p.refresh_tags = !p.refresh_tags,
        ))
        .child(self.option_switch(
            cx,
            "save-metadata",
            "Store recovery metadata",
            "",
            o.remember,
            |p| p.remember = !p.remember,
        ))
        .child(setting_row("View", "", layout, t))
        .child(self.option_stepper(
            cx,
            "book-columns",
            "Book columns",
            "In grid view",
            o.book_columns.to_string(),
            |p, d| p.book_columns = bounded(p.book_columns, d, 6),
        ))
        .child(self.option_stepper(
            cx,
            "group-columns",
            "Group columns",
            "When asking for a group",
            o.group_columns.to_string(),
            |p, d| p.group_columns = bounded(p.group_columns, d, 6),
        ))
        .child(setting_row("Open on", "", first, t))
        .child(setting_row("Search with regular expressions", "", regex, t))
    }
    fn group_line(&self, cx: &Context<Self>, name: Option<&str>, count: usize) -> Div {
        let t = self.theme();
        let chosen = self.transfers.group.as_deref() == name;
        let label = name.map_or_else(|| self.tr("All").to_owned(), |n| self.group_name(n));
        let choice = name.map(str::to_owned);
        let pick = self
            .labeled_trigger(
                format!("download-group-{choice:?}"),
                label.clone(),
                false,
                cx,
                move |s, _, _| s.transfers.choose_group(choice.clone()),
            )
            .when(chosen, |d| d.aria_description(self.tr("Chosen")))
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .h(px(42.))
            .gap(px(12.))
            .child(title(label).flex_1().min_w_0().truncate())
            .child(div().text_color(rgb(t.third)).child(grouped(count)));
        let line = div()
            .flex()
            .items_center()
            .h(px(46.))
            .px(px(18.))
            .gap(px(12.))
            .when(chosen, |d| d.bg(rgb(t.selected)))
            .hover(move |d| d.bg(rgb(t.hover)))
            .child(pick);
        let Some(name) = name else {
            return line.child(div().w(px(32.)));
        };
        let managed = name.to_owned();
        line.child(self.icon_button(
            cx,
            format!("group-actions-{name}"),
            Icon::More,
            "Group menu",
            move |s, _, _| {
                s.transfers.naming = None;
                s.transfers.managing = (s.transfers.managing.as_deref() != Some(managed.as_str()))
                    .then(|| managed.clone());
            },
        ))
    }
    fn group_actions(&self, cx: &Context<Self>, group: &str) -> Div {
        let o = &self.lib.transfer_options;
        let mut pane = column().px(px(18.)).pb(px(8.));
        for (archives, id, label, on) in [
            (
                false,
                "gallery-default",
                "Default for galleries",
                o.default_group == group,
            ),
            (
                true,
                "archive-default",
                "Default for archives",
                o.archive_group == group,
            ),
        ] {
            let name = group.to_owned();
            pane = pane.child(self.check(cx, id, label, on, move |s, _, _| {
                if !s.can_modify_downloads() {
                    return;
                }
                let options = &mut s.lib.transfer_options;
                let target = if archives {
                    &mut options.archive_group
                } else {
                    &mut options.default_group
                };
                *target = if on { String::new() } else { name.clone() };
                s.save();
            }));
        }
        let name = group.to_owned();
        let collapsed = o.collapsed_groups.contains(group);
        pane = pane.child(self.check(
            cx,
            "collapse-group",
            "Collapsed in the list",
            collapsed,
            move |s, _, _| {
                let groups = &mut s.lib.transfer_options.collapsed_groups;
                if !groups.remove(&name) {
                    groups.insert(name.clone());
                }
                s.save();
            },
        ));
        if group.is_empty() {
            return pane;
        }
        let old = group.to_owned();
        let mut turns = row().flex_wrap().gap(px(18.)).child(self.button(
            cx,
            "rename-group",
            ButtonKind::Quiet,
            "Rename",
            move |s, w, cx| {
                s.transfers.naming = Some(Some(old.clone()));
                let old = old.clone();
                s.transfers
                    .name
                    .update(cx, |field, cx| field.set(&old, w, cx));
                s.transfers.name.focus_handle(cx).focus(w, cx);
            },
        ));
        let newest = o.newest_group_first;
        for (delta, icon, label) in [
            (-1, Icon::Up, "Move group earlier"),
            (1, Icon::Down, "Move group later"),
        ] {
            let name = group.to_owned();
            let step = if newest { -delta } else { delta };
            turns = turns.child(self.icon_button(
                cx,
                format!("move-group-{delta}"),
                icon,
                label,
                move |s, _, _| s.move_download_row(&name, true, step),
            ));
        }
        let name = group.to_owned();
        pane.child(turns.child(self.icon_button(
            cx,
            "remove-group",
            Icon::Trash,
            "Remove group",
            move |s, w, cx| {
                s.close_layer(w, cx);
                s.transfers.confirm = Some(Confirmation::Group(name.clone()));
            },
        )))
    }
    fn name_field(&self, cx: &Context<Self>) -> Div {
        row()
            .px(px(18.))
            .py(px(6.))
            .gap(px(12.))
            .child(div().flex_1().min_w_0().child(self.transfers.name.clone()))
            .child(self.button(
                cx,
                "save-group",
                ButtonKind::Secondary,
                "Save",
                |s, w, cx| s.edit_download_group(w, cx),
            ))
    }
    fn group_column(&self, cx: &Context<Self>) -> Div {
        let tab = self.transfers.tab;
        let count = |group: Option<&str>| {
            self.lib
                .matching_downloads(tab, group, |_| true, |_| false)
                .len()
        };
        let mut list = column()
            .child(
                section_title("Groups", self.theme())
                    .mt(px(0.))
                    .px(px(18.))
                    .pb(px(10.)),
            )
            .child(self.group_line(cx, None, count(None)));
        for name in self.ordered_groups().iter().map(String::as_str).chain([""]) {
            list = list.child(self.group_line(cx, Some(name), count(Some(name))));
            if self.transfers.managing.as_deref() == Some(name) {
                list = list.child(self.group_actions(cx, name));
            }
        }
        let add = self.action(
            cx,
            "new-group",
            ButtonKind::Accent,
            Icon::Plus,
            "New group",
            |s, w, cx| {
                s.transfers.naming = Some(None);
                s.transfers.managing = None;
                s.transfers
                    .name
                    .update(cx, |field, cx| field.set("", w, cx));
                s.transfers.name.focus_handle(cx).focus(w, cx);
            },
        );
        list = list.child(div().px(px(18.)).child(add));
        if self.transfers.naming.is_some() {
            list = list.child(self.name_field(cx));
        }
        list
    }
    pub(super) fn download_options(&self, cx: &Context<Self>) -> Div {
        let t = self.theme();
        let narrow = self.narrow();
        let has_failed = self
            .lib
            .transfers
            .iter()
            .any(|j| matches!(j.state, Failed(_) | Cancelled));
        let has_paused = self.lib.transfers.iter().any(|j| j.state == Paused);
        let mut links = row()
            .flex_wrap()
            .gap(px(26.))
            .pt(px(18.))
            .child(self.button(
                cx,
                "tag-refresh-all",
                ButtonKind::Secondary,
                "Refresh all tags",
                |s, _, _| s.refresh_download_tags(None),
            ))
            .child(self.button(
                cx,
                "recover-files",
                ButtonKind::Secondary,
                "Find lost downloads",
                |s, _, _| s.recover_saved_downloads(),
            ));
        for (shown, action, id, label) in [
            (has_paused, Resume, "start-all", "Start all"),
            (has_failed, Retry, "retry-all", "Try all again"),
        ] {
            if shown {
                links = links.child(self.button(
                    cx,
                    id,
                    ButtonKind::Secondary,
                    label,
                    move |s, _, _| s.apply_to_all(action),
                ));
            }
        }
        links = links
            .child(self.button(
                cx,
                "local-books",
                ButtonKind::Secondary,
                "Local books",
                |s, w, cx| {
                    s.close_layer(w, cx);
                    s.transfers.change_tab(DownloadTab::Local);
                },
            ))
            .child(
                self.button(cx, "transfer-help", ButtonKind::Quiet, "Help", |s, _, _| {
                    s.transfers.help = !s.transfers.help
                }),
            );
        let mut options = column()
            .flex_1()
            .min_w_0()
            .px(px(28.))
            .when(!narrow, |d| d.border_l_1().border_color(rgb(t.rule)))
            .child(section_title("Options", t).mt(px(0.)))
            .child(self.option_rows(cx))
            .child(links);
        if self.transfers.help {
            options = options.child(
                meta("⌘-click or Ctrl+click chooses several rows. Right-click, hold or Shift+F10 opens a row’s menu. Alt+Up and Alt+Down move the focused book. Pause keeps finished pages. Cancel clears partial pages. Removing keeps finished files. Downloading again keeps the old ZIP beside the new one.", t)
                    .pt(px(12.)),
            );
        }
        let height = (self.viewport.1 - frame::BAR - 126.).max(240.);
        let body = div()
            .id("download-options-panel")
            .flex()
            .when(narrow, |d| d.flex_col())
            .items_start()
            .max_h(px(height))
            .overflow_y_scroll()
            .pt(px(22.))
            .pb(px(18.))
            .child(
                self.group_column(cx)
                    .when(!narrow, |d| d.w(px(300.)).flex_shrink_0())
                    .when(narrow, |d| d.w_full()),
            )
            .child(options.when(narrow, |d| d.w_full()));
        self.popover(Some(900.), body)
    }
    pub(super) fn download_picker(&self, g: &Gallery, cx: &Context<Self>) -> Div {
        let t = self.theme();
        let opts = &self.lib.transfer_options;
        let timeout = self.stepper(
            cx,
            "picker-timeout",
            format!("{} s", self.transfers.pending_timeout),
            |s, delta, _, _| {
                s.transfers.pending_timeout =
                    stepped(&TIMEOUTS, s.transfers.pending_timeout, delta);
            },
        );
        let mut body = column()
            .gap(px(8.))
            .child(title(format!("{} · {}", self.tr("Download"), g.title)).truncate())
            .child(setting_row("Give up on a page after", "", timeout, t));
        if g.site != Site::Nh {
            let quality = self.choices(
                cx,
                "picker-quality",
                &["Original", "Smaller"],
                usize::from(!self.transfers.pending_original),
                |s, i, _, _| s.transfers.pending_original = i == 0,
            );
            body = body.child(setting_row("Pictures", "", quality, t));
        }
        let columns = opts
            .group_columns
            .clamp(1, 6)
            .min(if self.narrow() { 2 } else { 6 });
        let groups: Vec<String> = if opts.choose_group {
            std::iter::once(String::new())
                .chain(self.ordered_groups())
                .collect()
        } else {
            vec![opts.preferred_group().to_owned()]
        };
        let mut choices = column().gap(px(8.));
        for line in groups.chunks(columns) {
            let mut cells = row().gap(px(8.));
            for group in line {
                let book = g.clone();
                let name = group.clone();
                let label = if opts.choose_group {
                    self.group_name(group)
                } else {
                    self.tr("Queue in {group}")
                        .replace("{group}", &self.group_name(group))
                };
                cells = cells.child(self.button(
                    cx,
                    format!("pick-group-{group}"),
                    if opts.preferred_group() == group {
                        ButtonKind::Primary
                    } else {
                        ButtonKind::Secondary
                    },
                    label,
                    move |s, _, _| {
                        let (original, timeout) =
                            (s.transfers.pending_original, s.transfers.pending_timeout);
                        s.enqueue_download(
                            book.clone(),
                            Some(original),
                            Some(&name),
                            Some(timeout),
                        );
                    },
                ));
            }
            choices = choices.child(cells);
        }
        body.child(choices).child(row().child(self.button(
            cx,
            "cancel-picker",
            ButtonKind::Quiet,
            "Cancel",
            |s, _, _| s.transfers.pending = None,
        )))
    }
}
