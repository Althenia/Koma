use super::*;
use regex::Regex;

fn matches_search(filter: &Regex, g: &Gallery) -> bool {
    filter.as_str().is_empty()
        || filter.is_match(&g.title)
        || filter.is_match(&g.url)
        || g.tags.iter().any(|t| filter.is_match(&t.name))
}

impl Desk {
    fn open_download_menu(&mut self, id: &str, group: bool) {
        if group {
            self.transfers.choose_group(Some(id.into()));
            self.transfers.scroll.scroll_to_top_of_item(0);
            self.transfers.options = true;
        } else {
            self.transfers.menu = Some(id.into());
            self.transfers.repair_page = 1;
        }
    }
    pub(super) fn download_context(
        &self,
        item: Div,
        id: &str,
        group: bool,
        cx: &Context<Self>,
    ) -> Div {
        let right = id.to_owned();
        let left = right.clone();
        let key = left.clone();
        item.on_mouse_down(
            MouseButton::Right,
            cx.listener(move |s, _, _, cx| {
                s.open_download_menu(&right, group);
                cx.notify();
            }),
        )
        .on_key_down(cx.listener(move |s, e: &KeyDownEvent, _, cx| {
            if e.keystroke.modifiers.alt && matches!(e.keystroke.key.as_str(), "up" | "down") {
                let delta = if e.keystroke.key == "up" { -1 } else { 1 };
                s.move_download_row(&key, group, delta);
                cx.stop_propagation();
                cx.notify();
                return;
            }
            if e.keystroke.key == "f10" && e.keystroke.modifiers.shift {
                s.open_download_menu(&key, group);
                cx.stop_propagation();
                cx.notify();
            }
        }))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |s, _, _, cx| {
                let id = left.clone();
                s.transfers.held = false;
                let timer = cx.background_executor().timer(Duration::from_millis(550));
                s.transfers.long_press = Some(cx.spawn(async move |view, cx| {
                    timer.await;
                    let _ = view.update(cx, |s, cx| {
                        s.open_download_menu(&id, group);
                        s.transfers.held = true;
                        cx.notify();
                    });
                }));
            }),
        )
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(|s, _, _, _| s.transfers.long_press = None),
        )
        .on_mouse_up_out(
            MouseButton::Left,
            cx.listener(|s, _, _, _| s.transfers.long_press = None),
        )
    }
    pub(super) fn move_download_row(&mut self, id: &str, group: bool, delta: isize) {
        if !self.can_modify_downloads() {
            return;
        }
        if group {
            if self.lib.reorder_transfer_group(id, delta) {
                if let Some(i) = self
                    .lib
                    .transfer_options
                    .groups
                    .iter()
                    .position(|g| g == id)
                {
                    self.transfers.group_page = i / GROUP_PAGE;
                    self.transfers.notice = format!(
                        "{id} · Group {} of {}",
                        i + 1,
                        self.lib.transfer_options.groups.len()
                    );
                }
                self.save();
            } else {
                self.transfers.notice = "Already at the edge of the group list.".into();
            }
            return;
        }
        if self.transfers.tab == DownloadTab::Local {
            let opts = &mut self.lib.transfer_options;
            let archives = opts
                .archives
                .iter()
                .map(|a| &a.book.url)
                .collect::<HashSet<_>>();
            let mut local = self
                .lib
                .entries
                .iter()
                .filter(|g| {
                    g.site == Site::Local
                        && !archives.contains(&g.url)
                        && !opts.hidden_local.contains(&g.url)
                })
                .map(|g| &g.url)
                .collect::<HashSet<_>>();
            opts.local_order.retain(|url| local.remove(url));
            opts.local_order.extend(
                self.lib
                    .entries
                    .iter()
                    .filter(|g| local.contains(&g.url))
                    .map(|g| g.url.clone()),
            );
        }
        if self.lib.order_download(id, delta) {
            self.save();
        } else {
            self.transfers.notice = "Already at the edge of this group.".into();
        }
    }
    fn batch_jobs(&self, action: TransferAction) -> impl Iterator<Item = &TransferRecord> {
        let selected = self.transfers.selection();
        self.lib.transfers.iter().filter(move |j| {
            (selected.is_empty() || selected.contains(&j.gallery.url))
                && matches!(
                    (&j.state, action),
                    (Queued | Active, Pause)
                        | (Paused, Resume)
                        | (Failed(_) | Cancelled, Retry)
                        | (Active | Queued | Paused, Cancel)
                )
        })
    }
    fn selection_tools(&self, visible: &[String], cx: &Context<Self>) -> Div {
        let state = &self.transfers;
        let selected = state.selection();
        let has = !selected.is_empty();
        let mut bar = row().flex_wrap();
        if !visible.is_empty() {
            let labels = visible.to_vec();
            bar = bar.child(self.button(
                cx,
                "pick-visible",
                ButtonKind::Quiet,
                format!("Select shown ({})", visible.len()),
                move |s, _, _| s.transfers.selection_mut().extend(labels.iter().cloned()),
            ));
            bar = bar.child(self.button(
                cx,
                "pick-download-matches",
                ButtonKind::Quiet,
                "Select all matches",
                |s, _, _| {
                    if let Some((_, Some(regex))) = &s.transfers.filter {
                        let ids = s.lib.matching_downloads(
                            s.transfers.tab,
                            s.transfers.group.as_deref(),
                            |g| matches_search(regex, g),
                        );
                        s.transfers.selection_mut().extend(ids);
                    }
                },
            ));
        }
        if has {
            bar = bar.child(self.button(
                cx,
                "clear-selected",
                ButtonKind::Selected,
                format!("{} selected · Clear", selected.len()),
                |s, _, _| s.transfers.selection_mut().clear(),
            ));
        }
        if state.tab == DownloadTab::Galleries {
            for (action, label) in [
                (Pause, "Pause"),
                (Resume, "Resume"),
                (Retry, "Retry"),
                (Cancel, "Cancel"),
            ] {
                if !has && action == Cancel {
                    continue;
                }
                let count = self.batch_jobs(action).count();
                if count == 0 {
                    continue;
                }
                let scope = if has { "selected" } else { "all" };
                bar = bar.child(self.button(
                    cx,
                    format!("bulk-{action:?}"),
                    ButtonKind::Secondary,
                    format!("{label} {scope} ({count})"),
                    move |s, _, _| {
                        if has == s.transfers.selection().is_empty() {
                            return;
                        }
                        let urls = s
                            .batch_jobs(action)
                            .map(|j| j.gallery.url.clone())
                            .collect::<Vec<_>>();
                        if !urls.is_empty() {
                            s.request_transfer(&urls, action);
                        }
                    },
                ));
            }
        }
        let mut tools = div().flex().flex_col().gap_2().child(bar);
        if !has {
            return tools;
        }
        let mut batch = row().flex_wrap();
        let jobs = self
            .lib
            .transfers
            .iter()
            .filter(|j| selected.contains(&j.gallery.url))
            .collect::<Vec<_>>();
        let in_use = jobs.iter().any(|j| j.state.pending())
            || self.lib.transfers.iter().any(|j| {
                j.state != Cancelled
                    && j.plan
                        .previous
                        .as_ref()
                        .is_some_and(|p| selected.contains(&p.url))
            });
        if in_use {
            batch = batch.child(meta(
                "Finish or cancel selected jobs before removing or replacing them.",
                self.theme(),
            ));
        } else {
            if jobs.len() == selected.len()
                && jobs
                    .iter()
                    .all(|j| j.state == Completed && j.plan.published_ticket.is_some())
            {
                batch = batch.child(self.button(
                    cx,
                    "redo-picked",
                    ButtonKind::Secondary,
                    "Download selected again",
                    |s, _, _| {
                        s.transfers.confirm = Some(Confirmation::Redo(
                            s.transfers.selection().iter().cloned().collect(),
                            None,
                        ))
                    },
                ));
            }
            batch = batch.child(self.button(
                cx,
                "dismiss-picked",
                ButtonKind::Secondary,
                "Remove selected · Keep files",
                |s, _, _| {
                    s.transfers.confirm = Some(Confirmation::Remove(
                        s.transfers.selection().iter().cloned().collect(),
                    ))
                },
            ));
            if state.tab != DownloadTab::Local
                && jobs.iter().all(|j| {
                    j.state == Completed
                        && j.plan.published_ticket.is_some()
                        && self.offline(&j.gallery)
                })
            {
                batch = batch.child(self.button(
                    cx,
                    "delete-picked",
                    ButtonKind::Quiet,
                    "Delete selected files",
                    |s, _, _| {
                        let ids = s.transfers.selection().iter().cloned().collect::<Vec<_>>();
                        s.review_removal(&ids, true)
                    },
                ));
            }
        }
        tools = tools.child(batch);
        if state.tab != DownloadTab::Local && !self.lib.transfer_options.groups.is_empty() {
            let mut moves = row()
                .flex_wrap()
                .child(meta("Move selected to", self.theme()));
            for name in std::iter::once("").chain(
                state
                    .groups(&self.lib.transfer_options)
                    .iter()
                    .map(String::as_str),
            ) {
                let dest = name.to_owned();
                let label = if name.is_empty() { "Ungrouped" } else { name };
                moves = moves.child(self.button(
                    cx,
                    format!("move-selected-{name}"),
                    ButtonKind::Secondary,
                    label.to_owned(),
                    move |s, _, _| s.move_selection(&dest),
                ));
            }
            tools = tools.child(moves);
        }
        tools
    }
    fn row_action(
        &self,
        url: &str,
        action: TransferAction,
        label: impl Caption,
        cx: &Context<Self>,
    ) -> AnyElement {
        let id = url.to_owned();
        self.button(
            cx,
            format!("task-{action:?}-{id}"),
            if matches!(action, Resume | Retry) {
                ButtonKind::Primary
            } else {
                ButtonKind::Secondary
            },
            label,
            move |s, _, _| s.request_transfer(std::slice::from_ref(&id), action),
        )
    }
    fn task_controls(&self, job: &TransferRecord, cx: &Context<Self>) -> Div {
        let url = &job.gallery.url;
        let mut controls = row().flex_wrap();
        if matches!(job.state, Active | Queued) {
            controls = controls.child(self.row_action(url, Pause, "Pause", cx));
        }
        if job.state == Paused {
            controls = controls.child(self.row_action(url, Resume, "Resume", cx));
        }
        if matches!(job.state, Queued | Active | Paused) {
            controls = controls.child(self.row_action(url, Cancel, "Cancel", cx));
        }
        if matches!(job.state, Queued | Paused) {
            controls = controls.child(self.row_action(
                url,
                TogglePriority,
                if job.priority {
                    "Priority · High"
                } else {
                    "Priority · Normal"
                },
                cx,
            ));
        }
        if matches!(job.state, Failed(_) | Cancelled) {
            let label = if matches!(job.state, Failed(_)) && job.done < job.gallery.pages {
                format!("Retry from page {}", job.done + 1)
            } else {
                "Retry".into()
            };
            controls = controls.child(self.row_action(url, Retry, label, cx));
        }
        controls
    }
    fn book_menu(&self, g: &Gallery, job: Option<&TransferRecord>, cx: &Context<Self>) -> Div {
        let mut menu = row().flex_wrap();
        let id = g.url.clone();
        for (step, label) in [(-1, "Move earlier"), (1, "Move later")] {
            let url = id.clone();
            menu = menu.child(self.button(
                cx,
                format!("order-{step}-{url}"),
                ButtonKind::Secondary,
                label,
                move |s, _, _| {
                    s.move_download_row(&url, false, step);
                },
            ));
        }
        if self.transfers.tab != DownloadTab::Local {
            let url = id.clone();
            menu = menu.child(self.button(
                cx,
                format!("refresh-tags-{url}"),
                ButtonKind::Quiet,
                "Refresh tags",
                move |s, _, _| s.refresh_download_tags(Some(&url)),
            ));
        }
        if self.lib.version_in_use(&id) {
            return menu.child(meta(
                "Previous version in use. Finish or remove the update first.",
                self.theme(),
            ));
        }
        if let Some(job) = job {
            if matches!(job.state, Paused | Queued | Failed(_) | Cancelled) {
                let url = id.clone();
                menu = menu.child(self.button(
                    cx,
                    format!("timeout-{url}"),
                    ButtonKind::Secondary,
                    format!("Timeout · {} s", job.plan.timeout),
                    move |s, _, _| {
                        if !s.can_modify_downloads() {
                            return;
                        }
                        if let Some(j) = s.lib.transfers.iter_mut().find(|j| j.gallery.url == url) {
                            j.plan.timeout = match j.plan.timeout {
                                0..=9 => 10,
                                10..=14 => 15,
                                15..=29 => 30,
                                30..=59 => 60,
                                60..=119 => 120,
                                _ => 5,
                            };
                            s.save();
                        }
                    },
                ));
                if job.can_choose_quality() {
                    let url = id.clone();
                    menu = menu.child(self.button(
                        cx,
                        format!("quality-{url}"),
                        ButtonKind::Secondary,
                        if job.plan.original {
                            "Use resampled"
                        } else {
                            "Use originals"
                        },
                        move |s, _, _| {
                            if !s.can_modify_downloads() {
                                return;
                            }
                            if let Some(original) = s
                                .lib
                                .transfers
                                .iter()
                                .find(|j| j.gallery.url == url)
                                .map(|j| !j.plan.original)
                                && s.lib.choose_quality(&url, original)
                            {
                                s.save();
                            }
                        },
                    ));
                }
            }
            if job.state == Completed && job.plan.published_ticket.is_none() {
                menu=menu.child(meta("This ZIP has no download ID. You can read it or remove the task without changing the file.",self.theme()));
            } else if job.state == Completed {
                let url = id.clone();
                menu = menu.child(self.button(
                    cx,
                    format!("redo-{url}"),
                    ButtonKind::Secondary,
                    "Download again",
                    move |s, _, _| {
                        s.transfers.confirm = Some(Confirmation::Redo(vec![url.clone()], None))
                    },
                ));
                if matches!(g.site, Site::Eh | Site::Ex) {
                    let book = g.clone();
                    menu = menu.child(self.button(
                        cx,
                        format!("version-{id}"),
                        ButtonKind::Secondary,
                        "Check for update",
                        move |s, _, _| s.check_download_version(book.clone()),
                    ));
                }
                let url = id.clone();
                let total = g.pages.max(1);
                let current = self.transfers.repair_page.clamp(1, total);
                let t = self.theme();
                let mut stepper = row().flex_wrap().items_center().gap(px(4.));
                for (step_id, label, next) in [
                    ("m10", "−10", current.saturating_sub(10).max(1)),
                    ("m1", "−1", current.saturating_sub(1).max(1)),
                ] {
                    stepper = stepper.child(self.button(
                        cx,
                        format!("repair-{step_id}-{url}"),
                        ButtonKind::Secondary,
                        label,
                        move |s, _, _| s.transfers.repair_page = next,
                    ));
                }
                stepper = stepper.child(
                    div()
                        .font_family(theme::PIXEL)
                        .text_size(px(12.))
                        .px(px(8.))
                        .py(px(4.))
                        .rounded(px(4.))
                        .bg(rgb(t.surface_2))
                        .border_1()
                        .border_color(rgb(t.rule))
                        .text_color(rgb(t.ink))
                        .child(format!("Page {current} / {total}")),
                );
                for (step_id, label, next) in [
                    ("p1", "+1", current.saturating_add(1).min(total)),
                    ("p10", "+10", current.saturating_add(10).min(total)),
                ] {
                    stepper = stepper.child(self.button(
                        cx,
                        format!("repair-{step_id}-{url}"),
                        ButtonKind::Secondary,
                        label,
                        move |s, _, _| s.transfers.repair_page = next,
                    ));
                }
                stepper = stepper.child(self.button(
                    cx,
                    format!("repair-{url}"),
                    ButtonKind::Secondary,
                    "Re-fetch page",
                    move |s, _, _| {
                        let page = s.transfers.repair_page.clamp(1, total);
                        s.transfers.confirm =
                            Some(Confirmation::Redo(vec![url.clone()], Some(page)));
                    },
                ));
                menu = menu.child(stepper);
            }
            if job.state.pending() {
                return menu;
            }
        }
        let keep = id.clone();
        menu = menu.child(self.button(
            cx,
            format!("remove-{keep}"),
            ButtonKind::Quiet,
            "Remove task only",
            move |s, _, _| s.transfers.confirm = Some(Confirmation::Remove(vec![keep.clone()])),
        ));
        if self.transfers.tab != DownloadTab::Local
            && job.is_none_or(|j| j.state == Completed && j.plan.published_ticket.is_some())
            && self.offline(g)
        {
            menu = menu.child(self.button(
                cx,
                format!("delete-{id}"),
                ButtonKind::Danger,
                "Delete file",
                move |s, _, _| s.review_removal(std::slice::from_ref(&id), true),
            ));
        }
        menu
    }
    fn download_row(&self, g: &Gallery, job: Option<&TransferRecord>, cx: &Context<Self>) -> Div {
        let t = self.theme();
        let selected = self.transfers.selection().contains(&g.url);
        let opts = &self.lib.transfer_options;
        let grid = opts.grid_for(self.transfers.tab);
        let book = g.clone();
        let mut content = div().flex().flex_col().gap_2().flex_1().min_w_0().child(
            self.trigger(
                format!("inspect-{}", g.url),
                g.title.clone(),
                cx,
                move |s, w, cx| {
                    if !std::mem::take(&mut s.transfers.held) {
                        s.details(book.clone(), w, cx);
                    }
                },
            )
            .child(title(g.title.clone()).truncate()),
        );
        let mut controls = row().flex_wrap();
        if let Some(j) = job {
            let (label, color) = match j.state {
                Active if j.done == g.pages => ("Active · Checking ZIP", t.primary),
                Active => ("Active", t.primary),
                Queued => ("Queued", t.muted),
                Pausing => ("Pausing at page boundary", t.attention),
                Paused => ("Paused", t.attention),
                Cancelling => ("Cancelling", t.attention),
                Cancelled => ("Cancelled", t.muted),
                Failed(_) => ("Failed", t.danger),
                Completed => ("Completed", t.primary),
            };
            let quality = if j.plan.original {
                "Original"
            } else {
                "Resampled"
            };
            let conversion = if j.png {
                "WebP → PNG"
            } else {
                "Original formats"
            };
            let ratio = if g.pages == 0 {
                0.
            } else {
                (j.done.min(g.pages) as f32 / g.pages as f32).clamp(0., 1.)
            };
            let status_pill = div()
                .flex()
                .items_center()
                .gap(px(5.))
                .px(px(8.))
                .py(px(2.))
                .rounded(px(4.))
                .bg(rgb(t.surface_2))
                .border_1()
                .border_color(rgb(t.rule))
                .text_size(px(12.))
                .text_color(rgb(color))
                .child(div().size(px(6.)).rounded_full().bg(rgb(color)))
                .child(label);
            let progress_bar = div()
                .w_full()
                .h(px(6.))
                .rounded(px(3.))
                .overflow_hidden()
                .bg(rgb(t.surface_2))
                .border_1()
                .border_color(rgb(t.rule))
                .child(div().h_full().w(relative(ratio)).bg(rgb(color)));
            content = content
                .child(
                    meta(
                        format!(
                            "{} · {quality} · {conversion} · {} s",
                            g.site.host(),
                            j.plan.timeout
                        ),
                        t,
                    )
                    .truncate(),
                )
                .child(
                    row()
                        .flex_wrap()
                        .child(status_pill)
                        .child(meta(format!("{} / {} pages", j.done, g.pages), t)),
                )
                .child(progress_bar);
            if let Some(old) = &j.plan.previous {
                content = content.child(meta(
                    format!("Updating {} · Previous ZIP protected", old.title),
                    t,
                ));
            }
            if let Failed(reason) = &j.state {
                content = content.child(div().text_color(rgb(t.danger)).child(reason.clone()));
            }
            controls = self.task_controls(j, cx);
        } else {
            content = content.child(meta(format!("{} pages · {}", g.pages, g.url), t).truncate());
        }
        if self.offline(g) {
            let book = g.clone();
            controls = controls.child(self.button(
                cx,
                format!("offline-{}", g.url),
                ButtonKind::Primary,
                "Read offline",
                move |s, w, cx| {
                    let page = s.lib.progress.get(&book.url).copied().unwrap_or(1);
                    s.open_reader(book.clone(), page, w, cx);
                },
            ));
        } else if job.is_none_or(|j| j.state == Completed) {
            content = content.child(meta("Not available in the current folder", t));
        }
        let url = g.url.clone();
        let id = url.clone();
        controls = controls
            .child(self.button(
                cx,
                format!("pick-{url}"),
                if selected {
                    ButtonKind::Selected
                } else {
                    ButtonKind::Quiet
                },
                if selected { "Selected" } else { "Select" },
                move |s, _, _| {
                    let selected = s.transfers.selection_mut();
                    if !selected.remove(&url) {
                        selected.insert(url.clone());
                    }
                },
            ))
            .child(self.button(
                cx,
                format!("menu-{id}"),
                ButtonKind::Quiet,
                "More",
                move |s, _, _| {
                    s.transfers.menu = (s.transfers.menu.as_ref() != Some(&id)).then(|| id.clone());
                    s.transfers.repair_page = 1;
                },
            ));
        content = content.child(controls);
        if self.transfers.menu.as_ref() == Some(&g.url) {
            content = content.child(self.book_menu(g, job, cx));
        }
        let mut item = row()
            .items_start()
            .flex_none()
            .p_3()
            .rounded(px(8.))
            .bg(rgb(t.surface_1))
            .border_1()
            .border_color(rgb(if selected { t.primary } else { t.rule }));
        let columns = opts
            .book_columns
            .clamp(1, 6)
            .min(((self.available / 288.) as usize).max(1));
        if grid {
            item = item.w(px(self.available / columns as f32 - 10.));
        } else {
            item = item.w_full();
        }
        if selected {
            item = item.bg(rgb(t.selection));
        }
        if self.offline(g) && !self.lib.hide_covers {
            item = item.child(
                div()
                    .rounded(px(6.))
                    .overflow_hidden()
                    .border_1()
                    .border_color(rgb(t.rule))
                    .child(self.cover(g, 64., 96.)),
            );
        }
        self.download_context(item.child(content), &g.url, false, cx)
    }
    pub(super) fn download_rows(&self, filter: &Regex, cx: &Context<Self>) -> Div {
        let state = &self.transfers;
        let opts = &self.lib.transfer_options;
        let matched = |g: &Gallery| matches_search(filter, g);
        let page = self.lib.download_page(
            state.tab,
            state.group.as_deref(),
            matched,
            state.offsets[state.tab.index()],
            |g| self.offline(g),
        );
        let grouped = state.tab != DownloadTab::Local && !opts.groups.is_empty();
        let urls = page
            .rows
            .iter()
            .filter(|item| {
                !item.saved_only && (!grouped || !opts.collapsed_groups.contains(item.group))
            })
            .map(|r| r.book.url.clone())
            .collect::<Vec<_>>();
        let mut body = div()
            .flex()
            .flex_col()
            .gap_3()
            .child(self.selection_tools(&urls, cx));
        if page.pages > 1 {
            body = body.child(self.download_pager(page.number, page.pages, "top", cx));
        }
        for rows in page
            .rows
            .chunk_by(|a, b| a.group == b.group && a.saved_only == b.saved_only)
        {
            let group = rows[0].group;
            if rows[0].saved_only {
                body = body.child(heading("Offline ZIPs", 18.));
                for row_data in rows {
                    let book = row_data.book.clone();
                    body = body.child(row().flex_wrap().child(title(book.title.clone())).child(
                        self.button(
                            cx,
                            format!("read-saved-{}", book.url),
                            ButtonKind::Primary,
                            "Read offline",
                            move |s, w, cx| {
                                let p = s.lib.progress.get(&book.url).copied().unwrap_or(1);
                                s.open_reader(book.clone(), p, w, cx);
                            },
                        ),
                    ));
                }
                continue;
            }
            if grouped {
                let t = self.theme();
                let name = group.to_owned();
                let label = if group.is_empty() { "Ungrouped" } else { group };
                let collapsed = opts.collapsed_groups.contains(group);
                let count = page.counts.get(group).copied().unwrap_or(rows.len());
                let header = row()
                    .w_full()
                    .justify_between()
                    .px(px(12.))
                    .py(px(8.))
                    .rounded(px(6.))
                    .bg(rgb(t.surface_1))
                    .border_1()
                    .border_color(rgb(t.rule))
                    .child(self.button(
                        cx,
                        format!("expand-group-{group}"),
                        ButtonKind::Secondary,
                        format!(
                            "{} {label} ({count})",
                            if collapsed { "Expand" } else { "Collapse" }
                        ),
                        move |s, _, _| {
                            let groups = &mut s.lib.transfer_options.collapsed_groups;
                            if !groups.remove(&name) {
                                groups.insert(name.clone());
                            }
                            s.save();
                        },
                    ));
                let name = group.to_owned();
                let header = header.child(self.button(
                    cx,
                    format!("group-actions-{group}"),
                    ButtonKind::Quiet,
                    "Group menu",
                    move |s, _, _| s.open_download_menu(&name, true),
                ));
                body = body.child(self.download_context(header, group, true, cx));
                if collapsed {
                    continue;
                }
            }
            let mut list = div().flex().w_full().items_start().gap_2();
            if opts.grid_for(state.tab) {
                list = list.flex_wrap();
            } else {
                list = list.flex_col();
            }
            body = body
                .child(list.children(rows.iter().map(|r| self.download_row(r.book, r.job, cx))));
        }
        if page.pages > 1 {
            body = body.child(self.download_pager(page.number, page.pages, "bottom", cx));
        }
        if page.total == 0 {
            body = body.child(meta(
                if state.group.is_some() || !filter.as_str().is_empty() {
                    "No matches. Clear search or choose All groups."
                } else {
                    match state.tab {
                        DownloadTab::Galleries => {
                            "No gallery downloads. Choose Download on a gallery to save a ZIP."
                        }
                        DownloadTab::Archives => {
                            "No completed site archives. Open Site archives in gallery details."
                        }
                        DownloadTab::Local => {
                            "No local books here. Add folders or archives from Settings."
                        }
                    }
                },
                self.theme(),
            ));
        }
        body
    }
    fn download_pager(
        &self,
        number: usize,
        pages: usize,
        position: &str,
        cx: &Context<Self>,
    ) -> Div {
        let mut controls = row().flex_wrap().child(meta(
            format!("Page {} of {pages}", number + 1),
            self.theme(),
        ));
        for (step, name) in [(-1, "Previous"), (1, "Next")] {
            if let Some(next) = number.checked_add_signed(step).filter(|n| *n < pages) {
                controls = controls.child(self.button(
                    cx,
                    format!("page-{position}-{step}"),
                    ButtonKind::Secondary,
                    name,
                    move |s, _, _| {
                        s.transfers.offsets[s.transfers.tab.index()] = next;
                        s.transfers.menu = None;
                        s.transfers.scroll.scroll_to_top_of_item(0);
                    },
                ));
            }
        }
        controls
    }
}
