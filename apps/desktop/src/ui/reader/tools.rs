use super::export::save_page;
use super::*;
#[cfg(any(windows, target_os = "macos"))]
use std::path::Path;

#[cfg(windows)]
fn choose_viewer(path: &Path) -> bool {
    use std::os::windows::ffi::OsStrExt;
    #[repr(C)]
    struct OpenAsInfo {
        file: *const u16,
        class: *const u16,
        flags: i32,
    }
    #[link(name = "shell32")]
    unsafe extern "system" {
        fn SHOpenWithDialog(parent: *mut core::ffi::c_void, info: *const OpenAsInfo) -> i32;
    }
    let file = path
        .as_os_str()
        .encode_wide()
        .chain([0])
        .collect::<Vec<_>>();
    let info = OpenAsInfo {
        file: file.as_ptr(),
        class: std::ptr::null(),
        flags: 4,
    };
    unsafe { SHOpenWithDialog(std::ptr::null_mut(), &info) >= 0 }
}

#[cfg(target_os = "macos")]
fn choose_viewer(path: &Path) -> bool {
    std::process::Command::new("/usr/bin/open")
        .arg("-R")
        .arg(path)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SaveKind {
    Displayed,
    Viewer,
    Original,
}

fn original(g: &Gallery, page: usize) -> Result<Arc<Image>, &'static str> {
    let bytes = net::original_page(g, page).map_err(
        |_| "Original unavailable. Check access, quota and connection. No substitute was saved.",
    )?;
    let format = match ::image::guess_format(&bytes) {
        Ok(::image::ImageFormat::Png) => ImageFormat::Png,
        Ok(::image::ImageFormat::Jpeg) => ImageFormat::Jpeg,
        Ok(::image::ImageFormat::Gif) => ImageFormat::Gif,
        Ok(::image::ImageFormat::WebP) => ImageFormat::Webp,
        _ => return Err("Unsupported original image format. Nothing saved."),
    };
    Ok(Arc::new(Image::from_bytes(format, bytes)))
}

impl Desk {
    fn image_folder(&self) -> PathBuf {
        if self.lib.image_directory.is_empty() {
            root().join("Images")
        } else {
            PathBuf::from(&self.lib.image_directory)
        }
    }
    fn current_tools(&self, epoch: u64) -> bool {
        self.reader.panel == Panel::Tools
            && self.reader.tools_epoch == epoch
            && self.page > 0
            && self.reader_visible()
            && !self.lock.locked()
    }
    fn pick_image_folder(&mut self, kind: SaveKind, cx: &mut Context<Self>) {
        if self.reader.exporting {
            return;
        }
        let epoch = self.reader.tools_epoch;
        self.reader.exporting = true;
        self.reader.notice.clear();
        let selection = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Save this page in…".into()),
        });
        cx.spawn(async move |view, cx| {
            let result = selection.await;
            let _ = view.update(cx, |s, cx| {
                s.reader.exporting = false;
                cx.notify();
                if !s.current_tools(epoch) {
                    return;
                }
                match result {
                    Ok(Ok(Some(paths))) if paths.len() == 1 => {
                        s.save_image(kind, paths[0].clone(), cx)
                    }
                    Ok(Ok(_)) => (),
                    _ => s.reader.notice = "Could not open the folder picker. Try again.".into(),
                }
            });
        })
        .detach();
    }
    fn save_image(&mut self, kind: SaveKind, folder: PathBuf, cx: &mut Context<Self>) {
        let epoch = self.reader.tools_epoch;
        if self.reader.exporting || !self.current_tools(epoch) {
            return;
        }
        let page = self.reader.selected;
        let Some(g) = self.active.clone() else {
            return;
        };
        let displayed = (kind != SaveKind::Original)
            .then(|| self.displayed_image(&g, page))
            .flatten();
        self.reader.exporting = true;
        self.reader.notice = format!("Saving page {page}…");
        let job = cx.background_spawn(async move {
            let image = if kind == SaveKind::Original {
                original(&g, page)?
            } else {
                displayed.ok_or("Page unavailable. Retry the image first.")?
            };
            save_page(
                &folder,
                page,
                image.id,
                &image.bytes,
                image.format.extension(),
            )
            .map_err(|error| match error.kind() {
                std::io::ErrorKind::AlreadyExists => {
                    "A different file already has that name. Choose another folder."
                }
                std::io::ErrorKind::PermissionDenied => {
                    "Access denied. Use Save in… to choose a writable folder."
                }
                _ => "Could not save this page. Check free space or choose another folder.",
            })
        });
        cx.spawn(async move |view, cx| {
            let result = job.await;
            let _ = view.update(cx, |s, cx| {
                s.reader.exporting = false;
                cx.notify();
                if !s.current_tools(epoch) {
                    return;
                }
                s.reader.notice = match result {
                    #[cfg(any(windows, target_os = "macos"))]
                    Ok(path) if kind == SaveKind::Viewer && !choose_viewer(&path) => {
                        "Image saved. No viewer selected or available.".into()
                    }
                    Ok(_) => format!("Page {page} saved."),
                    Err(error) => error.into(),
                };
            });
        })
        .detach();
    }
    #[cfg(windows)]
    fn share_image(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let epoch = self.reader.tools_epoch;
        if self.reader.exporting || !self.current_tools(epoch) {
            return;
        }
        let page = self.reader.selected;
        let Some(image) = self
            .active
            .as_ref()
            .and_then(|g| self.displayed_image(g, page))
        else {
            return;
        };
        self.reader.exporting = true;
        self.reader.share = None;
        self.reader.notice = format!("Preparing page {page}…");
        cx.spawn_in(w, async move |view, cx| {
            let bitmap = share::bitmap(&image.bytes).await;
            let _ = view.update_in(cx, |s, w, cx| {
                s.reader.exporting = false;
                cx.notify();
                if !s.current_tools(epoch) || !w.is_window_active() {
                    return;
                }
                match bitmap.and_then(|data| share::show(w, data, page)) {
                    Ok(share) => {
                        s.reader.share = Some(share);
                        s.reader.notice.clear();
                    }
                    Err(_) => {
                        s.reader.notice =
                            "Windows Share is unavailable. Copy or save the page instead.".into()
                    }
                }
            });
        })
        .detach();
    }
    fn copy_link(&mut self, cx: &mut Context<Self>) {
        let Some(g) = self.active.clone().filter(|g| g.site != Site::Local) else {
            return;
        };
        let page = self.reader.selected;
        let epoch = self.reader.tools_epoch;
        if self.reader.exporting {
            return;
        }
        self.reader.exporting = true;
        self.reader.notice = "Looking up the page link…".into();
        let job = cx.background_spawn(async move { net::page_link(&g, page) });
        cx.spawn(async move |view, cx| {
            let result = job.await;
            let _ = view.update(cx, |s, cx| {
                s.reader.exporting = false;
                cx.notify();
                if !s.current_tools(epoch) {
                    return;
                }
                s.reader.notice = match result {
                    Ok(link) => {
                        let link = link.split(['?', '#']).next().unwrap_or_default();
                        if copy_text(link, cx) {
                            "Page link copied."
                        } else {
                            CLIPBOARD_BUSY
                        }
                        .into()
                    }
                    Err(_) => {
                        "No page link available. Check your connection and gallery access.".into()
                    }
                };
            });
        })
        .detach();
    }
    pub(super) fn inspect_page(&self, g: &Gallery, cx: &Context<Self>) -> AnyElement {
        let t = self.theme();
        let page = self.reader.selected;
        let mut stage = column()
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgb(t.reader))
            .child(
                row()
                    .bg(rgb(t.surface_1))
                    .p(px(8.))
                    .child(self.button(
                        cx,
                        "inspect-return",
                        ButtonKind::Secondary,
                        "Return to reader · Esc",
                        |s, w, cx| {
                            s.close_reader_panel(w, cx);
                        },
                    ))
                    .child(heading(format!("Page {page}"), 14.)),
            );
        if let Some(image) = self.displayed_image(g, page) {
            stage = stage.child(
                div().flex_1().min_h_0().child(
                    img(image)
                        .size_full()
                        .object_fit(ObjectFit::Contain)
                        .opacity(f32::from(self.lib.reader.brightness.clamp(20, 100)) / 100.),
                ),
            );
        } else if self.image_failed(g, page) {
            stage = stage.child(self.button(
                cx,
                "inspect-retry",
                ButtonKind::Secondary,
                "Retry image",
                move |s, _, _| {
                    if let Some(g) = s.active.clone() {
                        s.retry_image(&g, page);
                    }
                },
            ));
        } else {
            stage = stage.child(div().bg(rgb(t.surface)).child(meta("Loading image…", t)));
        }
        stage.into_any_element()
    }
    pub(super) fn page_tools(&self, g: &Gallery, cx: &Context<Self>) -> AnyElement {
        let t = self.theme();
        let page = self.reader.selected;
        let mut buttons = row().flex_wrap();
        if !self.reader.exporting {
            let pages = self.visible_pages(g);
            if pages.len() > 1 {
                for p in pages {
                    buttons = buttons.child(self.button(
                        cx,
                        format!("select-action-page-{p}"),
                        super::controls::chosen(page == p),
                        format!("Page {p}"),
                        move |s, _, _| {
                            s.reader.selected = p;
                            s.reader.tools_epoch = s.reader.tools_epoch.wrapping_add(1);
                            #[cfg(windows)]
                            {
                                s.reader.share = None;
                            }
                            s.reader.notice.clear();
                        },
                    ));
                }
            }
            if self.page_too_large(g, page) {
                buttons = buttons.child(self.button(
                    cx,
                    "tool-limit",
                    ButtonKind::Secondary,
                    "Change display limit",
                    |s, w, cx| s.open_panel(Panel::Options, w, cx),
                ));
            } else if self.image(g, page).is_some() {
                buttons = buttons
                    .child(self.button(
                        cx,
                        "reader-isolate",
                        ButtonKind::Secondary,
                        "Inspect image",
                        |s, w, cx| s.open_panel(Panel::Inspect, w, cx),
                    ))
                    .child(self.button(
                        cx,
                        "reader-save",
                        ButtonKind::Secondary,
                        "Save image",
                        |s, _, cx| s.save_image(SaveKind::Displayed, s.image_folder(), cx),
                    ))
                    .child(self.button(
                        cx,
                        "reader-save-in",
                        ButtonKind::Secondary,
                        "Save in…",
                        |s, _, cx| s.pick_image_folder(SaveKind::Displayed, cx),
                    ))
                    .child(self.button(
                        cx,
                        "reader-viewer",
                        ButtonKind::Secondary,
                        "Save and open with…",
                        |s, _, cx| s.save_image(SaveKind::Viewer, s.image_folder(), cx),
                    ))
                    .child(self.button(
                        cx,
                        "reader-copy",
                        ButtonKind::Secondary,
                        "Copy image",
                        move |s, _, cx| {
                            if let Some(g) = &s.active
                                && let Some(image) = s.displayed_image(g, page)
                            {
                                s.reader.notice =
                                    if copy_item(ClipboardItem::new_image(&image), cx) {
                                        "Image copied."
                                    } else {
                                        CLIPBOARD_BUSY
                                    }
                                    .into();
                            }
                        },
                    ));
                #[cfg(windows)]
                {
                    buttons = buttons.child(self.button(
                        cx,
                        "reader-share",
                        ButtonKind::Secondary,
                        "Share image…",
                        Self::share_image,
                    ));
                }
            } else if self.image_failed(g, page) {
                buttons = buttons.child(self.button(
                    cx,
                    "reader-retry",
                    ButtonKind::Secondary,
                    "Retry image",
                    move |s, _, _| {
                        if let Some(g) = s.active.clone() {
                            s.retry_image(&g, page);
                        }
                    },
                ));
            } else {
                buttons = buttons.child(meta("Loading image…", t));
            }
            if g.site != Site::Local {
                buttons = buttons
                    .child(self.button(
                        cx,
                        "reader-page-link",
                        ButtonKind::Secondary,
                        "Copy page link",
                        |s, _, cx| s.copy_link(cx),
                    ))
                    .child(self.button(
                        cx,
                        "reader-original",
                        ButtonKind::Secondary,
                        "Save original online image in…",
                        |s, _, cx| s.pick_image_folder(SaveKind::Original, cx),
                    ));
            }
        }
        buttons = buttons.child(self.button(
            cx,
            "reader-folder",
            ButtonKind::Quiet,
            "Open image folder",
            |s, _, cx| {
                let folder = s.image_folder();
                if folder.is_dir() {
                    cx.open_with_system(&folder);
                } else {
                    s.reader.notice = "The folder is created when you save an image.".into();
                }
            },
        ));
        let mut nav = row()
            .flex_wrap()
            .child(self.button(
                cx,
                "reader-fullscreen",
                ButtonKind::Secondary,
                "Toggle fullscreen",
                |s, w, cx| {
                    s.close_reader_panel(w, cx);
                    w.toggle_fullscreen();
                },
            ))
            .child(
                self.icon_button(cx, "tool-less", Icon::Minus, "Zoom out", |s, _, _| {
                    s.zoom(s.reader.zoom / 1.2)
                }),
            )
            .child(self.button(
                cx,
                "tool-reset",
                ButtonKind::Quiet,
                format!("{:.0}%", self.reader.zoom * 100.),
                |s, _, _| s.zoom(1.),
            ))
            .child(
                self.icon_button(cx, "tool-more", Icon::Plus, "Zoom in", |s, _, _| {
                    s.zoom(s.reader.zoom * 1.2)
                }),
            );
        for (d, label) in [(-1, "Previous book"), (1, "Next book")] {
            if self.lib.adjacent_book(g, d).is_some() {
                nav = nav.child(self.button(
                    cx,
                    format!("reader-book-{d}"),
                    ButtonKind::Secondary,
                    label,
                    move |s, w, cx| s.change_book(d, w, cx),
                ));
            }
        }
        let gestures = "Right-click a page or press Shift+F10 for actions. Drag to pan. Use Ctrl and drag or double-tap and drag to zoom when enabled.";
        column()
            .gap(px(12.))
            .child(buttons)
            .child(nav)
            .child(self.button(
                cx,
                "page-shortcuts",
                ButtonKind::Secondary,
                "Keyboard and mouse shortcuts",
                |s, w, cx| s.open_panel(Panel::Bindings, w, cx),
            ))
            .child(meta(gestures, t))
            .when(page == self.page && !self.page_too_large(g, page), |d| {
                d.child(self.enhancement_controls(cx))
            })
            .child(self.watched_tags(g, cx))
            .into_any_element()
    }
}
