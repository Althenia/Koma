//! The enhance sheet: which pages, Auto or chosen steps, and what the run will cost.

use super::*;
use koma_restore::{Op, Preset, Scale};
use plan::Step;

impl Desk {
    fn sheet_pages(&self, sheet: &Sheet) -> usize {
        sheet
            .books
            .iter()
            .map(|g| sheet.target.pages(g.pages).len())
            .sum()
    }
    fn sheet_bytes(&self, sheet: &Sheet) -> u64 {
        let sizes = sheet.books.iter().flat_map(|g| {
            sheet
                .target
                .pages(g.pages)
                .into_iter()
                .map(|p| self.image_size(g, p).unwrap_or(plan::TYPICAL))
                .collect::<Vec<_>>()
        });
        plan::estimate(&self.runnable(&sheet.recipe), sizes)
    }
    fn edit_sheet(&mut self, f: impl FnOnce(&mut Sheet)) {
        if let Some(sheet) = self.restore.sheet.as_mut() {
            f(sheet);
        }
        self.restore.notice.clear();
    }

    fn scope_rows(&self, sheet: &Sheet, cx: &Context<Self>) -> Option<AnyElement> {
        let g = sheet.books.first().filter(|_| sheet.seat == Seat::Reader)?;
        let t = self.theme();
        let total = g.pages;
        let page = self.page.clamp(1, total.max(1));
        let range = match sheet.target {
            Target::Range(a, b) => (a, b),
            _ => {
                let pages = self.screen_pages(g, page);
                let first = pages.first().copied().unwrap_or(page);
                (first, (first + 6).min(total))
            }
        };
        let chosen = match sheet.target {
            Target::Page(_) => 0,
            Target::Range(..) => 1,
            _ => 2,
        };
        let labels: Vec<SharedString> = vec![
            self.tr("This page").into(),
            self.tr("Pages {first}–{last}")
                .replace("{first}", &range.0.to_string())
                .replace("{last}", &range.1.to_string())
                .into(),
            self.tr("Whole book").into(),
        ];
        let mut area = column().pt(px(8.)).gap(px(8.)).child(self.segmented(
            cx,
            "restore-scope",
            &labels,
            chosen,
            move |s, i, _, _| {
                s.edit_sheet(|sheet| {
                    sheet.target = match i {
                        0 => Target::Page(page),
                        1 => Target::Range(range.0, range.1).settled(total),
                        _ => Target::Book,
                    }
                })
            },
        ));
        if let Target::Range(a, b) = sheet.target {
            let end = |first: bool| {
                move |s: &mut Desk, delta: i32, _: &mut Window, _: &mut Context<Desk>| {
                    s.edit_sheet(|sheet| {
                        let (mut a, mut b) = (a, b);
                        let v = if first { &mut a } else { &mut b };
                        *v = (*v as i64 + i64::from(delta)).clamp(1, total as i64) as usize;
                        if first {
                            b = b.max(a);
                        } else {
                            a = a.min(b);
                        }
                        sheet.target = Target::Range(a, b);
                    })
                }
            };
            area = area.child(
                row().w_full().justify_between().flex_wrap().children(
                    [
                        ("From page", "restore-first", a, true),
                        ("To page", "restore-last", b, false),
                    ]
                    .into_iter()
                    .map(|(label, id, value, first)| {
                        column()
                            .gap(px(4.))
                            .child(meta(label, t))
                            .child(self.stepper(cx, id, value.to_string(), end(first)))
                    }),
                ),
            );
        }
        Some(area.into_any_element())
    }

    fn step_rows(&self, sheet: &Sheet, cx: &Context<Self>) -> Div {
        let t = self.theme();
        let r = &sheet.recipe;
        let mut area = column();
        let blocker = self.restore.engine.snapshot.blocker.as_ref();
        for step in Step::ALL {
            let on = r.enabled(step.op());
            if let Some(fault) = blocker.filter(|_| step == Step::Reconstruct) {
                let unavail = self.tr("Not available on this computer");
                let state = meta(unavail, t)
                    .id("restore-reconstruct-unavailable")
                    .accessibility_id("restore-reconstruct-unavailable")
                    .role(Role::Label)
                    .aria_value(unavail)
                    .into_any_element();
                let fault_text = self.fault_text(fault);
                area = area
                    .child(setting_row(step.label(), step.hint(), state, t))
                    .child(
                        told(fault_text.clone(), t)
                            .id("restore-reconstruct-blocker")
                            .accessibility_id("restore-reconstruct-blocker")
                            .role(Role::Status)
                            .aria_label(fault_text)
                            .text_color(rgb(t.amber))
                            .pb(px(6.)),
                    );
                continue;
            }
            let control = self.switch(
                cx,
                format!("restore-step-{step:?}"),
                step.label(),
                on,
                move |s, _, _| {
                    s.edit_sheet(|sheet| sheet.recipe = plan::toggle(&sheet.recipe, step, !on))
                },
            );
            area = area.child(setting_row(step.label(), step.hint(), control, t));
            if step == Step::Deblur && on {
                let strength = plan::strength(r);
                area = area.child(setting_row(
                    "Strength",
                    "",
                    self.stepper(
                        cx,
                        "restore-strength",
                        format!("{}%", strength * 10),
                        move |s, delta, _, _| {
                            s.edit_sheet(|sheet| {
                                sheet.recipe = plan::set_strength(&sheet.recipe, strength + delta)
                            })
                        },
                    ),
                    t,
                ));
            }
            if step == Step::Upscale && on {
                let four = r.upscale.is_some_and(|u| u.scale == Scale::X4);
                area = area.child(setting_row(
                    "Size",
                    "",
                    self.segmented(
                        cx,
                        "restore-scale",
                        &["2×".into(), "4×".into()],
                        usize::from(four),
                        |s, i, _, _| {
                            s.edit_sheet(|sheet| {
                                sheet.recipe = plan::set_scale(
                                    &sheet.recipe,
                                    if i == 0 { Scale::X2 } else { Scale::X4 },
                                )
                            })
                        },
                    ),
                    t,
                ));
            }
        }
        let mut save = row().gap_x(px(18.)).flex_wrap().py(px(6.));
        if sheet.books.len() == 1 {
            save = save.child(self.button(
                cx,
                "restore-remember",
                ButtonKind::Quiet,
                "Remember for this book",
                |s, _, cx| s.remember_for_book(cx),
            ));
        }
        area.child(save.child(self.button(
            cx,
            "restore-default",
            ButtonKind::Quiet,
            "Use for all books",
            |s, _, cx| s.make_default(cx),
        )))
        .when(!self.restore.notice.is_empty(), |d| {
            d.child(told(self.restore.notice.clone(), t))
        })
    }

    pub(super) fn sheet_runnable(&self, sheet: &Sheet) -> bool {
        let snap = &self.restore.engine.snapshot;
        !self.runnable(&sheet.recipe).is_noop()
            && snap.unsupported.is_none()
            && !(sheet.recipe.uses_diffusion_cream() && snap.blocker.is_some())
    }

    fn sheet_actions(&self, sheet: &Sheet, cx: &Context<Self>) -> Div {
        let t = self.theme();
        let pages = self.sheet_pages(sheet);
        let snap = &self.restore.engine.snapshot;
        let r = self.runnable(&sheet.recipe);
        let ready = self.sheet_runnable(sheet);
        let go = match (r.uses_diffusion_cream(), plan::detect_only(&r), pages == 1) {
            (true, _, true) => "Decensor 1 page",
            (true, _, false) => "Decensor {n} pages",
            (_, true, true) => "Find censored areas on 1 page",
            (_, true, false) => "Find censored areas on {n} pages",
            (_, _, true) => "Enhance 1 page",
            (_, _, false) => "Enhance {n} pages",
        };
        let storage = if plan::detect_only(&r) {
            self.tr("Masks only").to_owned()
        } else {
            self.tr("About {size}")
                .replace("{size}", &self.bytes(self.sheet_bytes(sheet)))
        };
        let count = self
            .tr(if pages == 1 { "1 page" } else { "{n} pages" })
            .replace("{n}", &pages.to_string());
        let fact = |id: &'static str, value: String| {
            meta(value.clone(), t)
                .id(id)
                .accessibility_id(id)
                .role(Role::Label)
                .aria_value(value)
        };
        let mut actions = column().w_full().gap(px(6.));
        if let Some(fault) = snap.unsupported.as_ref().or_else(|| {
            snap.blocker
                .as_ref()
                .filter(|_| sheet.recipe.reconstruct.is_some())
        }) {
            let why = self.fault_text(fault);
            actions = actions.child(
                told(why.clone(), t)
                    .id("restore-warning")
                    .role(Role::Status)
                    .aria_label(why)
                    .text_color(rgb(t.amber)),
            );
        }
        if ready && pages > 0 {
            let caption = self.tr(go).replace("{n}", &pages.to_string());
            actions = actions
                .child(
                    row()
                        .flex_wrap()
                        .gap_x(px(12.))
                        .child(fact("restore-summary-recipe", steps_text(self, &r)))
                        .child(fact("restore-summary-pages", count))
                        .child(fact("restore-summary-storage", storage)),
                )
                .child(self.action(
                    cx,
                    "restore-run",
                    ButtonKind::Primary,
                    Icon::Play,
                    caption,
                    |s, w, cx| s.run_sheet(w, cx),
                ));
        } else if r.is_noop() {
            actions = actions.child(meta("Choose at least one step", t));
        }
        actions
    }

    fn sheet_body(&self, sheet: &Sheet, cx: &Context<Self>) -> Div {
        let t = self.theme();
        let recipe = &sheet.recipe;
        let choices = [
            ("restore-auto", "Auto", Recipe::auto()),
            ("restore-decensor", "Decensor", Recipe::decensor_book()),
            ("restore-detect-only", "Find only", Recipe::detect_only()),
        ];
        let mut modes = row().w_full().gap_x(px(18.)).flex_wrap();
        for (id, label, choice) in choices {
            let on = recipe == &choice;
            modes = modes.child(self.button(
                cx,
                id,
                if on {
                    ButtonKind::Selected
                } else {
                    ButtonKind::Quiet
                },
                label,
                move |s, _, _| s.edit_sheet(|sheet| sheet.recipe = choice.clone()),
            ));
        }
        let mut body = column()
            .gap(px(10.))
            .children(self.scope_rows(sheet, cx))
            .child(modes.border_b_1().border_color(rgb(t.rule)));
        if recipe.uses_diffusion_cream() {
            body = body.child(title("DiffusionCreamPy"))
                .child(div().child(self.tr("Uses saved selections and scans the other pages. Uncertain areas wait for review in AI.")));
            if !self
                .restore
                .engine
                .snapshot
                .features
                .contains(&Feature::DiffusionCream)
            {
                body = body.child(meta(
                    "First use downloads 9.45 GB of models plus any missing tools.",
                    t,
                ));
            }
        } else if recipe.preset == Preset::Auto {
            body = body.child(
                div().child(self.tr("Finds censored areas and rebuilds the confident ones")),
            );
        } else if plan::detect_only(recipe) {
            body = body.child(
                div().child(self.tr("Marks mosaic and bar areas without changing the page")),
            );
        } else {
            body = body.child(title("Custom"));
        }
        if self.runnable(recipe).enabled(Op::Reconstruct) {
            body = body.child(
                div()
                    .text_color(rgb(t.amber))
                    .child(self.tr("Generated detail is an approximation, not the original")),
            );
        }
        body.child(row().child(self.drop_word(
            cx,
            "restore-customize",
            "Adjust steps",
            sheet.customize,
            |s, _, _| s.edit_sheet(|sheet| sheet.customize = !sheet.customize),
        )))
        .when(sheet.customize, |d| d.child(self.step_rows(sheet, cx)))
        .child(meta(
            format!("{} · {}", self.tr("Graphics"), self.device_line()),
            t,
        ))
        .child(meta("Stays on this device. Pages are never uploaded.", t))
    }

    /// The sheet beside the reader.
    pub(in crate::ui) fn enhance_panel(&self, cx: &Context<Self>) -> AnyElement {
        match &self.restore.sheet {
            // The run button stays in view, so it is never scrolled out of reach.
            Some(sheet) => self.side_panel_with(
                cx,
                "Enhance",
                self.sheet_body(sheet, cx),
                Some(self.sheet_actions(sheet, cx)),
            ),
            None => self.side_panel(cx, "Enhance", column()),
        }
    }

    /// The sheet over details or the library.
    pub(super) fn sheet_card(&self, sheet: &Sheet, cx: &Context<Self>) -> Div {
        let t = self.theme();
        let title = match sheet.books.as_slice() {
            [g] => self.ai_book_title(g),
            books => self
                .tr("{n} books")
                .replace("{n}", &books.len().to_string()),
        };
        let max_card = (self.viewport.1 - 48.).max(200.);
        let max_body = (max_card - 200.).max(80.);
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
                    .pt(px(20.))
                    .px(px(28.))
                    .child(heading("Enhance", 24.).flex_1().min_w_0().truncate())
                    .child(self.icon_button(
                        cx,
                        "restore-close",
                        Icon::Close,
                        "Close",
                        |s, w, cx| {
                            s.close_restoration(w, cx);
                        },
                    )),
            )
            .child(
                div()
                    .flex_none()
                    .px(px(28.))
                    .text_color(rgb(t.second))
                    .truncate()
                    .child(title),
            )
            .child(
                div()
                    .id("restore-sheet")
                    .max_h(px(max_body))
                    .min_h_0()
                    .overflow_y_scroll()
                    .px(px(28.))
                    .pb(px(22.))
                    .child(self.sheet_body(sheet, cx)),
            )
            .child(
                self.sheet_actions(sheet, cx)
                    .flex_none()
                    .px(px(28.))
                    .py(px(12.))
                    .border_t_1()
                    .border_color(rgb(t.rule)),
            )
    }
}
