//! Settings → Enhancement: the default recipe, what is installed, the graphics device and the
//! space results take.

use super::*;
use engine::{ImportState, SetupView};
use koma_desktop::restore::{Feature, Repair};

/// Storage limits a person can choose, in GiB. None means no limit.
const LIMITS: [Option<u64>; 7] = [
    None,
    Some(2),
    Some(5),
    Some(10),
    Some(20),
    Some(50),
    Some(100),
];

impl Desk {
    fn limit_text(&self, limit: Option<u64>) -> String {
        match limit {
            None => self.tr("No limit").to_owned(),
            Some(gib) => self.bytes(gib << 30),
        }
    }

    pub(in crate::ui) fn enhance_settings(&self, cx: &Context<Self>) -> Div {
        let t = self.theme();
        let snap = &self.restore.engine.snapshot;
        let saved = &self.restore.saved;
        let overrides = saved.defaults.books.len();
        let default_steps = steps_text(self, &self.runnable(&saved.defaults.recipe));
        let mut page = column()
            .child(section_title("Default recipe", t))
            .child(setting_row(
                "Every book",
                "Books with their own recipe keep it",
                div()
                    .id("enhance-default-recipe")
                    .accessibility_id("enhance-default-recipe")
                    .role(Role::Label)
                    .aria_value(default_steps.clone())
                    .min_w_0()
                    .text_right()
                    .child(default_steps)
                    .into_any_element(),
                t,
            ));
        if saved.defaults.recipe != Recipe::auto() {
            page = page.child(setting_row(
                "",
                "",
                self.button(
                    cx,
                    "enhance-default-auto",
                    ButtonKind::Quiet,
                    "Back to Auto",
                    |s, _, cx| {
                        s.restore.saved.defaults.recipe = Recipe::auto();
                        s.save_restoration(cx);
                    },
                ),
                t,
            ));
        }
        if overrides > 0 {
            page = page.child(setting_row(
                "Books with their own recipe",
                "",
                row()
                    .gap(px(16.))
                    .child(div().child(overrides.to_string()))
                    .child(self.button(
                        cx,
                        "enhance-forget-books",
                        ButtonKind::Quiet,
                        "Forget them",
                        |s, _, cx| {
                            s.restore.saved.defaults.books.clear();
                            s.save_restoration(cx);
                        },
                    ))
                    .into_any_element(),
                t,
            ));
        }
        page = page.child(section_title("Runtime and models", t));
        page = page.child(setting_row(
            "Graphics",
            "",
            div()
                .min_w_0()
                .text_right()
                .truncate()
                .whitespace_nowrap()
                .child(self.device_line())
                .into_any_element(),
            t,
        ));
        for (idx, fault) in [&snap.blocker, &snap.unsupported]
            .into_iter()
            .flatten()
            .enumerate()
        {
            let text = self.fault_text(fault);
            page = page.child(
                row()
                    .id(format!("enhance-fault-{idx}"))
                    .accessibility_id(format!("enhance-fault-{idx}"))
                    .role(Role::Status)
                    .aria_label(text.clone())
                    .gap(px(8.))
                    .py(px(8.))
                    .child(Icon::Info.draw(16., t.amber))
                    .child(told(text, t).flex_1().min_w_0().text_color(rgb(t.amber))),
            );
        }
        let failed = matches!(snap.setup, SetupView::Failed(_));
        let state = match &snap.setup {
            SetupView::NotInstalled => self.tr("Not installed").to_owned(),
            SetupView::Working(_) => self.tr("Setting up…").to_owned(),
            SetupView::Paused(_) => self.tr("Paused").to_owned(),
            SetupView::Ready => self.tr("Verified").to_owned(),
            SetupView::Failed(fault) => self.fault_text(fault),
        };
        page = page.child(setting_row(
            "Runtime",
            "Koma keeps its runtime and models in its own folder. Nothing is installed system-wide.",
            meta(format!("{} · {state}", self.bytes(snap.runtime_bytes)), t).when(!failed, |d| d.w(px(220.)))
                .min_w_0()
                .text_right()
                .when(!failed, |d| d.truncate().whitespace_nowrap())
                .into_any_element(),
            t,
        ));
        for (idx, (feature, label)) in [
            (Feature::Detect, "Finding censored areas"),
            (Feature::Decensor, "Rebuilding censored areas"),
            (Feature::Deblur, "Removing blur"),
            (Feature::Upscale, "Enlarging 2× and 4×"),
            (
                Feature::DiffusionCream,
                "DiffusionCreamPy · Animagine XL 4.0 Opt",
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let available = !snap.installable(&[feature]).is_empty() && snap.unsupported.is_none();
            let on = snap.features.contains(&feature);
            let state = if !available {
                "Not available on this computer"
            } else if on {
                "Installed"
            } else {
                "Not installed"
            };
            let state_text = self.tr(state);
            page = page.child(setting_row(
                label,
                "",
                meta(state_text, t)
                    .id(format!("enhance-feature-{idx}"))
                    .accessibility_id(format!("enhance-feature-{idx}"))
                    .role(Role::Label)
                    .aria_value(state_text)
                    .whitespace_nowrap()
                    .into_any_element(),
                t,
            ));
        }
        let mut setup = row().gap(px(20.)).flex_wrap().py(px(10.));
        let installed = snap.features.clone();
        let all = snap.installable(&[
            Feature::Detect,
            Feature::Decensor,
            Feature::Deblur,
            Feature::Upscale,
        ]);
        if all.iter().any(|f| !installed.contains(f)) {
            setup = setup.child(self.action(
                cx,
                "enhance-setup-now",
                ButtonKind::Secondary,
                Icon::Download,
                "Set up now",
                move |s, _, cx| {
                    s.restore.wanted = all.clone();
                    s.restore.engine.send(Request::Provision(all.clone()));
                    s.restore.setup_open = true;
                    cx.notify();
                },
            ));
        }
        if !installed.is_empty() {
            setup = setup
                .child(self.button(
                    cx,
                    "enhance-repair",
                    ButtonKind::Quiet,
                    "Check and repair",
                    |s, _, cx| {
                        s.restore.engine.send(Request::Repair);
                        cx.notify();
                    },
                ))
                .child(self.button(
                    cx,
                    "enhance-unload",
                    ButtonKind::Quiet,
                    "Free graphics memory",
                    |s, _, _| s.restore.engine.send(Request::Unload),
                ))
                .child(self.button(
                    cx,
                    "enhance-remove",
                    ButtonKind::Danger,
                    "Remove runtime and models",
                    |s, _, _| s.restore.engine.send(Request::RemoveRuntime),
                ));
        }
        setup = setup.child(self.button(
            cx,
            "enhance-import",
            ButtonKind::Quiet,
            "Add a downloaded model file…",
            |s, _, cx| s.pick_model_file(cx),
        ));
        let mut feedback = column().w_full().min_h(px(27.));
        if let Some(repair) = &snap.repair
            && (!installed.is_empty() || matches!(repair, Repair::Failed(_)))
        {
            let (line, color) = match repair {
                Repair::Checking => (self.tr("Checking…").to_owned(), t.second),
                Repair::Intact => (self.tr("All installed files match.").to_owned(), t.second),
                Repair::Repaired { models, files } => {
                    let text = match (models.is_empty(), *files) {
                        (true, 0) => self.tr("All installed files match.").to_owned(),
                        (false, 0) => self
                            .tr("Downloaded again: {name}")
                            .replace("{name}", &models.join(", ")),
                        (true, 1) => self
                            .tr("Reinstalled the runtime (1 damaged file).")
                            .to_owned(),
                        (true, n) => self
                            .tr("Reinstalled the runtime ({n} damaged files).")
                            .replace("{n}", &n.to_string()),
                        (false, 1) => format!(
                            "{} {}",
                            self.tr("Downloaded again: {name}")
                                .replace("{name}", &models.join(", ")),
                            self.tr("Reinstalled the runtime (1 damaged file)."),
                        ),
                        (false, n) => format!(
                            "{} {}",
                            self.tr("Downloaded again: {name}")
                                .replace("{name}", &models.join(", ")),
                            self.tr("Reinstalled the runtime ({n} damaged files).")
                                .replace("{n}", &n.to_string()),
                        ),
                    };
                    (text, t.second)
                }
                Repair::Failed(issue) => (self.fault_text(&issue.fault), t.amber),
            };
            feedback = feedback.child(meta(line, t).text_color(rgb(color)).py(px(4.)));
        }
        if let Some(import) = &snap.import {
            let (line, color) = match import {
                ImportState::Importing => (self.tr("Checking model file…").to_owned(), t.second),
                ImportState::Imported(name) => {
                    (self.tr("Added {name}.").replace("{name}", name), t.second)
                }
                ImportState::Unmatched => (
                    self.tr("That file does not match any model in the manifest.")
                        .to_owned(),
                    t.amber,
                ),
                ImportState::Failed(fault) => (self.fault_text(fault), t.amber),
            };
            feedback = feedback.child(meta(line, t).text_color(rgb(color)).py(px(4.)));
        }
        page = page.child(setup).child(feedback);
        let disk = snap.disk;
        let limit = disk.limit.map(|b| b >> 30);
        page = page
            .child(section_title("Storage", t))
            .child(setting_row(
                "Accepted pages",
                "Kept until you revert a book",
                div().w(px(104.)).text_right().truncate().child(self.bytes(disk.accepted)).into_any_element(),
                t,
            ))
            .child(setting_row(
                "Previews",
                "Versions you did not accept. Removed first when space runs short",
                row()
                    .w(px(180.)).min_h(px(40.)).justify_end().gap(px(16.))
                    .child(div().flex_1().min_w_0().text_right().truncate().child(self.bytes(disk.previews)))
                    .when(disk.previews > 0, |d| {
                        d.child(self.button(cx, "enhance-clear-previews", ButtonKind::Quiet, "Clear", |s, _, _| {
                            s.restore.engine.send(Request::ClearPreviews)
                        }))
                    })
                    .into_any_element(),
                t,
            ))
            .child(setting_row(
                "Limit",
                "Previews over the limit are removed, oldest first. Accepted pages are never removed",
                self.sized_stepper(cx, "enhance-limit", self.limit_text(disk.limit), 110., move |s, delta, _, _| {
                    let at = LIMITS.iter().position(|l| *l == limit).unwrap_or(0) as i32;
                    let next = (at + delta).clamp(0, LIMITS.len() as i32 - 1) as usize;
                    let chosen = LIMITS[next].map(|gib| gib << 30);
                    s.restore.engine.snapshot.disk.limit = chosen;
                    s.restore.engine.send(Request::Limit(chosen));
                }),
                t,
            ));
        page.child(setting_row(
            "Free on this disk",
            "",
            div()
                .w(px(104.))
                .text_right()
                .truncate()
                .child(
                    disk.free
                        .map_or_else(|| "—".to_owned(), |free| self.bytes(free)),
                )
                .into_any_element(),
            t,
        ))
    }

    fn pick_model_file(&mut self, cx: &mut Context<Self>) {
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(self.tr("Choose the downloaded model file").into()),
        });
        cx.spawn(async move |view, cx| {
            if let Ok(Ok(Some(mut paths))) = picker.await
                && paths.len() == 1
            {
                let _ = view.update(cx, |s, cx| {
                    s.restore.engine.send(Request::ImportFile(paths.remove(0)));
                    cx.notify();
                });
            }
        })
        .detach();
    }
}
