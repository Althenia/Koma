//! First use: Koma fetches its own runtime and models, shows what it fetches and lets the
//! person pause, resume or stop. Reading goes on underneath.

use super::*;
use engine::{Phase, SetupView};

impl Desk {
    fn phase_line(&self, phase: &Phase) -> (String, Option<(u64, u64)>) {
        match phase {
            Phase::Checking => (self.tr("Checking what is already here…").into(), None),
            Phase::Downloading { done, total, item } => (
                self.tr("Downloading {item}: {done} of {size}")
                    .replace("{item}", item)
                    .replace("{done}", &self.bytes(*done))
                    .replace("{size}", &self.bytes(*total)),
                Some((*done, *total)),
            ),
            Phase::Installing { .. } => (self.tr("Installing…").into(), None),
            Phase::Testing => (self.tr("Testing the graphics device…").into(), None),
            Phase::Activating => (self.tr("Switching to the new runtime…").into(), None),
        }
    }

    /// The setup card over the reader or the place a person came from.
    pub(super) fn setup_sheet(&self, cx: &Context<Self>) -> Div {
        let t = self.theme();
        let snap = &self.restore.engine.snapshot;
        let setup = if snap.setup == SetupView::Ready && !snap.ready_for(&self.restore.wanted) {
            &SetupView::NotInstalled
        } else {
            &snap.setup
        };
        let mut body = column()
            .child(div().mt(px(6.)).text_color(rgb(t.second)).child(self.tr(
                "Koma downloads its own tools once into its own folder, then continues the pages you asked for. Nothing else on this computer changes.",
            )));
        let mut facts = column().mt(px(14.)).border_t_1().border_color(rgb(t.rule));
        let fact = |label: &'static str, value: String| {
            row()
                .w_full()
                .min_h(px(40.))
                .py(px(6.))
                .gap(px(16.))
                .justify_between()
                .border_b_1()
                .border_color(rgb(t.rule))
                .child(
                    div()
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .text_color(rgb(t.second))
                        .child(self.tr(label)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_right()
                        .when(label != "Runtime and models", |d| d.truncate())
                        .child(value),
                )
        };
        if !self.restore.wanted.is_empty() {
            let names: Vec<_> = self
                .restore
                .wanted
                .iter()
                .map(|f| match f {
                    Feature::Detect => self.tr("Finding censored areas"),
                    Feature::Decensor => self.tr("Rebuilding censored areas"),
                    Feature::DiffusionCream => self.tr("DiffusionCreamPy · Animagine XL 4.0 Opt"),
                    Feature::Deblur => self.tr("Removing blur"),
                    Feature::Upscale => self.tr("Enlarging 2× and 4×"),
                })
                .collect();
            facts = facts.child(fact("Runtime and models", names.join(" · ")));
        }
        let bytes = |n: Option<u64>| n.map_or_else(|| "—".to_string(), |n| self.bytes(n));
        facts = facts
            .child(fact(
                "To download",
                bytes(snap.plan.as_ref().map(|p| p.download)),
            ))
            .child(fact(
                "Space it takes",
                bytes(snap.plan.as_ref().map(|p| p.disk)),
            ))
            .child(fact("Free on this disk", bytes(snap.disk.free)));
        facts = facts.child(fact("Graphics", self.device_line()));
        body = body.child(facts);
        let (line, fraction) = match setup {
            SetupView::Working(p) | SetupView::Paused(p) => self.phase_line(p),
            SetupView::Ready => (
                self.tr("Ready. Your pages continue now.").into(),
                Some((1, 1)),
            ),
            SetupView::NotInstalled => (self.tr("Starting…").into(), None),
            SetupView::Failed(_) => (String::new(), None),
        };
        // Keep the live status with the controls, not below the scrollable facts.
        let feedback = column().w_full().flex_none().min_h(px(44.)).px(px(28.));
        let feedback = if let SetupView::Failed(fault) = &snap.setup {
            feedback.child(
                row()
                    .w_full()
                    .mt(px(12.))
                    .min_h(px(32.))
                    .gap(px(8.))
                    .text_color(rgb(t.amber))
                    .child(Icon::Info.draw(16., t.amber))
                    .child(div().flex_1().min_w_0().child(self.fault_text(fault))),
            )
        } else {
            let mut progress = column()
                .id("setup-progress")
                .accessibility_id("setup-progress")
                .role(Role::ProgressIndicator)
                .aria_label(line.clone())
                .w_full();
            let units = if let Some((done, all)) = fraction {
                let ratio = done.min(all) as f64 / all.max(1) as f64;
                progress = progress.aria_numeric_value((ratio * 100.).round());
                (ratio * 1000.).round() as usize
            } else {
                0
            };
            feedback.child(
                progress
                    .child(meter(units, 1000, t).mt(px(6.)))
                    .child(meta(line, t).w_full().min_h(px(19.)).truncate().mt(px(8.))),
            )
        };
        let notices_open = self.restore.setup_notices;
        let notice_count = snap.notices.len();
        if notice_count > 0 {
            body = body.child(
                row()
                    .w_full()
                    .mt(px(12.))
                    .pt(px(10.))
                    .border_t_1()
                    .border_color(rgb(t.rule))
                    .justify_between()
                    .gap(px(12.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .whitespace_nowrap()
                            .text_size(px(13.))
                            .text_color(rgb(t.second))
                            .child(
                                self.tr("Runtime and model licenses ({n})")
                                    .replace("{n}", &notice_count.to_string()),
                            ),
                    )
                    .child(self.button(
                        cx,
                        "setup-licenses",
                        ButtonKind::Quiet,
                        if notices_open { "Hide" } else { "Show" },
                        |s, _, cx| {
                            s.restore.setup_notices = !s.restore.setup_notices;
                            cx.notify();
                        },
                    )),
            );
            if notices_open {
                body = body.child(self.notice_rows(t).mt(px(6.)));
            }
        }
        let primary = row().w(px(156.)).min_h(px(40.)).flex_none();
        let primary = match setup {
            SetupView::Ready => primary.child(self.button(
                cx,
                "setup-done",
                ButtonKind::Primary,
                "Done",
                |s, w, cx| {
                    s.close_restoration(w, cx);
                },
            )),
            SetupView::Paused(_) | SetupView::Failed(_) => primary.child(self.action(
                cx,
                "setup-resume",
                ButtonKind::Primary,
                Icon::Play,
                "Resume",
                |s, _, _| {
                    let wanted = s.restore.wanted.clone();
                    s.restore.engine.send(Request::ResumeSetup);
                    s.restore.engine.send(Request::Provision(wanted));
                },
            )),
            _ => primary.child(self.action(
                cx,
                "setup-pause",
                ButtonKind::Primary,
                Icon::Pause,
                "Pause",
                |s, _, _| s.restore.engine.send(Request::PauseSetup),
            )),
        };
        let mut actions = row().w_full().gap(px(20.)).child(primary);
        if *setup != SetupView::Ready {
            actions = actions.child(self.button(
                cx,
                "setup-cancel",
                ButtonKind::Quiet,
                "Stop setup",
                |s, w, cx| {
                    s.restore.engine.send(Request::CancelSetup);
                    s.close_restoration(w, cx);
                },
            ));
        }
        let max_card = (self.viewport.1 - 48.).max(200.);
        let max_body = (max_card - 220.).max(80.);
        column()
            .w_full()
            .min_h_0()
            .max_h(px(max_card))
            .overflow_hidden()
            .child(
                row()
                    .w_full()
                    .flex_none()
                    .justify_between()
                    .gap(px(12.))
                    .pt(px(22.))
                    .px(px(28.))
                    .child(
                        heading("Setting up enhancement", 24.)
                            .flex_1()
                            .min_w_0()
                            .truncate(),
                    )
                    .child(self.icon_button(cx, "setup-close", Icon::Close, "Close", |s, w, cx| {
                        s.close_restoration(w, cx);
                    })),
            )
            .child(
                div()
                    .id("setup-sheet")
                    .max_h(px(max_body))
                    .min_h_0()
                    .overflow_y_scroll()
                    .px(px(28.))
                    .pb(px(18.))
                    .child(body),
            )
            .child(feedback)
            .child(
                column()
                    .flex_none()
                    .min_h(px(98.))
                    .px(px(28.))
                    .py(px(14.))
                    .border_t_1()
                    .border_color(rgb(t.rule))
                    .child(actions)
                    .when(*setup != SetupView::Ready, |d| {
                        d.child(
                            meta(
                                "You can keep reading while this runs. Downloaded parts are kept if you stop.",
                                t,
                            )
                            .mt(px(10.)),
                        )
                    }),
            )
    }
}
