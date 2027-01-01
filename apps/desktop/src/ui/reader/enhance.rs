use super::*;
use koma_desktop::resolution::{
    Enhancement, Model, SHARPENS, Variant, auto_enhance, graphics_chip,
};
use std::sync::atomic::{AtomicBool, Ordering};
use ureq::Agent;

#[derive(Default)]
struct Fetch {
    stop: Arc<AtomicBool>,
    bytes: usize,
}

fn download_model(
    variant: Variant,
    directory: &std::path::Path,
    stop: &AtomicBool,
    changes: &async_channel::Sender<usize>,
) -> anyhow::Result<Model> {
    let spec = variant.spec();
    anyhow::ensure!(!stop.load(Ordering::Acquire), "Canceled");
    if directory.join(spec.filename).try_exists()? {
        return variant.in_directory(directory);
    }
    let config = Agent::config_builder()
        .max_redirects(0)
        .https_only(true)
        .proxy(None)
        .user_agent(if cfg!(target_os = "macos") {
            "Koma-macOS"
        } else {
            "Koma-Windows"
        })
        .timeout_global(Some(Duration::from_secs(120)))
        .timeout_per_read(Some(Duration::from_secs(15)))
        .tls_config(koma_provider::connection::tls())
        .build();
    let agent = Agent::new_with_config(config);
    let mut response = agent.get(spec.url).call()?;
    if response.status().is_redirection() && variant != Variant::Subpixel {
        let next = response
            .headers()
            .get("location")
            .ok_or_else(|| anyhow::anyhow!("Missing redirect"))?
            .to_str()?
            .parse::<ureq::http::Uri>()?;
        let host = next.host().unwrap_or_default();
        anyhow::ensure!(
            next.scheme_str() == Some("https")
                && next.port().is_none()
                && next.authority().is_some_and(|a| a.as_str() == host)
                && (host.ends_with(".hf.co") || host.ends_with(".huggingface.co")),
            "Unknown model server"
        );
        anyhow::ensure!(!stop.load(Ordering::Acquire), "Canceled");
        response = agent.get(next).call()?;
    }
    anyhow::ensure!(response.status().as_u16() == 200, "Model unavailable");
    let body = response
        .body_mut()
        .with_config()
        .limit(spec.bytes as u64 + 1)
        .reader();
    let mut last = 0;
    variant.install(directory, body, |n| {
        if n == spec.bytes || n - last >= 256 * 1024 {
            let _ = changes.try_send(n);
            last = n;
        }
        !stop.load(Ordering::Acquire)
    })
}

#[derive(Default)]
pub(super) struct Upscaler {
    model: Option<Arc<Model>>,
    selecting: bool,
    loaded: bool,
    attempted: Option<(String, usize, u64)>,
    fetch: Option<Fetch>,
    pub(super) pages: Enhancement<Arc<Image>>,
    key: Option<(String, usize)>,
    preview: bool,
    progress: (usize, usize),
    message: String,
}

impl Drop for Upscaler {
    fn drop(&mut self) {
        if let Some(fetch) = &self.fetch {
            fetch.stop.store(true, Ordering::Release);
        }
    }
}

impl Upscaler {
    fn current(&self, g: &Gallery, p: usize) -> bool {
        self.key
            .as_ref()
            .is_some_and(|(url, n)| *url == g.url && *n == p)
    }
    fn remove(&mut self, cx: &mut App) {
        if let Some(image) = self.pages.remove() {
            ImageSource::Image(image).remove_asset(cx);
        }
        self.key = None;
        self.preview = false;
        self.message.clear();
    }
}

impl Desk {
    pub(super) fn displayed_image(&self, g: &Gallery, p: usize) -> Option<Arc<Image>> {
        if let Some(restored) = self.restored_image(g, p) {
            return Some(restored);
        }
        if self.restored_pending(g, p) {
            return None;
        }
        let original = self.image(g, p)?;
        let sr = &self.reader.sr;
        if sr.preview
            && sr.current(g, p)
            && let Some(enhanced) = sr.pages.processed(original.id)
        {
            return Some(enhanced.clone());
        }
        Some(original)
    }
    pub(in crate::ui) fn clear_enhanced(&mut self, cx: &mut App) {
        self.reader.sr.remove(cx);
    }
    fn model_directory(&self) -> PathBuf {
        if self.lib.reader.model_directory.is_empty() {
            root().join("Models")
        } else {
            PathBuf::from(&self.lib.reader.model_directory)
        }
    }
    fn load_model(&mut self, download: bool, file: Option<PathBuf>, cx: &mut Context<Self>) {
        let Some(variant) = Variant::selected(&self.lib.reader.model_variant) else {
            return;
        };
        let folder = self.model_directory();
        let default_folder = self.lib.reader.model_directory.is_empty();
        let sr = &mut self.reader.sr;
        if sr.selecting || sr.pages.active().is_some() {
            return;
        }
        sr.selecting = true;
        sr.loaded = true;
        sr.message.clear();
        sr.fetch = download.then(Fetch::default);
        let stop = sr.fetch.as_ref().map(|f| f.stop.clone());
        let (tx, rx) = async_channel::bounded(1);
        let task = cx.background_spawn(async move {
            if let Some(path) = file {
                variant.open(&path)
            } else if let Some(stop) = stop {
                if default_folder {
                    std::fs::create_dir_all(&folder)?;
                }
                Variant::check_folder(&folder)?;
                download_model(variant, &folder, &stop, &tx)
            } else {
                variant.in_directory(&folder)
            }
        });
        let install_error = "Check the connection and choose a writable, empty folder. Existing files were not replaced.";
        cx.spawn(async move |view, cx| {
            while let Ok(bytes) = rx.recv().await {
                if view
                    .update(cx, |s, cx| {
                        if let Some(fetch) = &mut s.reader.sr.fetch {
                            fetch.bytes = bytes;
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    return;
                }
            }
            let result = task.await;
            let _ = view.update(cx, |s, cx| {
                let sr = &mut s.reader.sr;
                sr.selecting = false;
                let stopped = sr
                    .fetch
                    .take()
                    .is_some_and(|f| f.stop.load(Ordering::Acquire));
                if stopped && result.is_err() {
                    sr.message = "Download canceled.".into();
                } else if Variant::selected(&s.lib.reader.model_variant) == Some(variant) {
                    match result {
                        Ok(model) => {
                            sr.remove(cx);
                            sr.attempted = None;
                            sr.model = Some(Arc::new(model));
                            sr.message = "Model verified. Processing stays on this device.".into();
                        }
                        Err(_) if download => {
                            sr.message = install_error.into();
                        }
                        Err(_) => {
                            let name = variant.spec().filename;
                            sr.message =
                                format!("Missing or invalid {name}. Choose matching weights.");
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn select_model(&mut self, folder: bool, cx: &mut Context<Self>) {
        let sr = &mut self.reader.sr;
        if sr.selecting || sr.pages.active().is_some() {
            return;
        }
        sr.selecting = true;
        sr.message.clear();
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: !folder,
            directories: folder,
            multiple: false,
            prompt: Some(
                if folder {
                    "Choose a local model folder"
                } else {
                    "Open the selected ONNX model"
                }
                .into(),
            ),
        });
        cx.spawn(async move |view, cx| {
            let choice = picker.await;
            if folder
                && let Ok(Ok(Some(paths))) = &choice
                && let Some(path) = paths.first().cloned()
            {
                let check = cx.background_spawn(async move { Variant::check_folder(&path) });
                if check.await.is_err() {
                    let _ = view.update(cx, |s, cx| {
                        s.reader.sr.selecting = false;
                        s.reader.sr.message =
                            "Choose a local folder without links or junctions.".into();
                        cx.notify();
                    });
                    return;
                }
            }
            let _ = view.update(cx, |s, cx| {
                s.reader.sr.selecting = false;
                match choice {
                    Ok(Ok(Some(mut files))) if files.len() == 1 => {
                        let path = files.remove(0);
                        if folder {
                            if let Some(text) = path.to_str().filter(|_| path.is_absolute()) {
                                s.lib.reader.model_directory = text.to_owned();
                                s.clear_enhanced(cx);
                                s.reader.sr.model = None;
                                s.save();
                                s.load_model(false, None, cx);
                            } else {
                                s.reader.sr.message = "Choose a local model folder.".into();
                            }
                        } else {
                            s.load_model(false, Some(path), cx);
                        }
                    }
                    Ok(Ok(_)) => (),
                    _ => s.reader.sr.message = "Could not open the model picker.".into(),
                }
                cx.notify();
            });
        })
        .detach();
    }
    pub(super) fn prepare_enhancement(&mut self, cx: &mut Context<Self>) {
        if self
            .reader
            .sr
            .model
            .as_ref()
            .is_some_and(|m| Some(m.variant()) != Variant::selected(&self.lib.reader.model_variant))
        {
            self.clear_enhanced(cx);
            self.reader.sr.model = None;
            self.reader.sr.loaded = false;
        }
        let Some(g) = self.active.as_ref() else {
            return;
        };
        let offline = g.site == Site::Local || self.offline(g);
        if !SHARPENS
            || self.reader.sr.selecting
            || self.reader.sr.pages.active().is_some()
            || self.page == 0
            || self.lib.no_images
            || !auto_enhance(&self.lib.reader, offline)
            || self.page_too_large(g, self.page)
        {
            return;
        }
        if self.reader.sr.model.is_none() {
            if !self.reader.sr.loaded {
                self.load_model(false, None, cx);
            }
            return;
        }
        if let Some(image) = self.image(g, self.page)
            && self
                .reader
                .sr
                .attempted
                .as_ref()
                .is_none_or(|(url, p, id)| *url != g.url || *p != self.page || *id != image.id)
        {
            self.enhance_page(cx);
        }
    }
    fn enhance_page(&mut self, cx: &mut Context<Self>) {
        let page = self.page;
        let Some(g) = &self.active else {
            return;
        };
        let Some(original) = self.image(g, page) else {
            return;
        };
        let Some(model) = self.reader.sr.model.clone() else {
            return;
        };
        let scale = model.variant().scale(self.lib.reader.model_scale);
        self.reader.sr.attempted = Some((g.url.clone(), page, original.id));
        if self.page_too_large(g, page)
            || self
                .image_size(g, page)
                .is_none_or(|(w, h)| model.variant().size(w, h, scale).is_none())
        {
            self.reader.sr.message = format!(
                "{scale}× would exceed the page limit, 24 megapixels or 8,192 pixels per side."
            );
            return;
        }
        let url = g.url.clone();
        let direct_x = self.lib.reader.direct_x && graphics_chip();
        let sr = &mut self.reader.sr;
        let Some(job) = sr.pages.start(original.id) else {
            return;
        };
        sr.progress = (0, 0);
        sr.message.clear();
        let (tx, rx) = async_channel::bounded(2);
        let worker = job.clone();
        let task = cx.background_spawn(async move {
            let output = model.upscale(&original.bytes, direct_x, scale, &worker, |done, total| {
                let _ = tx.try_send((done, total));
            });
            output.map(|bytes| Arc::new(Image::from_bytes(ImageFormat::Png, bytes)))
        });
        cx.spawn(async move |view, cx| {
            while let Ok(progress) = rx.recv().await {
                if view
                    .update(cx, |s, cx| {
                        s.reader.sr.progress = progress;
                        cx.notify();
                    })
                    .is_err()
                {
                    return;
                }
            }
            let result = task.await;
            let _ = view.update(cx, |s, cx| {
                let sr = &mut s.reader.sr;
                if s.page != page || s.active.as_ref().is_none_or(|g| g.url != url) {
                    sr.pages.cancel();
                }
                sr.message = if job.canceled() {
                    "Canceled. Your original is unchanged.".into()
                } else if result.is_ok() {
                    sr.key = Some((url, page));
                    sr.preview = true;
                    format!("Page {page} enhanced. Only the last enhanced page is kept in memory.")
                } else if direct_x {
                    "DirectX could not process this image. Select Processor and try again.".into()
                } else {
                    "Windows ML could not process this image. The original is available.".into()
                };
                if let Some(image) = sr.pages.finish(&job, result.ok()) {
                    ImageSource::Image(image).remove_asset(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }
    pub(super) fn sharpen(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !SHARPENS {
            return;
        }
        self.open_panel(Panel::Sharper, w, cx);
        let done = self.active.as_ref().is_some_and(|g| {
            self.reader.sr.current(g, self.page)
                && self
                    .image(g, self.page)
                    .is_some_and(|i| self.reader.sr.pages.processed(i.id).is_some())
        });
        if done {
            self.reader.sr.preview = true;
        } else {
            self.enhance_page(cx);
        }
    }
    pub(super) fn comparison(&self, g: &Gallery) -> Option<AnyElement> {
        let original = self.image(g, self.page)?;
        if !self.reader.sr.current(g, self.page) {
            return None;
        }
        let sharp = self.reader.sr.pages.processed(original.id)?.clone();
        let t = self.theme();
        let (w, h) = self.stage_size();
        let (width, height) = page_size(self.image_size(g, self.page)?, (w, h), ReaderFit::Contain);
        let label = |text: &'static str| {
            div()
                .absolute()
                .bottom(px(16.))
                .px(px(10.))
                .py(px(4.))
                .bg(rgb(t.ground))
                .max_w(px((width / 2. - 20.).max(0.)))
                .overflow_hidden()
                .child(heading(text, 14.).truncate())
        };
        let pictures = div()
            .relative()
            .w(px(width))
            .h(px(height))
            .child(img(sharp).size_full().object_fit(ObjectFit::Contain))
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .w(px(width / 2.))
                    .h_full()
                    .overflow_hidden()
                    .child(
                        img(original)
                            .w(px(width))
                            .h(px(height))
                            .object_fit(ObjectFit::Contain),
                    ),
            )
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left(px(width / 2. - 1.))
                    .w(px(2.))
                    .h_full()
                    .bg(rgb(t.accent)),
            )
            .child(label("Before").left(px(16.)))
            .child(label("After").right(px(16.)));
        Some(
            div()
                .w(px(w))
                .h(px(h))
                .flex()
                .items_center()
                .justify_center()
                .child(pictures)
                .into_any_element(),
        )
    }
    fn choose_variant(&mut self, variant: Variant, cx: &mut Context<Self>) {
        if Variant::selected(&self.lib.reader.model_variant) != Some(variant) {
            self.clear_enhanced(cx);
            self.reader.sr.model = None;
            self.reader.sr.attempted = None;
            self.lib.reader.model_variant = variant.spec().id.to_owned();
            self.lib.reader.model_scale = 0;
            self.save();
        }
    }
    fn set_automatic(&mut self, offline: bool, on: bool) {
        if offline {
            self.lib.reader.enhance_offline = on;
        } else {
            self.lib.reader.enhance_online = on;
        }
        if on {
            self.reader.sr.loaded = false;
            self.reader.sr.attempted = None;
        }
        self.save();
    }
    pub(super) fn sharpening_rows(&self, cx: &Context<Self>) -> Div {
        let sr = &self.reader.sr;
        let t = self.theme();
        let options = &self.lib.reader;
        let selected = Variant::selected(&options.model_variant);
        let variant = selected.unwrap_or(Variant::Subpixel);
        let spec = variant.spec();
        let kind = |v: Variant| match v {
            Variant::Subpixel => "Fast, brightness only",
            Variant::X4Plus => "Photos and textures",
            Variant::Anime => "Line art",
        };
        let size = |bytes: usize| format!("{} MB", bytes.div_ceil(1 << 20));
        let mut area = column().child(setting_row(
            "Kind of picture",
            "",
            self.pick(
                cx,
                "sr-kind",
                "Kind of picture",
                Variant::ALL
                    .map(|v| (format!("sr-{}", v.spec().id), self.tr(kind(v)).to_string()))
                    .to_vec(),
                Variant::ALL.iter().position(|v| *v == variant).unwrap_or(0),
                |s, i, _, cx| {
                    s.choose_variant(Variant::ALL[i], cx);
                    s.load_model(false, None, cx);
                },
            ),
            t,
        ));
        let factors = (2..=spec.native).collect::<Vec<_>>();
        area = area.child(setting_row(
            "Size",
            "",
            self.segmented(
                cx,
                "sr-scale",
                &factors
                    .iter()
                    .map(|factor| format!("{factor}×").into())
                    .collect::<Vec<SharedString>>(),
                factors
                    .iter()
                    .position(|factor| *factor == variant.scale(options.model_scale))
                    .unwrap_or(0),
                move |s, i, _, cx| {
                    s.clear_enhanced(cx);
                    s.reader.sr.attempted = None;
                    s.lib.reader.model_scale = factors[i];
                    s.save();
                },
            ),
            t,
        ));
        if graphics_chip() {
            area = area.child(setting_row(
                "Computed by",
                "",
                self.pick(
                    cx,
                    "sr-device",
                    "Computed by",
                    vec![
                        ("sr-cpu".into(), self.tr("Processor").to_string()),
                        ("sr-gpu".into(), self.tr("Graphics chip").to_string()),
                    ],
                    usize::from(options.direct_x),
                    |s, i, _, _| {
                        s.reader.sr.attempted = None;
                        s.lib.reader.direct_x = i == 1;
                        s.save();
                    },
                ),
                t,
            ));
        }
        let book = self
            .active
            .as_ref()
            .filter(|_| self.page > 0)
            .map(|g| g.site == Site::Local || self.offline(g));
        for (offline, enabled, label, hint) in [
            (
                true,
                options.enhance_offline,
                "Sharpen every downloaded page",
                "Downloaded and local books",
            ),
            (
                false,
                options.enhance_online,
                "Sharpen every online page",
                "Online books",
            ),
        ] {
            if book.is_some_and(|current| current != offline) {
                continue;
            }
            area = area.child(setting_row(
                if book.is_some() {
                    "Sharpen every page"
                } else {
                    label
                },
                hint,
                self.switch(
                    cx,
                    format!("sr-auto-{offline}"),
                    label,
                    enabled,
                    move |s, _, _| s.set_automatic(offline, !enabled),
                ),
                t,
            ));
        }
        let mut feedback = column().w_full().min_h(px(66.));
        let working = sr.pages.active().is_some() || sr.selecting;
        if let Some(job) = sr.pages.active() {
            let (done, total) = sr.progress;
            let progress = if job.canceled() {
                "Canceling…".to_owned()
            } else if total == 0 {
                "Preparing…".to_owned()
            } else if done == total {
                "Encoding…".to_owned()
            } else {
                format!("{done} of {total} tiles")
            };
            let mut line = row()
                .w_full()
                .min_h(px(40.))
                .mt(px(12.))
                .justify_between()
                .gap(px(12.))
                .child(
                    told(progress, t)
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .whitespace_nowrap(),
                );
            if !job.canceled() {
                line = line.child(self.button(
                    cx,
                    "sr-cancel",
                    ButtonKind::Secondary,
                    "Cancel",
                    |s, _, _| s.reader.sr.pages.cancel(),
                ));
            }
            feedback = feedback
                .child(line)
                .child(progress_cells(done, total, t.accent, t));
        } else if let Some(fetch) = &sr.fetch {
            let stopped = fetch.stop.load(Ordering::Acquire);
            let mut line = row()
                .w_full()
                .min_h(px(40.))
                .mt(px(12.))
                .justify_between()
                .gap(px(12.))
                .child(
                    told(
                        if stopped {
                            "Canceling download…".to_string()
                        } else {
                            format!("{} / {}", size(fetch.bytes), size(spec.bytes))
                        },
                        t,
                    )
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .whitespace_nowrap(),
                );
            if !stopped {
                line = line.child(self.button(
                    cx,
                    "sr-cancel-fetch",
                    ButtonKind::Secondary,
                    "Cancel",
                    |s, _, _| {
                        if let Some(f) = &s.reader.sr.fetch {
                            f.stop.store(true, Ordering::Release);
                        }
                    },
                ));
            }
            feedback =
                feedback
                    .child(line)
                    .child(progress_cells(fetch.bytes, spec.bytes, t.accent, t));
        } else if sr.selecting {
            feedback = feedback.child(
                row().w_full().min_h(px(40.)).mt(px(12.)).child(
                    meta("Checking local model…", t)
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .whitespace_nowrap(),
                ),
            );
        }
        if !sr.message.is_empty() {
            feedback = feedback.child(told(sr.message.clone(), t).mt(px(8.)));
        }
        area = area
            .child(feedback)
            .child(section_title("Downloaded for this", t));
        let folder = self.model_directory();
        for choice in Variant::ALL {
            let info = choice.spec();
            let used = sr.model.as_ref().is_some_and(|m| m.variant() == choice);
            let here = folder.join(info.filename).is_file();
            let control = if used {
                heading("In use", 14.)
                    .text_color(rgb(t.accent))
                    .into_any_element()
            } else {
                self.button(
                    cx,
                    format!("sr-get-{}", info.id),
                    ButtonKind::Secondary,
                    if here { "Use" } else { "Download" },
                    move |s, _, cx| {
                        if !working {
                            s.choose_variant(choice, cx);
                            s.load_model(!here, None, cx);
                        }
                    },
                )
            };
            let ready = if here {
                format!("{}, {}", size(info.bytes), self.tr("ready"))
            } else {
                size(info.bytes)
            };
            let control = row()
                .w(px(104.))
                .min_h(px(40.))
                .justify_end()
                .child(control);
            area = area.child(setting_row(
                kind(choice),
                ready,
                control.into_any_element(),
                t,
            ));
        }
        area = area.child(setting_row(
            "Your own model file",
            "ONNX",
            self.button(
                cx,
                "sr-select",
                ButtonKind::Secondary,
                "Choose",
                |s, _, cx| s.select_model(false, cx),
            ),
            t,
        ));
        let mut actions = vec![
            MenuItem::new("sr-folder", "Choose folder…", |s, _, cx| {
                s.select_model(true, cx)
            }),
            MenuItem::new("sr-load", "Load from folder", |s, _, cx| {
                s.load_model(false, None, cx)
            }),
            MenuItem::new("sr-source", "Copy model source", move |s, _, cx| {
                s.reader.sr.message = if copy_text(spec.source, cx) {
                    "Model source link copied."
                } else {
                    "Could not copy the model link. Check the clipboard and try again."
                }
                .into();
            }),
        ];
        if sr.model.is_some() {
            actions.push(MenuItem::new("sr-unload", "Unload model", |s, _, cx| {
                s.clear_enhanced(cx);
                s.reader.sr.model = None;
                s.reader.sr.loaded = true;
            }));
        }
        if sr.pages.has_image() {
            actions.push(MenuItem::new(
                "sr-remove",
                "Remove enhanced image",
                |s, _, cx| s.clear_enhanced(cx),
            ));
        }
        area.child(
            row()
                .mt(px(12.))
                .child(self.reader_choice(cx, "sr-more", "More", actions)),
        )
        .child(meta(
            format!(
                "{} · {}× · {} · SHA-256 {} · {}",
                spec.filename,
                spec.native,
                spec.license,
                spec.sha256,
                folder.display()
            ),
            t,
        ))
    }
    pub(super) fn sharper_panel(&self, cx: &Context<Self>) -> AnyElement {
        let mut body = self.sharpening_rows(cx);
        let ready = self.active.as_ref().and_then(|g| {
            let original = self.image(g, self.page)?;
            Some(
                self.reader.sr.current(g, self.page)
                    && self.reader.sr.pages.processed(original.id).is_some(),
            )
        });
        let footer = row().flex_wrap().mt(px(22.)).gap(px(26.));
        if ready == Some(true) {
            body = body.child(
                footer
                    .child(self.button(
                        cx,
                        "sr-keep",
                        ButtonKind::Primary,
                        "Keep the sharp one",
                        |s, w, cx| {
                            s.reader.sr.preview = true;
                            s.close_reader_panel(w, cx);
                        },
                    ))
                    .child(self.button(
                        cx,
                        "sr-original",
                        ButtonKind::Quiet,
                        "Back to the original",
                        |s, w, cx| {
                            s.reader.sr.preview = false;
                            s.close_reader_panel(w, cx);
                        },
                    )),
            );
        } else if ready == Some(false)
            && self.reader.sr.model.is_some()
            && self.reader.sr.pages.active().is_none()
        {
            body = body.child(footer.child(self.button(
                cx,
                "sr-run",
                ButtonKind::Primary,
                "Sharpen this page",
                |s, _, cx| s.enhance_page(cx),
            )));
        }
        self.side_panel(cx, "A sharper picture", body)
    }
}
