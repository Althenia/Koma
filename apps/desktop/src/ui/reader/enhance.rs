use super::*;
use koma_desktop::resolution::{Enhancement, Model, Variant, auto_enhance};
use std::sync::atomic::{AtomicBool, Ordering};
use ureq::{
    Agent,
    tls::{RootCerts, TlsConfig, TlsProvider},
};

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
        .tls_config(
            TlsConfig::builder()
                .provider(TlsProvider::NativeTls)
                .root_certs(RootCerts::PlatformVerifier)
                .build(),
        )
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
        if self.reader.sr.selecting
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
        let direct_x = self.lib.reader.direct_x;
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
                    "DirectX could not process this image. Select CPU and try again.".into()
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
    pub(super) fn enhancement_controls(&self, cx: &Context<Self>) -> AnyElement {
        let sr = &self.reader.sr;
        let t = self.theme();
        let options = &self.lib.reader;
        let selected = Variant::selected(&options.model_variant);
        let variant = selected.unwrap_or(Variant::Subpixel);
        let spec = variant.spec();
        let mut area = column().gap(px(8.)).child(heading("Super-resolution", 18.));
        if !sr.message.is_empty() {
            area = area.child(meta(sr.message.clone(), t));
        }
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
            let mut line = row().child(meta(progress, t));
            if !job.canceled() {
                line = line.child(self.button(
                    cx,
                    "sr-cancel",
                    ButtonKind::Secondary,
                    "Cancel",
                    |s, _, _| s.reader.sr.pages.cancel(),
                ));
            }
            return area
                .child(line)
                .child(meter(done, total, t))
                .into_any_element();
        }
        if sr.selecting {
            if let Some(fetch) = &sr.fetch {
                let bytes = fetch.bytes;
                let stopped = fetch.stop.load(Ordering::Acquire);
                let mut line = row().child(meta(
                    if stopped {
                        "Canceling download…".into()
                    } else {
                        format!(
                            "Downloading {} · {} / {} KiB",
                            spec.name,
                            bytes / 1024,
                            spec.bytes.div_ceil(1024)
                        )
                    },
                    t,
                ));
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
                return area
                    .child(line)
                    .child(meter(bytes, spec.bytes, t))
                    .into_any_element();
            }
            return area
                .child(meta("Checking local model…", t))
                .into_any_element();
        }
        let mut models = row().flex_wrap();
        for choice in Variant::ALL {
            let info = choice.spec();
            models = models.child(self.button(
                cx,
                format!("sr-{}", info.id),
                super::controls::chosen(selected == Some(choice)),
                info.name,
                move |s, _, cx| {
                    s.clear_enhanced(cx);
                    s.reader.sr.model = None;
                    s.reader.sr.attempted = None;
                    s.lib.reader.model_variant = choice.spec().id.to_owned();
                    s.lib.reader.model_scale = 0;
                    s.save();
                    s.load_model(false, None, cx);
                },
            ));
        }
        area = area.child(models);
        if selected.is_none() {
            return area
                .child(meta("Unknown model. Choose a listed variant.", t))
                .into_any_element();
        }
        let mut scale = row().flex_wrap().child(meta("Output size", t));
        for factor in 2..=spec.native {
            scale = scale.child(self.button(
                cx,
                format!("sr-scale-{factor}"),
                super::controls::chosen(factor == variant.scale(options.model_scale)),
                format!("{factor}×"),
                move |s, _, cx| {
                    s.clear_enhanced(cx);
                    s.reader.sr.attempted = None;
                    s.lib.reader.model_scale = factor;
                    s.save();
                },
            ));
        }
        let mut automatic = row().flex_wrap().child(meta("Enhance automatically", t));
        for (local, enabled, label) in [
            (true, options.enhance_offline, "Local and downloaded"),
            (false, options.enhance_online, "Online"),
        ] {
            automatic = automatic.child(self.button(
                cx,
                format!("sr-auto-{local}"),
                super::controls::chosen(enabled),
                label,
                move |s, _, _| {
                    if local {
                        s.lib.reader.enhance_offline = !enabled;
                    } else {
                        s.lib.reader.enhance_online = !enabled;
                    }
                    if !enabled {
                        s.reader.sr.loaded = false;
                        s.reader.sr.attempted = None;
                    }
                    s.save();
                },
            ));
        }
        let directory = self.model_directory();
        area = area
            .child(scale)
            .child(automatic)
            .child(meta(
                format!(
                    "{} · {} KiB · {}× native",
                    spec.filename,
                    spec.bytes.div_ceil(1024),
                    spec.native
                ),
                t,
            ))
            .child(meta(spec.license, t))
            .child(meta(
                match variant {
                    Variant::Subpixel => "Fast luminance enhancement. Download from GitHub.",
                    Variant::X4Plus => {
                        "For detailed photos and textures. Download from Hugging Face."
                    }
                    Variant::Anime => "For illustrations and line art. Download from Hugging Face.",
                },
                t,
            ))
            .child(meta(format!("SHA-256 · {}", spec.sha256), t))
            .child(meta(format!("Folder · {}", directory.display()), t));
        let mut actions = row()
            .flex_wrap()
            .child(self.button(
                cx,
                "sr-folder",
                ButtonKind::Secondary,
                "Choose folder…",
                |s, _, cx| s.select_model(true, cx),
            ))
            .child(self.button(
                cx,
                "sr-source",
                ButtonKind::Quiet,
                "Copy model source",
                move |s, _, cx| {
                    s.reader.sr.message = if copy_text(spec.source, cx) {
                        "Model source link copied."
                    } else {
                        "Could not copy the model link. Check the clipboard and try again."
                    }
                    .into();
                },
            ));
        if sr.model.as_ref().is_none_or(|m| m.variant() != variant) {
            actions = actions
                .child(self.button(
                    cx,
                    "sr-download",
                    ButtonKind::Secondary,
                    "Download model",
                    |s, _, cx| s.load_model(true, None, cx),
                ))
                .child(self.button(
                    cx,
                    "sr-load",
                    ButtonKind::Secondary,
                    "Load from folder",
                    |s, _, cx| s.load_model(false, None, cx),
                ))
                .child(self.button(
                    cx,
                    "sr-select",
                    ButtonKind::Secondary,
                    "Open local model…",
                    |s, _, cx| s.select_model(false, cx),
                ));
        } else {
            for (gpu, label) in [(false, "CPU"), (true, "DirectX GPU")] {
                actions = actions.child(self.button(
                    cx,
                    if gpu { "sr-gpu" } else { "sr-cpu" },
                    if self.lib.reader.direct_x == gpu {
                        ButtonKind::Selected
                    } else {
                        ButtonKind::Quiet
                    },
                    label,
                    move |s, _, _| {
                        s.reader.sr.attempted = None;
                        s.lib.reader.direct_x = gpu;
                        s.save();
                    },
                ));
            }
            if self.page > 0
                && let Some(g) = &self.active
                && let Some(image) = self.image(g, self.page)
            {
                actions = actions.child(self.button(
                    cx,
                    "sr-run",
                    ButtonKind::Secondary,
                    format!("Enhance page {}", self.page),
                    |s, _, cx| s.enhance_page(cx),
                ));
                if sr.current(g, self.page) && sr.pages.processed(image.id).is_some() {
                    actions = actions.child(self.button(
                        cx,
                        "sr-preview",
                        ButtonKind::Secondary,
                        if sr.preview {
                            "Show original"
                        } else {
                            "Show enhanced"
                        },
                        |s, _, _| s.reader.sr.preview = !s.reader.sr.preview,
                    ));
                }
            }
            if sr.pages.has_image() {
                actions = actions.child(self.button(
                    cx,
                    "sr-remove",
                    ButtonKind::Quiet,
                    "Remove enhanced image",
                    |s, _, cx| s.clear_enhanced(cx),
                ));
            }
            actions = actions.child(self.button(
                cx,
                "sr-unload",
                ButtonKind::Quiet,
                "Unload model",
                |s, _, cx| {
                    s.clear_enhanced(cx);
                    s.reader.sr.model = None;
                    s.reader.sr.loaded = true;
                },
            ));
        }
        area.child(actions).into_any_element()
    }
}
