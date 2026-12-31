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
        let mut area = column().child(setting_row(
            "Pages",
            "",
            self.segmented(cx, "restore-scope", &labels, chosen, move |s, i, _, _| {
                s.edit_sheet(|sheet| {
                    sheet.target = match i {
                        0 => Target::Page(page),
                        1 => Target::Range(range.0, range.1).settled(total),
                        _ => Target::Book,
                    }
                })
            }),
            t,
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
            area = area.child(setting_row(
                "From page",
                "",
                self.stepper(cx, "restore-first", a.to_string(), end(true)),
                t,
            ));
            area = area.child(setting_row(
                "To page",
                "",
                self.stepper(cx, "restore-last", b.to_string(), end(false)),
                t,
            ));
        }
        Some(area.into_any_element())
    }

    fn step_rows(&self, sheet: &Sheet, cx: &Context<Self>) -> Div {
        let t = self.theme();
        let r = &sheet.recipe;
        let auto = r.preset == Preset::Auto;
        let mut area = column().child(setting_row(
            "Auto",
            "Finds censored areas and rebuilds the confident ones",
            self.button(
                cx,
                "restore-auto",
                if auto {
                    ButtonKind::Selected
                } else {
                    ButtonKind::Secondary
                },
                if auto { "In use" } else { "Use Auto" },
                |s, _, _| s.edit_sheet(|sheet| sheet.recipe = Recipe::auto()),
            ),
            t,
        ));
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
        let only = plan::detect_only(r);
        area.child(div().pt(px(10.)).child(self.check(
            cx,
            "restore-detect-only",
            "Only find censored areas, change no pixels",
            only,
            move |s, _, _| {
                s.edit_sheet(|sheet| {
                    sheet.recipe = if only {
                        Recipe::auto()
                    } else {
                        Recipe::detect_only()
                    }
                })
            },
        )))
    }

    fn summary(&self, sheet: &Sheet) -> Div {
        let t = self.theme();
        let pages = self.sheet_pages(sheet);
        let bytes = self.sheet_bytes(sheet);
        let runnable = self.runnable(&sheet.recipe);
        let line = |label: &'static str, value: String| {
            row()
                .w_full()
                .justify_between()
                .gap(px(16.))
                .py(px(3.))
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
                        .truncate()
                        .whitespace_nowrap()
                        .child(value),
                )
        };
        let storage = if bytes == 0 {
            self.tr("Masks only").to_owned()
        } else {
            self.tr("About {size}")
                .replace("{size}", &self.bytes(bytes))
        };
        let recipe_text = steps_text(self, &runnable);
        let page_text = if pages == 1 {
            self.tr("1 page").to_owned()
        } else {
            self.tr("{n} pages").replace("{n}", &pages.to_string())
        };
        let a11y_line = |id: &'static str, label: &'static str, value: String| {
            row()
                .w_full()
                .justify_between()
                .gap(px(16.))
                .py(px(3.))
                .child(
                    div()
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .text_color(rgb(t.second))
                        .child(self.tr(label)),
                )
                .child(
                    div()
                        .id(id)
                        .accessibility_id(id)
                        .role(Role::Label)
                        .aria_value(value.clone())
                        .flex_1()
                        .min_w_0()
                        .text_right()
                        .truncate()
                        .whitespace_nowrap()
                        .child(value),
                )
        };
        column()
            .mt(px(16.))
            .py(px(10.))
            .border_t_1()
            .border_b_1()
            .border_color(rgb(t.rule))
            .child(a11y_line("restore-summary-recipe", "Recipe", recipe_text))
            .child(a11y_line("restore-summary-pages", "Pages", page_text))
            .child(a11y_line("restore-summary-storage", "On this device", storage))
            .child(line("Graphics", self.device_line()))
            .when(runnable.enabled(Op::Reconstruct), |d| {
                d.child(
                    div()
                        .pt(px(6.))
                        .text_color(rgb(t.amber))
                        .child(self.tr("Rebuilt areas are generated. They approximate what the censor hid and are labeled in the comparison view.")),
                )
            })
    }

    fn sheet_actions(&self, sheet: &Sheet, cx: &Context<Self>) -> Div {
        let pages = self.sheet_pages(sheet);
        let go = match (plan::detect_only(&self.runnable(&sheet.recipe)), pages == 1) {
            (true, true) => self.tr("Find censored areas on 1 page"),
            (true, false) => self.tr("Find censored areas on {n} pages"),
            (false, true) => self.tr("Enhance 1 page"),
            (false, false) => self.tr("Enhance {n} pages"),
        }
        .replace("{n}", &pages.to_string());
        let ready = pages > 0 && !sheet.recipe.is_noop();
        let mut primary = row().w_full().min_h(px(40.));
        if ready {
            primary = primary.child(self.action(
                cx,
                "restore-run",
                ButtonKind::Primary,
                Icon::Play,
                go,
                |s, w, cx| s.run_sheet(w, cx),
            ));
        } else {
            primary = primary.child(meta("Choose at least one step", self.theme()));
        }
        let mut actions = row().w_full().gap(px(20.));
        if sheet.books.len() == 1 {
            actions = actions.child(self.button(
                cx,
                "restore-remember",
                ButtonKind::Quiet,
                "Remember for this book",
                |s, _, cx| s.remember_for_book(cx),
            ));
        }
        actions = actions.child(self.button(
            cx,
            "restore-default",
            ButtonKind::Quiet,
            "Use for all books",
            |s, _, cx| s.make_default(cx),
        ));
        column().w_full().child(primary).child(actions)
    }

    fn sheet_body(&self, sheet: &Sheet, cx: &Context<Self>) -> Div {
        let t = self.theme();
        let mut body = column();
        if let Some(scope) = self.scope_rows(sheet, cx) {
            body = body.child(scope);
        }
        body = body
            .child(self.step_rows(sheet, cx))
            .child(self.summary(sheet));
        body = body.child(
            told(self.restore.notice.clone(), t)
                .w_full()
                .min_h(px(19.))
                .truncate()
                .mt(px(10.)),
        );
        body.child(meta("Stays on this device. Pages are never uploaded.", t).mt(px(14.)))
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
            [g] => self.book_title(g),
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
