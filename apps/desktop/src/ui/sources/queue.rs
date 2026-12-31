use super::*;
use koma_desktop::magnet::copy_magnet;
use koma_desktop::pictures::size_text;
use net::usage::{Report, Section};
use std::time::{Duration, Instant};

const BOT: &str = "archive-bot";
const FRESH: Duration = Duration::from_secs(300);

struct ArchiveLine {
    id: Option<u64>,
    book: Gallery,
    source: &'static str,
    state: Option<JobState>,
    note: String,
    link: Option<String>,
    ask: Option<Ask>,
    unanswered: bool,
    received: u64,
    total: Option<u64>,
    saved: Option<Gallery>,
}

fn source_line(offer: &str) -> &'static str {
    match offer {
        "Original archive" => "Site archive, original",
        "Resampled archive" => "Site archive, smaller",
        "Torrent" => "Torrent",
        _ => "Site archive",
    }
}

impl Desk {
    fn archive_lines(&self) -> Vec<ArchiveLine> {
        let wanted = self.query.text.trim().to_lowercase();
        let in_library = |book: Option<&Gallery>| {
            book.and_then(|b| self.lib.entries.iter().find(|g| g.url == b.url))
                .cloned()
        };
        let mut lines: Vec<ArchiveLine> = self
            .sources
            .queue
            .entries()
            .iter()
            .map(|e| ArchiveLine {
                id: Some(e.id),
                book: e.book.clone(),
                source: if e.link.is_some() {
                    "Torrent"
                } else {
                    source_line(&e.offer)
                },
                state: Some(e.state),
                note: e.message.clone(),
                link: e.link.clone(),
                ask: e.ask().cloned(),
                unanswered: e.unanswered(),
                received: e.received,
                total: e.total,
                saved: in_library(e.saved.as_ref().or(e.pages.as_ref())),
            })
            .collect();
        let queued: HashSet<String> = lines
            .iter()
            .flat_map(|l| l.saved.iter().map(|g| g.url.clone()))
            .collect();
        lines.extend(
            self.lib
                .transfer_options
                .archives
                .iter()
                .filter(|a| !queued.contains(&a.book.url))
                .map(|a| ArchiveLine {
                    id: None,
                    book: a.book.clone(),
                    source: "Site archive",
                    state: None,
                    note: String::new(),
                    link: None,
                    ask: None,
                    unanswered: false,
                    received: 0,
                    total: None,
                    saved: Some(a.book.clone()),
                }),
        );
        lines.retain(|l| l.book.title.to_lowercase().contains(&wanted));
        lines
    }
    fn archive_status(&mut self, line: &ArchiveLine) -> (String, String, u32) {
        use JobState::*;
        let t = self.theme();
        if line.link.is_some() {
            let note = self.translated(&line.note);
            return (self.tr("Torrent copied").to_owned(), note, t.second);
        }
        let plain = |s: &Self, state: &'static str, ink: u32| {
            (s.tr(state).to_owned(), s.translated(&line.note), ink)
        };
        match line.state {
            None | Some(Complete) => {
                let size = line.saved.as_ref().map(|g| (g.url.clone(), g.pages));
                let note = size.map(|(url, pages)| {
                    let pages = self.tr("{n} pages").replace("{n}", &pages.to_string());
                    match self.file_size(&url) {
                        Some(bytes) => format!("{pages}, {}", size_text(bytes)),
                        None => pages,
                    }
                });
                (
                    self.tr("Ready").to_owned(),
                    note.unwrap_or_else(|| self.translated(&line.note)),
                    t.accent,
                )
            }
            Some(Queued) => plain(self, "Waiting", t.second),
            Some(Running) if line.received == 0 => (
                self.tr("Site is packing it").to_owned(),
                self.tr("Usually takes a minute").to_owned(),
                t.amber,
            ),
            Some(Running) => match line.total.filter(|total| *total > 0) {
                Some(total) => (
                    self.tr("Downloading {n}%")
                        .replace("{n}", &(line.received * 100 / total).to_string()),
                    self.tr("{done} of {total}")
                        .replace("{done}", &size_text(line.received))
                        .replace("{total}", &size_text(total)),
                    t.accent,
                ),
                None => (
                    self.tr("Downloading").to_owned(),
                    size_text(line.received),
                    t.accent,
                ),
            },
            Some(Paused) => plain(self, "Paused", t.amber),
            Some(Pausing) => plain(self, "Pausing", t.amber),
            Some(Resetting | Canceling) => plain(self, "Cancelling", t.amber),
            Some(Failed) => plain(self, "Failed", t.coral),
            Some(Review) => {
                let note = match &line.ask {
                    Some(Ask::Pay(price)) => self
                        .tr("The link ran out. A new one costs {price}.")
                        .replace("{price}", price),
                    Some(Ask::GoOn) => self
                        .tr("Your archive session is still open. Nothing more to pay.")
                        .to_owned(),
                    Some(Ask::NewLink) => {
                        self.tr("The link ran out. Ask for a new one.").to_owned()
                    }
                    None if line.unanswered && !self.sources.quoting => self.translated(&line.note),
                    None => self.tr("Checking the price…").to_owned(),
                };
                (self.tr("Needs your yes").to_owned(), note, t.coral)
            }
        }
    }
    fn archive_button(
        &self,
        cx: &Context<Self>,
        id: String,
        label: impl koma_desktop::caption::Caption,
        f: impl Fn(&mut Desk, &mut Window, &mut Context<Desk>) + 'static,
    ) -> AnyElement {
        self.button(cx, id, ButtonKind::Quiet, label, f)
    }
    fn archive_line(&mut self, line: &ArchiveLine, cx: &Context<Self>) -> Div {
        use JobState::*;
        let status = self.archive_status(line);
        let mut actions = row().flex_none().justify_end().gap(px(14.)).w(px(240.));
        let key = line
            .id
            .map_or_else(|| line.book.url.clone(), |id| id.to_string());
        if let Some(saved) = line.saved.as_ref().filter(|_| line.link.is_none()) {
            let book = saved.clone();
            actions = actions.child(self.archive_button(
                cx,
                format!("archive-read-{key}"),
                "Read",
                move |s, w, cx| s.open_reader(book.clone(), 1, w, cx),
            ));
            let packed = saved.url.ends_with(".zip") || saved.url.ends_with(".cbz");
            if saved.site == Site::Local && packed {
                let book = saved.clone();
                actions = actions.child(self.archive_button(
                    cx,
                    format!("archive-unpack-{key}"),
                    "Unpack to library",
                    move |s, _, cx| {
                        let shown = s.active.replace(book.clone());
                        s.start_source(Work::Extract(book.clone()), cx);
                        s.active = shown;
                    },
                ));
            }
        }
        if let Some(link) = line.link.clone() {
            actions = actions.child(self.archive_button(
                cx,
                format!("archive-copy-{key}"),
                "Copy again",
                move |s, _, cx| {
                    s.status =
                        copy_magnet(&link, |text| copy_text(text, cx), CLIPBOARD_BUSY).into();
                },
            ));
        }
        let Some(id) = line.id else {
            return self.archive_row(line, status, actions);
        };
        match line.state {
            Some(Queued | Running) => {
                actions = actions.child(self.archive_button(
                    cx,
                    format!("archive-pause-{id}"),
                    if line.received == 0 { "Stop" } else { "Pause" },
                    move |s, _, _| s.sources.queue.pause(Some(id)),
                ));
            }
            Some(Paused | Failed) => {
                let label = if line.state == Some(Failed) {
                    "Try again"
                } else {
                    "Go on"
                };
                actions = actions.child(self.archive_button(
                    cx,
                    format!("archive-resume-{id}"),
                    label,
                    move |s, _, cx| s.resume_archives(Some(id), cx),
                ));
            }
            Some(Review) => {
                if let Some(ask) = line.ask.clone() {
                    let label = match &ask {
                        Ask::Pay(price) => self.tr("Pay {price}").replace("{price}", price),
                        Ask::GoOn => self.tr("Go on").to_owned(),
                        Ask::NewLink => self.tr("Get a new link").to_owned(),
                    };
                    actions = actions.child(self.archive_button(
                        cx,
                        format!("archive-pay-{id}"),
                        label,
                        move |s, _, cx| s.pay_archive(id, &ask, cx),
                    ));
                } else if line.unanswered && !self.sources.quoting {
                    actions = actions.child(self.archive_button(
                        cx,
                        format!("archive-ask-{id}"),
                        "Try again",
                        move |s, _, _| s.sources.queue.ask_again(id),
                    ));
                }
            }
            _ => {}
        }
        if !matches!(line.state, Some(Canceling | Running)) {
            let label = if line.state == Some(Complete) {
                "Dismiss"
            } else {
                "Drop it"
            };
            actions = actions.child(self.archive_button(
                cx,
                format!("archive-stop-{id}"),
                label,
                move |s, _, cx| {
                    s.sources.queue.cancel(id);
                    s.sources.persist();
                    s.pump_archives(cx);
                },
            ));
        }
        self.archive_row(line, status, actions)
    }
    fn archive_row(
        &self,
        line: &ArchiveLine,
        (state, note, ink): (String, String, u32),
        actions: Div,
    ) -> Div {
        let t = self.theme();
        let narrow = self.available < 1120.;
        let compact = self.available < 800.;
        let state = div()
            .truncate()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(ink))
            .child(state);
        let item = row()
            .w_full()
            .h(px(98.))
            .gap(px(if narrow { 12. } else { 24. }))
            .border_b_1()
            .border_color(rgb(t.rule))
            .child(
                div()
                    .w(px(56.))
                    .h(px(84.))
                    .flex_none()
                    .when(!self.lib.hide_covers, |d| {
                        d.child(self.cover(&line.book, 56., 84.))
                    }),
            )
            .child(
                column()
                    .min_w_0()
                    .map(|d| {
                        if narrow {
                            d.flex_1()
                        } else {
                            d.w(px(330.)).flex_none()
                        }
                    })
                    .child(title(line.book.title.clone()).truncate())
                    .child(meta(self.tr(line.source), t).truncate()),
            );
        if compact {
            return item.child(
                column()
                    .w(px(252.))
                    .flex_none()
                    .items_end()
                    .child(state.w_full().text_right())
                    .child(meta(note, t).w_full().text_right().truncate())
                    .child(actions.h(px(40.))),
            );
        }
        let item = if narrow {
            item.child(
                column()
                    .w(px(200.))
                    .flex_none()
                    .child(state)
                    .child(meta(note, t).truncate()),
            )
        } else {
            item.child(state.w(px(220.)).flex_none())
                .child(meta(note, t).flex_1().min_w_0().truncate())
        };
        item.child(actions)
    }
    fn pay_archive(&mut self, id: u64, agreed: &Ask, cx: &mut Context<Self>) {
        if !self.archives_writable() || self.sources.unreadable {
            return;
        }
        let folder = self.downloads_dir();
        let tags = self.lib.transfer_options.tags_in_zip;
        let prefs = &mut self.sources.prefs;
        let paid = self.sources.queue.pay(id, agreed, &folder, tags, |kept| {
            prefs.pending = kept.to_vec();
            prefs.save()
        });
        match paid {
            Ok(true) => {
                self.sources.balance = None;
                if self.sources.persist() {
                    self.pump_archives(cx);
                } else {
                    self.sources.queue.pause(Some(id));
                }
            }
            Ok(false) => {}
            Err(error) => self.status = error.to_string(),
        }
    }
    fn load_archive_balance(&mut self, cx: &mut Context<Self>) {
        let fresh = self
            .sources
            .balance
            .as_ref()
            .is_some_and(|(at, _)| at.elapsed() < FRESH);
        if fresh || self.sources.balance_loading || self.settings.changing_account() {
            return;
        }
        self.sources.balance_loading = true;
        let account = self.sources.account;
        let job = cx.background_spawn(async move {
            match net::usage::load(Section::Exchange, false) {
                Ok(Report::Exchange(amounts)) => amounts.gp,
                _ => None,
            }
        });
        cx.spawn(async move |view, cx| {
            let gp = job.await;
            let _ = view.update(cx, |s, cx| {
                s.sources.balance_loading = false;
                if account == s.sources.account {
                    s.sources.balance = Some((Instant::now(), gp));
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn load_archive_quote(&mut self, cx: &mut Context<Self>) {
        if self.sources.quoting || self.settings.changing_account() {
            return;
        }
        let Some((id, book)) = self.sources.queue.next_quote() else {
            return;
        };
        self.sources.quoting = true;
        let account = self.sources.account;
        let job = cx.background_spawn(async move { provider::preview(&book, Source::Archives) });
        cx.spawn(async move |view, cx| {
            let listing = job.await;
            let _ = view.update(cx, |s, cx| {
                s.sources.quoting = false;
                if account == s.sources.account {
                    let original = s.lib.transfer_options.archive_original;
                    s.sources.queue.quoted(id, listing, original);
                } else {
                    s.sources.queue.ask_again(id);
                }
                cx.notify();
            });
        })
        .detach();
    }
    pub(in crate::ui) fn archive_screen(&mut self, cx: &mut Context<Self>) -> AnyElement {
        self.load_archive_balance(cx);
        self.load_archive_quote(cx);
        let t = self.theme();
        let back = self.button(
            cx,
            "archives-back",
            ButtonKind::Quiet,
            "Back to downloads",
            |s, _, _| s.close_archives(),
        );
        let pause = self.button(
            cx,
            "archives-pause",
            ButtonKind::Quiet,
            "Pause all",
            |s, _, _| s.sources.queue.pause(None),
        );
        let query = self.query_line(cx, vec![], self.input.clone(), vec![back, pause]);
        let jobs = self.stepper(
            cx,
            "archive-jobs",
            self.sources.limits()[0].to_string(),
            |s, delta, _, cx| s.step_archive_limit(true, delta, cx),
        );
        let bot = self.drop_word(
            cx,
            BOT,
            if self.sources.prefs.endpoint.is_empty() {
                "Off"
            } else {
                "On"
            },
            self.layer_open(BOT),
            |s, w, cx| {
                s.bot_settings(w, cx);
                s.toggle_layer(BOT, w, cx);
            },
        );
        let daily = self.button(
            cx,
            "archive-daily",
            ButtonKind::Quiet,
            "Daily check-in",
            |s, w, cx| {
                if s.sources.endpoint.is_none() {
                    s.bot_settings(w, cx);
                }
                if !s.layer_open(BOT) {
                    s.toggle_layer(BOT, w, cx);
                }
                s.bot_action(BotAction::CheckIn, cx);
            },
        );
        let balance = match &self.sources.balance {
            Some((_, Some(gp))) => {
                meta(format!("{} {gp} GP", self.tr("Balance")), t).into_any_element()
            }
            Some((_, None)) => row()
                .gap(px(14.))
                .child(meta("Balance unavailable", t).flex_1().min_w_0().truncate())
                .child(self.button(
                    cx,
                    "archive-balance",
                    ButtonKind::Quiet,
                    "Try again",
                    |s, _, _| s.sources.balance = None,
                ))
                .into_any_element(),
            None => meta("Balance…", t).into_any_element(),
        };
        let head = row()
            .w_full()
            .flex_none()
            .flex_wrap()
            .min_h(px(64.))
            .py(px(8.))
            .gap_x(px(26.))
            .gap_y(px(4.))
            .child(
                row()
                    .w(px(244.))
                    .flex_none()
                    .h(px(40.))
                    .truncate()
                    .child(balance),
            )
            .child(
                row()
                    .flex_none()
                    .whitespace_nowrap()
                    .gap(px(14.))
                    .child(meta("At the same time", t))
                    .child(jobs),
            )
            .child(
                row()
                    .flex_none()
                    .whitespace_nowrap()
                    .gap(px(14.))
                    .child(meta("Archive bot", t))
                    .child(bot),
            )
            .child(daily);
        let mut screen = column()
            .relative()
            .size_full()
            .min_h_0()
            .child(query)
            .child(head);
        if let Some(error) = &self.sources.storage_error {
            screen = screen.child(told(error.clone(), t).text_color(rgb(t.coral)));
        }
        let lines = self.archive_lines();
        if lines.is_empty() {
            screen = screen.child(meta(
                "No completed site archives. Open Site archives in gallery details.",
                t,
            ));
        }
        let count = lines.len();
        screen = screen.child(
            uniform_list(
                "archive-lines",
                count,
                cx.processor(|s, range: std::ops::Range<usize>, _, cx| {
                    let lines = s.archive_lines();
                    range
                        .filter_map(|i| lines.get(i))
                        .map(|line| s.archive_line(line, cx))
                        .collect::<Vec<_>>()
                }),
            )
            .flex_1()
            .min_h_0(),
        );
        if self.layer_open(BOT) {
            let body = column()
                .id("archive-bot-panel")
                .max_h(px((self.viewport.1 - frame::BAR - 136.).max(120.)))
                .overflow_y_scroll()
                .p(px(22.))
                .gap(px(8.))
                .child(self.bot_controls(cx))
                .child(
                    told(self.sources.preview.notice.clone(), t)
                        .w_full()
                        .min_h(px(19.)),
                );
            screen = screen.child(deferred(
                div()
                    .absolute()
                    .right(px(0.))
                    .top(px(120.))
                    .child(self.popover(Some(620.), body)),
            ));
        }
        screen.into_any_element()
    }
    fn close_archives(&mut self) {
        self.sources.endpoint = None;
        self.show_download_tab(DownloadTab::Galleries);
    }
}
