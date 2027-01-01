use super::*;
use crate::ui::shell::IMPORT;
use koma_desktop::pictures::size_text;
use koma_domain::{DownloadRow, saved_when};
use std::time::{SystemTime, UNIX_EPOCH};

const ROW: f32 = 98.;
const SAVE_AS: &str = "save-as";

fn matches_search(filter: &regex::Regex, g: &Gallery) -> bool {
    filter.as_str().is_empty()
        || filter.is_match(&g.title)
        || filter.is_match(&g.url)
        || g.tags.iter().any(|t| filter.is_match(&t.name))
}

impl Desk {
    pub(super) fn download_matches(&self) -> impl Fn(&Gallery) -> bool + '_ {
        self.download_matches_in(
            self.transfers
                .phase
                .filter(|_| self.transfers.tab == DownloadTab::Galleries),
        )
    }
    fn download_matches_in(&self, phase: Option<Phase>) -> impl Fn(&Gallery) -> bool + '_ {
        let filter = RegexBuilder::new(&if self.transfers.regex {
            self.query.text.clone()
        } else {
            regex::escape(self.query.text.trim())
        })
        .case_insensitive(true)
        .size_limit(1 << 20)
        .build()
        .ok();
        let phases: HashMap<&str, Phase> = self
            .lib
            .transfers
            .iter()
            .map(|j| (j.gallery.url.as_str(), Phase::of(&j.state)))
            .collect();
        move |g: &Gallery| {
            filter.as_ref().is_some_and(|f| matches_search(f, g))
                && self.query.source.is_none_or(|site| site == g.site)
                && self
                    .query
                    .chips
                    .iter()
                    .all(|(tag, exclude)| g.tags.contains(tag) != *exclude)
                && phase.is_none_or(|phase| {
                    let actual = phases
                        .get(g.url.as_str())
                        .copied()
                        .unwrap_or(Phase::Finished);
                    if phase == Phase::Queue {
                        matches!(
                            actual,
                            Phase::Running | Phase::Waiting | Phase::Paused | Phase::Cancelled
                        )
                    } else {
                        actual == phase
                    }
                })
        }
    }
    fn open_download_menu(
        &mut self,
        id: &str,
        group: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if group {
            self.transfers.managing = Some(id.into());
            if !self.layer_open(OPTIONS) {
                self.toggle_layer(OPTIONS, w, cx);
            }
            return;
        }
        let Some(book) = self
            .lib
            .transfers
            .iter()
            .map(|j| &j.gallery)
            .chain(self.lib.transfer_options.archives.iter().map(|a| &a.book))
            .chain(self.lib.entries.iter())
            .find(|g| g.url == id)
            .cloned()
        else {
            return;
        };
        self.transfers.repair_page = 1;
        self.details(book, w, cx);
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
            cx.listener(move |s, _, w, cx| {
                s.open_download_menu(&right, group, w, cx);
                cx.notify();
            }),
        )
        .on_key_down(cx.listener(move |s, e: &KeyDownEvent, w, cx| {
            if e.keystroke.modifiers.alt && matches!(e.keystroke.key.as_str(), "up" | "down") {
                let delta = if e.keystroke.key == "up" { -1 } else { 1 };
                s.move_download_row(&key, group, delta);
                cx.stop_propagation();
                cx.notify();
                return;
            }
            if e.keystroke.key == "f10" && e.keystroke.modifiers.shift {
                s.open_download_menu(&key, group, w, cx);
                cx.stop_propagation();
                cx.notify();
            }
        }))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |s, _, w, cx| {
                let id = left.clone();
                s.transfers.held = false;
                let timer = cx.background_executor().timer(Duration::from_millis(550));
                s.transfers.long_press = Some(cx.spawn_in(w, async move |view, cx| {
                    timer.await;
                    let _ = view.update_in(cx, |s, w, cx| {
                        s.open_download_menu(&id, group, w, cx);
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

    fn listing_key(&self) -> ListingKey {
        let grid = self.lib.transfer_options.grid_for(self.transfers.tab);
        let columns = if grid {
            self.lib
                .transfer_options
                .book_columns
                .clamp(1, 6)
                .min(((self.available / 160.) as usize).max(1))
        } else {
            0
        };
        ListingKey {
            tab: self.transfers.tab,
            group: self.transfers.group.clone(),
            phase: self.transfers.phase,
            text: self.query.text.clone(),
            regex: self.transfers.regex,
            columns,
        }
    }
    fn refresh_listing(&mut self) {
        let key = self.listing_key();
        if !self.transfers.stale && self.transfers.listing.key == key {
            return;
        }
        let mut counts = [0; 6];
        for row in self.lib.download_list(
            DownloadTab::Galleries,
            key.group.as_deref(),
            self.download_matches_in(None),
            |g| self.offline(g),
        ) {
            let phase = row.job.map_or(Phase::Finished, |job| Phase::of(&job.state));
            counts[phase as usize] += 1;
        }
        let (items, matching) = {
            let jobs: HashMap<&str, usize> = self
                .lib
                .transfers
                .iter()
                .enumerate()
                .map(|(i, j)| (j.gallery.url.as_str(), i))
                .collect();
            let entries: HashMap<&str, usize> = self
                .lib
                .entries
                .iter()
                .enumerate()
                .map(|(i, g)| (g.url.as_str(), i))
                .collect();
            let archives: HashMap<&str, usize> = self
                .lib
                .transfer_options
                .archives
                .iter()
                .enumerate()
                .map(|(i, a)| (a.book.url.as_str(), i))
                .collect();
            let rows = self.lib.download_list(
                key.tab,
                key.group.as_deref(),
                self.download_matches(),
                |g| self.offline(g),
            );
            let found = |row: &DownloadRow| {
                let url = row.book.url.as_str();
                row.job
                    .and_then(|_| jobs.get(url).copied().map(Shown::Job))
                    .or_else(|| {
                        archives
                            .get(url)
                            .copied()
                            .filter(|_| key.tab == DownloadTab::Archives)
                            .map(Shown::Archive)
                    })
                    .or_else(|| entries.get(url).copied().map(Shown::Entry))
            };
            let grouped = rows.iter().any(|r| !r.group.is_empty());
            let mut items = Vec::with_capacity(rows.len());
            for members in rows.chunk_by(|a, b| a.group == b.group && a.saved_only == b.saved_only)
            {
                let group = members[0].group;
                if grouped && !members[0].saved_only {
                    let collapsed = self.lib.transfer_options.collapsed_groups.contains(group);
                    items.push(Item::Heading(group.to_owned(), members.len(), collapsed));
                    if collapsed {
                        continue;
                    }
                }
                let shown = members.iter().filter_map(found);
                if key.columns == 0 {
                    items.extend(shown.map(Item::Row));
                } else {
                    items.extend(
                        shown
                            .collect::<Vec<_>>()
                            .chunks(key.columns)
                            .map(|line| Item::Cards(line.to_vec())),
                    );
                }
            }
            (items, rows.len())
        };
        let moved = self.transfers.listing.key.tab != key.tab
            || self.transfers.listing.key.phase != key.phase
            || self.transfers.listing.key.text != key.text;
        if self.transfers.rows.item_count() != items.len() || moved {
            let top = self.transfers.rows.logical_scroll_top();
            self.transfers.rows.reset(items.len());
            if !moved {
                self.transfers.rows.scroll_to(top);
            }
        }
        self.transfers.listing = Listing {
            key,
            matching,
            items,
            counts,
        };
        self.transfers.stale = false;
    }
    pub(super) fn shown_download(
        &self,
        shown: Shown,
    ) -> Option<(&Gallery, Option<&TransferRecord>)> {
        match shown {
            Shown::Job(i) => self.lib.transfers.get(i).map(|j| (&j.gallery, Some(j))),
            Shown::Entry(i) => self.lib.entries.get(i).map(|g| (g, None)),
            Shown::Archive(i) => self
                .lib
                .transfer_options
                .archives
                .get(i)
                .map(|a| (&a.book, None)),
        }
    }
    fn saved_note(&mut self, g: &Gallery) -> String {
        let Some(found) = self.transfers.saved.get(&g.url) else {
            self.transfers.saved.insert(g.url.clone(), None);
            let (tx, folder, book) = (self.tx.clone(), self.downloads_dir(), g.clone());
            self.transfers.background.run(move || {
                let found = net::archive_path(&book, &folder)
                    .ok()
                    .and_then(|path| std::fs::metadata(path).ok())
                    .and_then(|meta| {
                        let at = meta.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
                        Some((meta.len(), at.as_secs() as i64))
                    });
                if found.is_some() {
                    let _ =
                        tx.send_blocking(Event::Transfer(TransferEvent::Saved(book.url, found)));
                }
            });
            return String::new();
        };
        let Some((bytes, at)) = *found else {
            return String::new();
        };
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64;
        let (today, clock, day) = saved_when(at, now);
        let when = if today {
            self.tr("today {time}").replace("{time}", &clock)
        } else {
            day
        };
        format!("{}, {when}", size_text(bytes))
    }
    pub(in crate::ui) fn translated(&self, text: &str) -> String {
        koma_desktop::locale::Locale::from_code(&self.lib.locale)
            .say(text)
            .into_owned()
    }
    fn job_note(&self, job: &TransferRecord) -> (String, String, u32) {
        let t = self.theme();
        let pages = |key: &'static str| {
            self.tr(key)
                .replace("{done}", &job.done.to_string())
                .replace("{n}", &job.gallery.pages.to_string())
        };
        let progress = pages("{done} of {n} pages");
        let (state, note, ink) = match &job.state {
            Active if job.done == job.gallery.pages => {
                ("Running", self.tr("Checking ZIP").to_owned(), t.accent)
            }
            Active => ("Running", progress, t.accent),
            Pausing => ("Pausing", progress, t.amber),
            Cancelling => ("Cancelling", progress, t.amber),
            Paused => ("Paused", progress, t.amber),
            Cancelled => ("Cancelled", progress, t.second),
            Completed => ("Finished", String::new(), t.second),
            Queued => {
                let note = match self.lib.place_in_line(&job.gallery.url) {
                    Some(1) | None => self.tr("Next in line").to_owned(),
                    Some(2) => self.tr("Second in line").to_owned(),
                    Some(n) => self.tr("Number {n} in line").replace("{n}", &n.to_string()),
                };
                ("Waiting", note, t.second)
            }
            Failed(reason) => {
                let state = self
                    .tr("Stopped at page {n}")
                    .replace("{n}", &(job.done + 1).min(job.gallery.pages).to_string());
                return (state, self.translated(reason), t.coral);
            }
        };
        (self.tr(state).to_owned(), note, ink)
    }
    fn jobless_state(&self, g: &Gallery) -> &'static str {
        if self.offline(g) {
            "Finished"
        } else {
            "Not available in the current folder"
        }
    }
    fn row_action(
        &self,
        url: &str,
        state: &TransferState,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let (action, icon, label) = match state {
            Active => (Pause, Icon::Pause, "Pause"),
            Queued => (TogglePriority, Icon::Play, "Start"),
            Paused => (Resume, Icon::Play, "Go on"),
            Failed(_) | Cancelled => (Retry, Icon::Refresh, "Try again"),
            Pausing | Cancelling | Completed => return None,
        };
        let url = url.to_owned();
        Some(self.action(
            cx,
            format!("task-{action:?}-{url}"),
            ButtonKind::Quiet,
            icon,
            label,
            move |s, _, _| s.request_transfer(std::slice::from_ref(&url), action),
        ))
    }
    fn read_download(&self, g: &Gallery, wide: bool, cx: &Context<Self>) -> Option<AnyElement> {
        if !self.offline(g) {
            return None;
        }
        let book = g.clone();
        let decen = book.clone();
        Some(
            row()
                .gap(px(8.))
                .child(self.action(
                    cx,
                    format!("offline-{}", g.url),
                    ButtonKind::Quiet,
                    Icon::Read,
                    "Read",
                    move |s, w, cx| {
                        let page = s.lib.progress.get(&book.url).copied().unwrap_or(1);
                        s.open_reader(book.clone(), page, w, cx);
                    },
                ))
                .child(if wide {
                    self.action(
                        cx,
                        format!("download-decen-{}", g.url),
                        ButtonKind::Secondary,
                        Icon::Spark,
                        "Decen book",
                        move |s, w, c| s.decensor_book(&decen, w, c),
                    )
                } else {
                    self.icon_button(
                        cx,
                        format!("download-decen-{}", g.url),
                        Icon::Spark,
                        "Decen book",
                        move |s, w, c| s.decensor_book(&decen, w, c),
                    )
                })
                .into_any_element(),
        )
    }
    fn inspect(&self, g: &Gallery, cx: &Context<Self>) -> Stateful<Div> {
        let book = g.clone();
        self.labeled_trigger(
            format!("inspect-{}", g.url),
            g.title.clone(),
            false,
            cx,
            move |s, w, cx| {
                if std::mem::take(&mut s.transfers.held) {
                    return;
                }
                if w.modifiers().secondary(cx) || !s.transfers.selection().is_empty() {
                    s.transfers.toggle_choice(&book.url);
                } else {
                    s.transfers.repair_page = 1;
                    s.details(book.clone(), w, cx);
                }
            },
        )
    }
    fn cover_mark(&self, g: &Gallery, width: f32, height: f32) -> Div {
        let t = self.theme();
        let chosen = self.transfers.selection().contains(&g.url);
        div()
            .relative()
            .flex_shrink_0()
            .w(px(width))
            .h(px(height))
            .when(!self.lib.hide_covers, |d| {
                d.child(self.cover(g, width, height))
            })
            .when(!self.transfers.selection().is_empty(), |d| {
                d.child(
                    div()
                        .absolute()
                        .left(px(6.))
                        .top(px(6.))
                        .rounded(px(3.))
                        .bg(rgb(t.ground))
                        .child(check_box(chosen, t)),
                )
            })
    }
    fn download_row(&mut self, shown: Shown, cx: &Context<Self>) -> Div {
        let t = self.theme();
        let note = match self.shown_download(shown) {
            Some((g, job)) if job.is_none_or(|j| j.state == Completed) => {
                let g = g.clone();
                self.saved_note(&g)
            }
            _ => String::new(),
        };
        let Some((g, job)) = self.shown_download(shown) else {
            return div();
        };
        let narrow = self.narrow();
        let selected = self.transfers.selection().contains(&g.url);
        let (state, mut line, ink) = match job {
            Some(job) => self.job_note(job),
            None => (
                self.tr(self.jobless_state(g)).to_owned(),
                String::new(),
                t.second,
            ),
        };
        if line.is_empty() {
            line = note;
        }
        if let Some(old) = job.and_then(|j| j.plan.previous.as_ref()) {
            line = self
                .tr("Updating {title} · Previous ZIP protected")
                .replace("{title}", &old.title);
        }
        let sub = g
            .effective_language()
            .map(|name| self.tr_language(name))
            .into_iter()
            .chain(g.artist().map(str::to_owned))
            .collect::<Vec<_>>()
            .join(", ");
        let done = job.map_or(g.pages, |j| j.done);
        let cells = match job.map(|j| &j.state) {
            Some(Failed(_)) => t.coral,
            Some(Paused | Pausing) => t.amber,
            Some(Active | Queued | Cancelled | Cancelling) => t.accent,
            Some(Completed) | None => t.edge,
        };
        let action = match job {
            Some(job) if job.state != Completed => self.row_action(&g.url, &job.state, cx),
            _ => self.read_download(g, self.available >= 1100., cx),
        };
        let inspect = self
            .inspect(g, cx)
            .flex()
            .items_center()
            .h_full()
            .min_w_0()
            .ml(px(-2.))
            .gap(px(24.))
            .map(|d| {
                if narrow {
                    d.flex_1()
                } else {
                    d.w(px(if self.available < 1080. { 300. } else { 412. }))
                        .flex_none()
                }
            })
            .child(self.cover_mark(g, 56., 84.))
            .child(
                column()
                    .flex_1()
                    .min_w_0()
                    .child(title(g.title.clone()).truncate().whitespace_nowrap())
                    .child(meta(sub, t).truncate().whitespace_nowrap()),
            );
        let item = row()
            .w_full()
            .h(px(ROW))
            .gap(px(24.))
            .border_b_1()
            .border_color(rgb(t.rule))
            .when(selected, |d| d.bg(rgb(t.selected)))
            .child(inspect)
            .when(!narrow, |d| {
                d.child(
                    div()
                        .flex_1()
                        .min_w(px(64.))
                        .child(page_strip(done, g.pages, cells, t)),
                )
            })
            .child(
                column()
                    .w(px(if narrow { 160. } else { 220. }))
                    .flex_none()
                    .child(
                        div()
                            .truncate()
                            .whitespace_nowrap()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(ink))
                            .child(state),
                    )
                    .child(meta(line, t).truncate().whitespace_nowrap()),
            )
            .child(
                row()
                    .w(px(if self.available >= 1100. { 246. } else { 144. }))
                    .flex_none()
                    .justify_end()
                    .children(action),
            );
        self.download_context(item, &g.url, false, cx)
    }
    fn download_card(&self, shown: Shown, width: f32, cx: &Context<Self>) -> Div {
        let t = self.theme();
        let Some((g, job)) = self.shown_download(shown) else {
            return div();
        };
        let (state, ink) = match job {
            Some(job) => {
                let (state, _, ink) = self.job_note(job);
                (state, ink)
            }
            None => (self.tr(self.jobless_state(g)).to_owned(), t.second),
        };
        let action = match job {
            Some(job) if job.state != Completed => self.row_action(&g.url, &job.state, cx),
            _ => self.read_download(g, false, cx),
        };
        let card = column()
            .w(px(width))
            .flex_none()
            .gap(px(4.))
            .p(px(6.))
            .when(self.transfers.selection().contains(&g.url), |d| {
                d.bg(rgb(t.selected))
            })
            .child(
                self.inspect(g, cx)
                    .child(self.cover_mark(g, width - 16., (width - 16.) * 1.4))
                    .child(title(g.title.clone()).truncate()),
            )
            .child(meta(state, t).text_color(rgb(ink)).truncate())
            .child(row().w_full().h(px(40.)).flex_none().children(action));
        self.download_context(card, &g.url, false, cx)
    }
    fn group_heading(&self, name: &str, count: usize, collapsed: bool, cx: &Context<Self>) -> Div {
        let t = self.theme();
        let group = name.to_owned();
        let label = self.group_name(name);
        let expand = self
            .labeled_trigger(
                format!("expand-group-{name}"),
                label.clone(),
                false,
                cx,
                move |s, _, _| {
                    let groups = &mut s.lib.transfer_options.collapsed_groups;
                    if !groups.remove(&group) {
                        groups.insert(group.clone());
                    }
                    s.save();
                },
            )
            .aria_expanded(!collapsed)
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .h(px(44.))
            .gap(px(8.))
            .child(if collapsed { Icon::Right } else { Icon::Down }.draw(14., t.second))
            .child(title(label).min_w_0().truncate())
            .child(
                div()
                    .flex_none()
                    .whitespace_nowrap()
                    .text_color(rgb(t.third))
                    .child(grouped(count)),
            );
        let header = row()
            .w_full()
            .border_b_1()
            .border_color(rgb(t.rule))
            .child(expand);
        self.download_context(header, name, true, cx)
    }
    fn download_item(&mut self, index: usize, cx: &mut Context<Self>) -> AnyElement {
        match self.transfers.listing.items.get(index).cloned() {
            Some(Item::Heading(name, count, collapsed)) => self
                .group_heading(&name, count, collapsed, cx)
                .into_any_element(),
            Some(Item::Row(shown)) => self.download_row(shown, cx).into_any_element(),
            Some(Item::Cards(line)) => {
                let columns = self.transfers.listing.key.columns.max(1) as f32;
                let width = (self.available - 2. * self.pad()) / columns - 12.;
                row()
                    .items_start()
                    .gap(px(12.))
                    .py(px(6.))
                    .children(line.into_iter().map(|s| self.download_card(s, width, cx)))
                    .into_any_element()
            }
            None => div().into_any_element(),
        }
    }

    fn state_facets(&self, cx: &Context<Self>) -> Div {
        let t = self.theme();
        let counts = self.transfers.listing.counts;
        let failed = counts[Phase::Failed as usize];
        let done = counts[Phase::Finished as usize];
        let queued = counts.iter().sum::<usize>() - failed - done;
        let tabs = row()
            .w_full()
            .gap(px(20.))
            .border_b_1()
            .border_color(rgb(t.rule))
            .children(
                [
                    (Phase::Queue, "downloads-queue", "Queue", queued),
                    (Phase::Finished, "state-Finished", "Completed", done),
                    (Phase::Failed, "state-Failed", "Failed", failed),
                ]
                .into_iter()
                .map(|(phase, id, label, count)| {
                    self.section_link(
                        cx,
                        id,
                        label,
                        count,
                        self.transfers.phase == Some(phase),
                        move |s| s.transfers.phase = Some(phase),
                    )
                }),
            );
        let mut words = vec![self.word(
            cx,
            "state-all",
            "All",
            Some(counts.iter().sum()),
            self.transfers.phase.is_none(),
            |s, _, _| s.transfers.phase = None,
        )];
        for (phase, label) in Phase::ALL {
            if matches!(phase, Phase::Finished | Phase::Failed) {
                continue;
            }
            let count = counts[phase as usize];
            if phase == Phase::Cancelled && count == 0 {
                continue;
            }
            words.push(self.word(
                cx,
                format!("state-{label}"),
                label,
                Some(count),
                self.transfers.phase == Some(phase),
                move |s, _, _| s.transfers.phase = Some(phase),
            ));
        }
        let workers = self.sized_stepper(
            cx,
            "download-workers",
            self.lib.transfer_options.workers.clamp(1, 2).to_string(),
            40.,
            |s, delta, _, _| {
                s.change_option(|p| {
                    p.workers = p.workers.saturating_add_signed(delta as isize).clamp(1, 2)
                });
            },
        );
        let format = self.drop_word(
            cx,
            SAVE_AS,
            "ZIP".to_owned(),
            self.layer_open(SAVE_AS),
            |s, w, cx| s.toggle_layer(SAVE_AS, w, cx),
        );
        let formats = [
            ("save-original", "ZIP, original images", true),
            ("save-smaller", "ZIP, smaller images", false),
        ]
        .map(|(id, label, original)| {
            MenuItem::new(id, label, move |s, _, _| {
                s.change_option(|p| p.original = original);
            })
            .on(self.lib.transfer_options.original == original)
        });
        let format = self.under(cx, format, SAVE_AS, 240., true, formats.into());
        let muted = |text: &'static str| {
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .text_color(rgb(t.third))
                .child(self.tr(text))
        };
        let options = self.drop_word(
            cx,
            OPTIONS,
            "Groups and options",
            self.layer_open(OPTIONS),
            |s, w, cx| s.toggle_layer(OPTIONS, w, cx),
        );
        let stacked = self.available < 1120.;
        let states = row()
            .id("download-states")
            .min_w_0()
            .gap(px(14.))
            .px(px(6.))
            .mx(px(-6.))
            .overflow_x_scroll()
            .child(muted("State"))
            .children(words.into_iter().map(|word| row().flex_none().child(word)));
        let controls = row()
            .gap(px(14.))
            .flex_none()
            .child(muted("At the same time"))
            .child(workers)
            .child(muted("Save as"))
            .child(format)
            .child(options);
        column().flex_none().child(tabs).child(
            div()
                .flex()
                .flex_none()
                .when(stacked, |d| d.flex_col())
                .when(!stacked, |d| d.items_center().justify_between())
                .w_full()
                .py(px(6.))
                .gap(px(6.))
                .child(states)
                .child(controls),
        )
    }
    fn chosen_ids(&self) -> Vec<String> {
        self.transfers.selection().iter().cloned().collect()
    }
    fn selection_bar(&self, cx: &Context<Self>) -> Div {
        let t = self.theme();
        let count = self.transfers.selection().len();
        let label = self
            .tr(if count == 1 {
                "1 download chosen"
            } else {
                "{n} downloads chosen"
            })
            .replace("{n}", &grouped(count));
        let mut bar = row()
            .flex_wrap()
            .min_h(px(64.))
            .px(px(24.))
            .gap_x(px(20.))
            .gap_y(px(4.))
            .child(heading(label, 18.).w(px(220.)).truncate())
            .child(
                row()
                    .gap(px(8.))
                    .child(self.button(
                        cx,
                        "pick-shown",
                        ButtonKind::Quiet,
                        "Select shown",
                        |s, _, _| {
                            s.select_shown_downloads();
                        },
                    ))
                    .child(key_hint("Ctrl+A", t)),
            )
            .child(
                self.button(
                    cx,
                    "pick-matches",
                    ButtonKind::Quiet,
                    self.tr(if self.transfers.listing.matching == 1 {
                        "Select 1 match"
                    } else {
                        "Select all {n} matches"
                    })
                    .replace("{n}", &grouped(self.transfers.listing.matching)),
                    |s, _, _| s.select_all_matches(),
                ),
            );
        for (id, name, action) in [
            ("bulk-start", "Start", Resume),
            ("bulk-pause", "Pause", Pause),
            ("bulk-first", "First in line", TogglePriority),
            ("bulk-retry", "Try again", Retry),
            ("bulk-cancel", "Cancel", Cancel),
        ] {
            bar = bar.child(
                self.button(cx, id, ButtonKind::Quiet, name, move |s, _, _| {
                    let urls = s.chosen_ids();
                    let urls: Vec<String> = s
                        .lib
                        .transfers
                        .iter()
                        .filter(|j| {
                            urls.contains(&j.gallery.url)
                                && !(action == TogglePriority && j.priority)
                        })
                        .map(|j| j.gallery.url.clone())
                        .collect();
                    if !urls.is_empty() {
                        s.request_transfer(&urls, action);
                    }
                }),
            );
        }
        let names: Vec<String> = std::iter::once(String::new())
            .chain(self.ordered_groups())
            .collect();
        let moves = names
            .iter()
            .map(|n| (format!("move-selected-{n}"), self.group_name(n)))
            .collect();
        bar.child(self.pick(
            cx,
            "move-selected",
            "Move to group",
            moves,
            usize::MAX,
            move |s, i, _, _| s.move_selection(&names[i]),
        ))
        .child(self.button(
            cx,
            "redo-picked",
            ButtonKind::Quiet,
            "Load again",
            |s, _, _| {
                let ids = s.chosen_ids();
                s.transfers.confirm = Some(Confirmation::Redo(ids, None));
            },
        ))
        .child(self.button(
            cx,
            "dismiss-picked",
            ButtonKind::Quiet,
            "Remove, keep files",
            |s, _, _| {
                let ids = s.chosen_ids();
                s.transfers.confirm = Some(Confirmation::Remove(ids));
            },
        ))
        .child(self.button(
            cx,
            "delete-picked",
            ButtonKind::Danger,
            "Delete with files",
            |s, _, _| {
                let ids = s.chosen_ids();
                s.review_removal(&ids, true);
            },
        ))
        .child(div().flex_1())
        .child(
            row()
                .gap(px(8.))
                .child(self.button(
                    cx,
                    "clear-selected",
                    ButtonKind::Quiet,
                    "Done",
                    |s, _, _| s.transfers.selection_mut().clear(),
                ))
                .child(key_hint("Esc", t)),
        )
    }
    fn overlay(&self, cx: &Context<Self>) -> Option<Div> {
        let body = self.confirm_download(self.transfers.confirm.as_ref()?, cx);
        Some(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    self.popover(
                        Some(560.),
                        div()
                            .id("download-review")
                            .max_h(px((self.viewport.1 - frame::BAR - 40.).max(160.)))
                            .overflow_y_scroll()
                            .child(body.p(px(24.))),
                    ),
                ),
        )
    }
    pub(in crate::ui) fn render_downloads(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if std::mem::take(&mut self.transfers.reset_search) {
            self.query.text.clear();
            self.input.update(cx, |input, cx| input.set("", w, cx));
        }
        let archives = self.transfers.tab == DownloadTab::Archives;
        let screen = column().relative().size_full().min_h_0().px(px(self.pad()));
        if archives {
            return screen
                .child(self.archive_screen(cx))
                .children(self.overlay(cx))
                .into_any_element();
        }
        self.refresh_listing();
        let t = self.theme();
        let local = self.transfers.tab == DownloadTab::Local;
        let mut end = vec![];
        if local {
            end.push(self.button(
                cx,
                "downloads-back",
                ButtonKind::Quiet,
                "Back to downloads",
                |s, _, _| s.transfers.change_tab(DownloadTab::Galleries),
            ));
        } else {
            end.push(self.button(
                cx,
                "pause-all",
                ButtonKind::Quiet,
                "Pause all",
                |s, _, _| s.apply_to_all(Pause),
            ));
            end.push(self.button(
                cx,
                "clear-finished",
                ButtonKind::Quiet,
                "Clear finished",
                |s, _, _| s.clear_finished(),
            ));
            end.push(self.button(
                cx,
                "open-archives",
                ButtonKind::Quiet,
                "Archives and torrents",
                |s, _, _| s.transfers.change_tab(DownloadTab::Archives),
            ));
            end.push(self.button(
                cx,
                "open-import",
                ButtonKind::Quiet,
                "Import folders",
                |s, _, c| s.navigate(IMPORT, c),
            ));
        }
        let query = self.query_line(cx, vec![], self.input.clone(), end);
        let mut screen = screen
            .when(self.viewport.1 >= 620. && self.active.is_none(), |d| {
                d.child(heading("Downloads", 40.).mt(px(18.)).mb(px(8.)))
            })
            .child(query);
        if self.active.is_some() {
            return screen
                .child(self.book_band(w, cx))
                .children(self.overlay(cx))
                .into_any_element();
        }
        if !local {
            screen = screen.child(self.state_facets(cx));
        }
        let status = self
            .transfers
            .operation
            .map(|o| self.tr(o.label()).to_owned())
            .unwrap_or_else(|| self.translated(&self.transfers.notice));
        screen = screen.child(
            meta(status, t)
                .w_full()
                .min_h(px(27.))
                .flex_none()
                .py(px(4.))
                .truncate(),
        );
        if let Some(importing) = self.import_row(cx) {
            // Transfers must remain reachable even at minimum height during import.
            screen = screen.child(
                div()
                    .id("processing-queues")
                    .w_full()
                    .flex_none()
                    .max_h(px((self.viewport.1 - 320.).clamp(80., 360.)))
                    .overflow_y_scroll()
                    .child(importing),
            );
        }
        screen = if self.transfers.listing.items.is_empty() {
            let narrowed = self.transfers.group.is_some() || !self.query.text.is_empty();
            screen.child(
                meta(
                    if narrowed {
                        "No matches. Clear search or choose All groups."
                    } else if local {
                        "No local books here. Add folders or archives from Settings."
                    } else {
                        match self.transfers.phase {
                            Some(Phase::Finished) => "No completed downloads",
                            Some(Phase::Failed) => "No failed downloads",
                            Some(_) => "No queued downloads",
                            None => {
                                "No gallery downloads. Choose Download on a gallery to save a ZIP."
                            }
                        }
                    },
                    t,
                )
                .py(px(18.)),
            )
        } else {
            screen.child(
                list(
                    self.transfers.rows.clone(),
                    cx.processor(|s, index, _, cx| s.download_item(index, cx)),
                )
                .flex_1()
                .min_h_0()
                .w_full(),
            )
        };
        if !self.transfers.selection().is_empty() {
            screen = screen.child(
                self.popover(
                    None,
                    div()
                        .id("download-selection")
                        .max_h(px((self.viewport.1 * 0.28).max(80.)))
                        .overflow_y_scroll()
                        .child(self.selection_bar(cx)),
                )
                .w_full()
                .mb(px(24.)),
            );
        }
        if self.layer_open(OPTIONS) {
            screen = screen.child(deferred(
                div()
                    .absolute()
                    .right(px(self.pad()))
                    .top(px(104.))
                    .child(self.download_options(cx)),
            ));
        }
        screen.children(self.overlay(cx)).into_any_element()
    }
    pub(in crate::ui) fn job_actions(&self, url: &str, cx: &Context<Self>) -> AnyElement {
        let t = self.theme();
        let mut panel = column().w_full().gap(px(8.));
        if let Some(confirm) = &self.transfers.confirm
            && self.confirm_includes(url)
        {
            return panel
                .child(self.confirm_download(confirm, cx))
                .into_any_element();
        }
        let Some(job) = self.lib.transfers.iter().find(|j| j.gallery.url == url) else {
            if self.tab == 3
                && let Some(book) = self.lib.entries.iter().find(|g| g.url == url)
            {
                panel = panel.child(self.job_menu(book, None, cx));
            }
            return panel.into_any_element();
        };
        let g = &job.gallery;
        let (state, note, ink) = self.job_note(job);
        let quality = if job.plan.original {
            "Original"
        } else {
            "Resampled"
        };
        let format = if job.png {
            "WebP → PNG"
        } else {
            "Original formats"
        };
        panel = panel
            .child(
                row()
                    .w_full()
                    .min_h(px(19.))
                    .justify_between()
                    .gap(px(12.))
                    .child(
                        meta(state, t)
                            .max_w(relative(0.5))
                            .flex_none()
                            .truncate()
                            .text_color(rgb(ink)),
                    )
                    .child(meta(note, t).flex_1().min_w_0().text_right().truncate()),
            )
            .child(meter(job.done, g.pages, t))
            .child(meta(
                format!(
                    "{} · {} · {} · {} s",
                    g.site.host(),
                    self.tr(quality),
                    self.tr(format),
                    job.plan.timeout
                ),
                t,
            ));
        let mut controls = row().w_full().min_h(px(40.)).gap(px(18.));
        for (show, action, label) in [
            (matches!(job.state, Active | Queued), Pause, "Pause"),
            (job.state == Paused, Resume, "Go on"),
            (
                matches!(job.state, Failed(_) | Cancelled),
                Retry,
                "Try again",
            ),
            (
                matches!(job.state, Queued | Active | Paused),
                Cancel,
                "Cancel",
            ),
        ] {
            if show {
                let id = url.to_owned();
                controls = controls.child(self.button(
                    cx,
                    format!("book-task-{action:?}-{url}"),
                    ButtonKind::Quiet,
                    label,
                    move |s, _, _| s.request_transfer(std::slice::from_ref(&id), action),
                ));
            }
        }
        panel = panel.child(controls);
        if matches!(job.state, Queued | Paused) {
            let id = url.to_owned();
            let priority = self.switch(
                cx,
                format!("task-TogglePriority-{url}"),
                "High priority",
                job.priority,
                move |s, _, _| s.request_transfer(std::slice::from_ref(&id), TogglePriority),
            );
            panel = panel.child(setting_row("High priority", "", priority, t));
        }
        if !self.lib.transfer_options.groups.is_empty() {
            let names: Vec<String> = std::iter::once(String::new())
                .chain(self.ordered_groups())
                .collect();
            let options = names
                .iter()
                .map(|n| (format!("job-group-{n}"), self.group_name(n)))
                .collect();
            let chosen = names
                .iter()
                .position(|n| *n == job.group)
                .unwrap_or_default();
            let id = url.to_owned();
            let group = self.pick(
                cx,
                "job-group",
                "Group",
                options,
                chosen,
                move |s, i, _, _| {
                    if s.can_modify_downloads()
                        && s.lib.move_downloads(std::slice::from_ref(&id), &names[i])
                    {
                        s.save();
                        s.persist_downloads();
                    }
                },
            );
            panel = panel.child(setting_row("Group", "", group, t));
        }
        panel
            .child(self.job_menu(g, Some(job), cx))
            .into_any_element()
    }
    fn job_menu(&self, g: &Gallery, job: Option<&TransferRecord>, cx: &Context<Self>) -> Div {
        let t = self.theme();
        let mut pane = column().gap(px(8.));
        let mut menu = row().flex_wrap().gap(px(18.));
        let id = g.url.clone();
        for (step, icon, label) in [
            (-1, Icon::Up, "Move earlier"),
            (1, Icon::Down, "Move later"),
        ] {
            let url = id.clone();
            menu = menu.child(self.icon_button(
                cx,
                format!("order-{step}-{url}"),
                icon,
                label,
                move |s, _, _| s.move_download_row(&url, false, step),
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
            return pane.child(menu).child(meta(
                "Previous version in use. Finish or remove the update first.",
                t,
            ));
        }
        if let Some(job) = job {
            if matches!(job.state, Paused | Queued | Failed(_) | Cancelled) {
                let mut timeouts: Vec<u64> = vec![5, 10, 15, 30, 60, 120];
                let current = job.plan.timeout;
                if let Err(at) = timeouts.binary_search(&current) {
                    timeouts.insert(at, current);
                }
                let chosen = timeouts.binary_search(&current).unwrap_or_default();
                let url = id.clone();
                let timeout = self.pick(
                    cx,
                    format!("timeout-{url}"),
                    "Page timeout",
                    timeouts
                        .iter()
                        .map(|v| (format!("timeout-{url}-{v}"), format!("{v} s")))
                        .collect(),
                    chosen,
                    move |s, i, _, _| {
                        if !s.can_modify_downloads() {
                            return;
                        }
                        if let Some(j) = s.lib.transfers.iter_mut().find(|j| j.gallery.url == url) {
                            j.plan.timeout = timeouts[i];
                            s.save();
                        }
                    },
                );
                pane = pane.child(setting_row("Page timeout", "", timeout, t));
                if job.can_choose_quality() {
                    let url = id.clone();
                    let quality = self.choices(
                        cx,
                        "job-quality",
                        &["Smaller", "Original"],
                        usize::from(job.plan.original),
                        move |s, i, _, _| {
                            if s.can_modify_downloads() && s.lib.choose_quality(&url, i == 1) {
                                s.save();
                            }
                        },
                    );
                    pane = pane.child(setting_row("Pictures", "", quality, t));
                }
            }
            if job.state == Completed && job.plan.published_ticket.is_none() {
                pane = pane.child(meta("This ZIP has no download ID. You can read it or remove the task without changing the file.", t));
            } else if job.state == Completed {
                let url = id.clone();
                menu = menu.child(self.button(
                    cx,
                    format!("redo-{url}"),
                    ButtonKind::Quiet,
                    "Load again",
                    move |s, _, _| {
                        s.transfers.confirm = Some(Confirmation::Redo(vec![url.clone()], None))
                    },
                ));
                if g.site == Site::Ex {
                    let book = g.clone();
                    menu = menu.child(self.button(
                        cx,
                        format!("version-{id}"),
                        ButtonKind::Quiet,
                        "Check for update",
                        move |s, _, _| s.check_download_version(book.clone()),
                    ));
                }
                let total = g.pages.max(1);
                let current = self.transfers.repair_page.clamp(1, total);
                let url = id.clone();
                let page = self.sized_stepper(
                    cx,
                    format!("repair-page-{url}"),
                    format!("{current} / {total}"),
                    128.,
                    move |s, delta, w, _| {
                        let step = if w.modifiers().shift { 10 } else { 1 };
                        s.transfers.repair_page = s
                            .transfers
                            .repair_page
                            .saturating_add_signed(delta as isize * step)
                            .clamp(1, total);
                    },
                );
                pane = pane.child(setting_row("Page", "", page, t));
                menu = menu.child(self.button(
                    cx,
                    format!("repair-{url}"),
                    ButtonKind::Quiet,
                    "Re-fetch page",
                    move |s, _, _| {
                        let page = s.transfers.repair_page.clamp(1, total);
                        s.transfers.confirm =
                            Some(Confirmation::Redo(vec![url.clone()], Some(page)));
                    },
                ));
            }
            if job.state.pending() {
                return pane.child(menu);
            }
        }
        let keep = id.clone();
        menu = menu.child(self.button(
            cx,
            format!("remove-{keep}"),
            ButtonKind::Quiet,
            "Remove, keep files",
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
                "Delete with files",
                move |s, _, _| s.review_removal(std::slice::from_ref(&id), true),
            ));
        }
        pane.child(menu)
    }
}
