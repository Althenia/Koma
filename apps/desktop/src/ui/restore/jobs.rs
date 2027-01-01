//! The AI tab: local enhancement jobs, setup and ways to choose books.

use super::*;
use engine::SetupView;
use koma_desktop::restore::pipeline::{Batch, BatchState};

const BOOK_ROW: f32 = 84.;

impl Desk {
    fn batch_line(&self, b: &Batch) -> String {
        let steps = if b.recipe.detect.is_none() && b.recipe.uses_diffusion_cream() {
            self.tr("DiffusionCreamPy · Animagine XL 4.0 Opt")
                .to_owned()
        } else {
            steps_text(self, &b.recipe)
        };
        let count = self
            .tr("{done} of {total} pages")
            .replace("{done}", &b.finished.to_string())
            .replace("{total}", &b.total.to_string());
        let mut line = match b.state {
            BatchState::Running => match b.current {
                Some((page, _)) => format!(
                    "{count} · {steps} · {}",
                    self.tr("page {n}").replace("{n}", &page.to_string())
                ),
                None => format!("{count} · {steps}"),
            },
            BatchState::Queued
                if !self
                    .restore
                    .engine
                    .snapshot
                    .ready_for(&plan::features(&b.recipe)) =>
            {
                format!("{} · {count} · {steps}", self.tr("Waiting for setup"))
            }
            BatchState::Queued => format!("{} · {count} · {steps}", self.tr("Waiting")),
            BatchState::Paused => format!("{} · {count} · {steps}", self.tr("Paused")),
            BatchState::Failed(failure) => self.tr(failure_text(failure)).to_owned(),
            BatchState::Done => format!("{} · {count} · {steps}", self.tr("Done")),
            BatchState::Cancelled => format!(
                "{} · {count} · {steps}",
                self.tr("Stopped. Finished pages are kept.")
            ),
        };
        if matches!(b.state, BatchState::Done | BatchState::Cancelled) {
            if b.skipped > 0 && b.review_page.is_none() {
                line.push_str(" · ");
                line.push_str(
                    &self
                        .tr(if b.skipped == 1 {
                            "1 page had nothing to change"
                        } else {
                            "{n} pages had nothing to change"
                        })
                        .replace("{n}", &b.skipped.to_string()),
                );
            }
            if b.failed > 0 {
                line.push_str(" · ");
                line.push_str(
                    &self
                        .tr(if b.failed == 1 {
                            "1 page failed"
                        } else {
                            "{n} pages failed"
                        })
                        .replace("{n}", &b.failed.to_string()),
                );
            }
        }
        line
    }

    fn batch_title(&self, b: &Batch) -> String {
        self.lib
            .entries
            .iter()
            .find(|g| g.url == b.book)
            .map_or_else(
                || self.tr("A removed book").to_owned(),
                |g| self.ai_book_title(g),
            )
    }

    fn batch_row(&self, b: &Batch, cx: &Context<Self>) -> AnyElement {
        let t = self.theme();
        let id = b.id;
        let color = match b.state {
            BatchState::Failed(_) => t.coral,
            BatchState::Running => t.ink,
            _ => t.second,
        };
        let settled = matches!(
            b.state,
            BatchState::Done | BatchState::Cancelled | BatchState::Failed(_)
        );
        let mut actions = row()
            .flex_wrap()
            .gap_x(px(20.))
            .gap_y(px(4.))
            .max_w_full()
            .justify_end();
        if b.state == BatchState::Done
            && let Some(book) = self.lib.entries.iter().find(|g| g.url == b.book).cloned()
        {
            actions = actions.child(self.action(
                cx,
                format!("ai-read-{id}"),
                ButtonKind::Secondary,
                Icon::Read,
                "Read",
                move |s, w, c| {
                    let page = s.lib.progress.get(&book.url).copied().unwrap_or(1);
                    s.open_reader(book.clone(), page, w, c);
                },
            ));
        }
        match b.state {
            BatchState::Running | BatchState::Queued => {
                actions = actions.child(self.action(
                    cx,
                    format!("enhance-pause-{id}"),
                    ButtonKind::Quiet,
                    Icon::Pause,
                    "Pause",
                    move |s, _, _| s.restore.engine.send(Request::PauseBatch(id)),
                ))
            }
            BatchState::Paused => {
                actions = actions.child(self.action(
                    cx,
                    format!("enhance-resume-{id}"),
                    ButtonKind::Quiet,
                    Icon::Play,
                    "Resume",
                    move |s, _, _| s.restore.engine.send(Request::ResumeBatch(id)),
                ))
            }
            _ => {}
        }
        if b.failed > 0 && settled {
            actions = actions.child(self.button(
                cx,
                format!("enhance-retry-{id}"),
                ButtonKind::Secondary,
                "Retry failed",
                move |s, _, _| s.restore.engine.send(Request::RetryFailed(id)),
            ));
        }
        if let Some(page) = b.review_page {
            let book = b.book.clone();
            actions = actions.child(self.button(
                cx,
                if b.compare_page.is_some() {
                    format!("enhance-review-{id}")
                } else {
                    format!("enhance-compare-{id}")
                },
                ButtonKind::Quiet,
                "Review",
                move |s, w, cx| s.compare_book(&book, page, w, cx),
            ));
        }
        if let Some(page) = b.compare_page {
            let book = b.book.clone();
            actions = actions.child(self.button(
                cx,
                format!("enhance-compare-{id}"),
                ButtonKind::Quiet,
                "Compare",
                move |s, w, cx| s.compare_book(&book, page, w, cx),
            ));
        }
        if b.state == BatchState::Done
            && b.recipe.uses_diffusion_cream()
            && b.recipe.detect.is_some()
            && b.unused > 0
        {
            let label = self
                .tr(if b.unused == 1 {
                    "Use 1 preview"
                } else {
                    "Use {n} previews"
                })
                .replace("{n}", &b.unused.to_string());
            if self.restore.applying == Some(id) {
                actions = actions.child(meta("Applying previews…", t));
            } else if self.restore.applying.is_none() {
                actions = actions.child(self.button(
                    cx,
                    format!("enhance-use-{id}"),
                    ButtonKind::Accent,
                    label,
                    move |s, _, cx| s.use_previews(id, cx),
                ));
            }
        }
        if !settled {
            actions = actions.child(self.icon_button(
                cx,
                format!("enhance-cancel-{id}"),
                Icon::Close,
                "Stop",
                move |s, _, _| s.restore.engine.send(Request::CancelBatch(id)),
            ));
        }
        let progress = b.current.map_or(0., |(_, p)| p);
        let done = (b.finished as f32 + progress) / b.total.max(1) as f32;
        let mut status = self.batch_line(b);
        if !settled {
            status.push_str(&format!(" · {:.0}%", done * 100.));
        }
        column()
            .w_full()
            .flex_none()
            .py(px(10.))
            .border_b_1()
            .border_color(rgb(t.rule))
            .child(
                row()
                    .w_full()
                    .flex_wrap()
                    .justify_between()
                    .gap_x(px(20.))
                    .gap_y(px(4.))
                    .children(
                        self.lib
                            .entries
                            .iter()
                            .find(|g| g.url == b.book)
                            .map(|book| self.cover(book, 44., 66.)),
                    )
                    .child(
                        column()
                            .flex_1()
                            .min_w(px(280.))
                            .child(title(self.batch_title(b)).truncate().whitespace_nowrap())
                            .child(
                                div()
                                    .id(format!("enhance-status-{id}"))
                                    .accessibility_id(format!("enhance-status-{id}"))
                                    .role(Role::Status)
                                    .aria_label(status.clone())
                                    .w_full()
                                    .min_w_0()
                                    .text_color(rgb(color))
                                    .child(status.clone()),
                            ),
                    )
                    .child(actions),
            )
            .child(if !settled {
                div()
                    .id(format!("enhance-progress-{id}"))
                    .accessibility_id(format!("enhance-progress-{id}"))
                    .role(Role::ProgressIndicator)
                    .aria_label(status)
                    .aria_numeric_value((f64::from(done) * 100.).round())
                    .w_full()
                    .mt(px(6.))
                    .child(meter((done * 1000.) as usize, 1000, t))
                    .into_any_element()
            } else {
                div().w_full().mt(px(6.)).h(px(3.)).into_any_element()
            })
            .into_any_element()
    }

    fn ai_setup(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let t = self.theme();
        let snap = &self.restore.engine.snapshot;
        // Stopping setup leaves its batches queued, even if other models are ready.
        let mut needed = Vec::new();
        for batch in &snap.batches {
            if batch.state == BatchState::Queued {
                for feature in plan::features(&batch.recipe) {
                    if !snap.features.contains(&feature) && !needed.contains(&feature) {
                        needed.push(feature);
                    }
                }
            }
        }
        let restart = matches!(snap.setup, SetupView::Ready | SetupView::NotInstalled);
        let (text, ink) = match &snap.setup {
            SetupView::Working(_) => (self.tr("Setting up enhancement").to_owned(), t.second),
            SetupView::Paused(_) => (self.tr("Setup paused").to_owned(), t.amber),
            SetupView::Failed(fault) => (self.fault_text(fault), t.amber),
            _ if needed.is_empty() => return None,
            _ => (self.tr("Waiting for setup").to_owned(), t.amber),
        };
        Some(
            row()
                .w_full()
                .flex_none()
                .py(px(8.))
                .gap(px(16.))
                .border_b_1()
                .border_color(rgb(t.rule))
                .child(Icon::Info.draw(18., ink))
                .child(div().flex_1().min_w_0().text_color(rgb(ink)).child(text))
                .child(self.button(
                    cx,
                    "enhance-setup",
                    ButtonKind::Secondary,
                    if restart { "Set up now" } else { "Show setup" },
                    move |s, _, _| {
                        if restart {
                            s.restore.wanted = needed.clone();
                            s.restore.engine.send(Request::Provision(needed.clone()));
                        } else if s.restore.wanted.is_empty() {
                            s.restore.wanted = needed.clone();
                        }
                        s.restore.setup_open = true;
                    },
                ))
                .into_any_element(),
        )
    }

    pub(super) fn ai_book_title(&self, book: &Gallery) -> String {
        if self.lib.hide_titles {
            book.artist().unwrap_or(book.site.name()).to_owned()
        } else {
            self.book_title(book)
        }
    }

    fn ai_book_row(&self, index: usize, cx: &Context<Self>) -> AnyElement {
        let t = self.theme();
        let book = self.lib.entries[index].clone();
        let name = self.ai_book_title(&book);
        let pages = if book.pages == 1 {
            self.tr("1 page").to_owned()
        } else {
            self.tr("{n} pages").replace("{n}", &book.pages.to_string())
        };
        row()
            .id(("ai-book", index))
            .role(Role::ListItem)
            .aria_label(format!("{name} · {pages}"))
            .w_full()
            .h(px(BOOK_ROW))
            .gap(px(16.))
            .border_b_1()
            .border_color(rgb(t.rule))
            .child(self.cover(&book, 44., 66.))
            .child(
                column()
                    .flex_1()
                    .gap(px(4.))
                    .child(title(name).truncate().whitespace_nowrap())
                    .child(meta(pages, t)),
            )
            .child(self.action(
                cx,
                format!("ai-decensor-{index}"),
                ButtonKind::Secondary,
                Icon::Spark,
                "Decen book",
                move |s, w, cx| s.decensor_book(&book, w, cx),
            ))
            .into_any_element()
    }

    pub(in crate::ui) fn render_ai(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.restore.engine.wake();
        let t = self.theme();
        let mut screen = column()
            .id("ai-jobs")
            .size_full()
            .overflow_y_scroll()
            .px(px(self.pad()))
            .pb(px(24.));
        if self.active.is_some() {
            return screen.child(self.book_band(w, cx)).into_any_element();
        }
        let snap = &self.restore.engine.snapshot;
        let books = self.lib.shelf(
            LibraryView::Library,
            &Query::default(),
            &Narrow {
                state: ReadState::Downloaded,
                ..Default::default()
            },
            SortOrder::Opened,
            &|g| on_device(self, g),
        );
        let empty = books.is_empty() && snap.batches.is_empty();
        let library = self.action(
            cx,
            "ai-library",
            if empty {
                ButtonKind::Primary
            } else {
                ButtonKind::Quiet
            },
            Icon::Read,
            "Open the library",
            |s, w, cx| s.go(Place::Library.tab(), w, cx),
        );
        let import = self.button(
            cx,
            "ai-import",
            ButtonKind::Secondary,
            "Import folders",
            |s, w, cx| s.go(shell::IMPORT, w, cx),
        );
        let settings = self.button(
            cx,
            "ai-settings",
            ButtonKind::Secondary,
            "Enhancement settings",
            |s, w, cx| {
                s.go(Place::Settings.tab(), w, cx);
                s.settings.select(settings::Section::Enhancement, w, cx);
            },
        );
        let storage = self.tr("{used} of enhancement storage").replace(
            "{used}",
            &self.bytes(snap.disk.accepted + snap.disk.previews),
        );
        let selected = self.restore.section;
        let count = snap
            .batches
            .iter()
            .filter(|b| b.state == BatchState::Done)
            .count();
        let tabs = [
            (AiSection::Books, "ai-shelf", "Books", books.len()),
            (
                AiSection::Processing,
                "ai-processing",
                "Processing",
                snap.batches.len() - count,
            ),
            (AiSection::Completed, "ai-completed", "Completed", count),
        ];
        let header = row()
            .flex_none()
            .w_full()
            .py(px(18.))
            .gap(px(16.))
            .child(
                column()
                    .min_w_0()
                    .flex_1()
                    .gap(px(6.))
                    .child(heading("AI", 40.))
                    .child(meta(format!("{} · {storage}", self.device_line()), t))
                    .when(
                        !books.is_empty() && !snap.features.contains(&Feature::DiffusionCream),
                        |d| {
                            d.child(meta(
                                "First use downloads 9.45 GB of models plus any missing tools.",
                                t,
                            ))
                        },
                    ),
            )
            .child(settings);
        screen = screen
            .child(header)
            .child(
                row()
                    .flex_none()
                    .gap(px(20.))
                    .border_b_1()
                    .border_color(rgb(t.rule))
                    .children(tabs.into_iter().map(|(section, id, label, count)| {
                        self.section_link(cx, id, label, count, selected == section, move |s| {
                            s.restore.section = section
                        })
                    })),
            )
            .children(self.ai_setup(cx));
        if selected != AiSection::Books {
            let showing_done = selected == AiSection::Completed;
            let mut batches = snap
                .batches
                .iter()
                .filter(|b| (b.state == BatchState::Done) == showing_done)
                .peekable();
            if batches.peek().is_none() {
                screen = screen.child(
                    column()
                        .py(px(32.))
                        .gap(px(16.))
                        .items_center()
                        .child(heading(
                            if showing_done {
                                "No completed jobs"
                            } else {
                                "Nothing processing"
                            },
                            24.,
                        ))
                        .child(self.button(
                            cx,
                            "ai-choose-book",
                            ButtonKind::Secondary,
                            "Books",
                            |s, _, _| s.restore.section = AiSection::Books,
                        )),
                );
            } else {
                screen = screen.children(batches.map(|b| self.batch_row(b, cx)));
            }
            return screen.into_any_element();
        }
        if empty {
            screen = screen.child(self.message(
                cx,
                "Books on this computer",
                "Download a book or import a folder to get started.",
                None,
                vec![library, import],
            ));
        } else {
            screen = screen.child(
                row()
                    .flex_none()
                    .w_full()
                    .flex_wrap()
                    .gap_x(px(20.))
                    .py(px(12.))
                    .child(
                        heading("Books on this computer", 18.)
                            .flex_1()
                            .min_w(px(180.)),
                    )
                    .child(library)
                    .child(import),
            );
            if !books.is_empty() {
                let count = books.len();
                let height = (self.viewport.1 - 280.).max(BOOK_ROW * 2.);
                screen = screen.child(
                    uniform_list(
                        "ai-books",
                        count,
                        cx.processor(move |s, range: std::ops::Range<usize>, _, cx| {
                            range
                                .map(|i| s.ai_book_row(books[i], cx))
                                .collect::<Vec<_>>()
                        }),
                    )
                    .w_full()
                    .flex_none()
                    .h(px(height.min(count as f32 * BOOK_ROW))),
                );
            }
            screen = screen.child(
                meta("Stays on this device. Pages are never uploaded.", t)
                    .flex_none()
                    .mt(px(12.)),
            );
        }
        screen.into_any_element()
    }
}
