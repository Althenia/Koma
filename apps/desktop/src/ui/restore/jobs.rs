//! The AI tab: local enhancement jobs, setup and ways to choose books.

use super::*;
use engine::SetupView;
use koma_desktop::restore::pipeline::{Batch, BatchState};

impl Desk {
    fn batch_line(&self, b: &Batch) -> String {
        let steps = if b.recipe.uses_diffusion_cream() {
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
                format!("{} · {count}", self.tr("Waiting for setup"))
            }
            BatchState::Queued => format!("{} · {count} · {steps}", self.tr("Waiting")),
            BatchState::Paused => format!("{} · {count}", self.tr("Paused")),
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
                        .tr("{n} pages had nothing to change")
                        .replace("{n}", &b.skipped.to_string()),
                );
            }
            if b.failed > 0 {
                line.push_str(" · ");
                line.push_str(
                    &self
                        .tr("{n} pages failed")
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
                |g| self.book_title(g),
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
        let mut actions = row().gap(px(20.)).flex_none().justify_end();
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
        let review = b.review_page;
        if let Some(page) = review.or(b.compare_page) {
            let book = b.book.clone();
            actions = actions.child(self.button(
                cx,
                format!("enhance-compare-{id}"),
                ButtonKind::Quiet,
                if review.is_some() {
                    "Review"
                } else {
                    "Compare"
                },
                move |s, w, cx| s.compare_book(&book, page, w, cx),
            ));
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
        let status = self.batch_line(b);
        column()
            .w_full()
            .flex_none()
            .py(px(10.))
            .border_b_1()
            .border_color(rgb(t.rule))
            .child(
                row()
                    .w_full()
                    .justify_between()
                    .gap(px(16.))
                    .child(
                        column()
                            .flex_1()
                            .min_w_0()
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
        let (text, ink) = match &self.restore.engine.snapshot.setup {
            SetupView::Working(_) => (self.tr("Setting up enhancement").to_owned(), t.second),
            SetupView::Paused(_) => (self.tr("Setup paused").to_owned(), t.amber),
            SetupView::Failed(fault) => (self.fault_text(fault), t.amber),
            SetupView::Ready | SetupView::NotInstalled => return None,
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
                    "Show setup",
                    |s, _, _| s.restore.setup_open = true,
                ))
                .into_any_element(),
        )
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
            screen = screen.child(self.book_band(w, cx));
        }
        let snap = &self.restore.engine.snapshot;
        let empty = snap.batches.is_empty();
        let library = self.action(
            cx,
            "ai-library",
            ButtonKind::Primary,
            Icon::Read,
            "Open the library",
            |s, w, cx| s.go(Place::Library.tab(), w, cx),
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
        let header = row()
            .flex_none()
            .w_full()
            .py(px(16.))
            .gap(px(24.))
            .border_b_1()
            .border_color(rgb(t.rule))
            .child(
                column()
                    .flex_1()
                    .gap(px(4.))
                    .child(heading("AI jobs", 28.))
                    .child(meta(format!("{} · {storage}", self.device_line()), t)),
            )
            .child(settings);
        screen = screen.child(header).children(self.ai_setup(cx));
        if empty {
            screen = screen.child(self.message(
                cx,
                "Enhance pages on this device",
                "Open a local or downloaded book. Choose Enhance… to sharpen or enlarge pages, or Find censored areas. When detection finishes, choose Review here to decensor.",
                None,
                vec![
                    library,
                    self.button(cx, "ai-import", ButtonKind::Secondary, "Import folders", |s, w, cx| {
                        s.go(shell::IMPORT, w, cx);
                    }),
                ],
            ));
        } else {
            screen = screen
                .children(snap.batches.iter().map(|b| self.batch_row(b, cx)))
                .child(
                    row()
                        .flex_none()
                        .pt(px(20.))
                        .gap(px(20.))
                        .child(library)
                        .child(meta("Stays on this device. Pages are never uploaded.", t)),
                );
        }
        screen.into_any_element()
    }
}
