//! Enhancing work in Downloads: each batch with its progress and the controls that apply.

use super::*;
use koma_desktop::restore::pipeline::{Batch, BatchState};

impl Desk {
    fn batch_line(&self, b: &Batch) -> String {
        let steps = steps_text(self, &b.recipe);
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
            if b.skipped > 0 {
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
        let mut actions = row()
            .gap(px(14.))
            .w(px(248.))
            .h(px(40.))
            .flex_none()
            .justify_end();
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
        let mut compare = row().w(px(88.)).justify_end();
        if b.done > 0 {
            let book = b.book.clone();
            compare = compare.child(self.button(
                cx,
                format!("enhance-compare-{id}"),
                ButtonKind::Quiet,
                "Compare",
                move |s, w, cx| s.compare_book(&book, w, cx),
            ));
        }
        if b.done > 0 || !settled {
            actions = actions.child(compare);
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
                                    .truncate()
                                    .whitespace_nowrap()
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

    /// The Enhancing section above transfers, only while there is enhancing work to show.
    pub(in crate::ui) fn enhancing_section(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let snap = &self.restore.engine.snapshot;
        let setting_up = matches!(
            snap.setup,
            engine::SetupView::Working(_) | engine::SetupView::Paused(_)
        );
        if snap.batches.is_empty() && !setting_up {
            return None;
        }
        let t = self.theme();
        let head = [
            self.device_line(),
            self.tr("{used} of enhancement storage").replace(
                "{used}",
                &self.bytes(snap.disk.accepted + snap.disk.previews),
            ),
        ];
        let mut header = row()
            .min_h(px(40.))
            .w_full()
            .justify_between()
            .gap(px(16.))
            .pt(px(8.))
            .child(
                heading("Enhancing", 18.)
                    .flex_shrink_0()
                    .whitespace_nowrap(),
            )
            .child(
                meta(head.join(" · "), t)
                    .flex_1()
                    .min_w_0()
                    .text_right()
                    .truncate()
                    .whitespace_nowrap(),
            );
        if setting_up {
            header = header
                .child(
                    meta("Setting up enhancement", t)
                        .max_w(relative(0.35))
                        .min_w_0()
                        .truncate(),
                )
                .child(self.button(
                    cx,
                    "enhance-setup",
                    ButtonKind::Quiet,
                    "Show",
                    |s, _, cx| {
                        s.restore.setup_open = true;
                        cx.notify();
                    },
                ));
        }
        Some(
            column()
                .w_full()
                .flex_none()
                .child(header)
                .children(snap.batches.iter().take(6).map(|b| self.batch_row(b, cx)))
                .into_any_element(),
        )
    }
}
