use super::canvas::{FOOTER, HEADER};
use super::export::save_page;
use super::*;
use koma_desktop::resolution::SHARPENS;
use net::advanced::upload_for_similarity;
use std::io::Write;
#[cfg(any(windows, target_os = "macos"))]
use std::path::Path;

const APPLE: bool = cfg!(target_os = "macos");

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
    // Keep the provider's fixed quota, access and expiry messages. Never print
    // an arbitrary transport error or a temporary URL from a failed export.
    let bytes = net::original_page(g, page).map_err(|error| {
        error.downcast_ref::<&'static str>().copied().unwrap_or(
            "Original unavailable. Check access, quota and connection. No substitute was saved.",
        )
    })?;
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
        self.reader.tools_epoch == epoch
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
    pub(super) fn open_page_menu(
        &mut self,
        at: Option<Point<Pixels>>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_panel(Panel::Tools, w, cx);
        let y = if self.lib.reader.bottom_menu {
            (self.viewport.1 - if self.reader.footer { FOOTER } else { 0. } - HEADER - 8.).max(8.)
        } else {
            HEADER + 4.
        };
        self.reader.menu_at =
            at.unwrap_or_else(|| point(px((self.viewport.0 - 332.).max(8.)), px(y)));
    }
    pub(super) fn copy_picture(&mut self, cx: &mut Context<Self>) {
        let page = self.reader.selected;
        if let Some(image) = self
            .active
            .as_ref()
            .and_then(|g| self.displayed_image(g, page))
        {
            self.reader.notice = if copy_item(ClipboardItem::new_image(&image), cx) {
                "Image copied."
            } else {
                CLIPBOARD_BUSY
            }
            .into();
        }
    }
    pub(super) fn save_picture(&mut self, cx: &mut Context<Self>) {
        self.save_image(SaveKind::Displayed, self.image_folder(), cx)
    }
    fn search_with_picture(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let page = self.reader.selected;
        let Some(image) = self.active.as_ref().and_then(|g| self.image(g, page)) else {
            return;
        };
        if self.reader.exporting {
            return;
        }
        let epoch = self.reader.tools_epoch;
        self.reader.exporting = true;
        self.reader.notice = "Searching with this picture…".into();
        let job = cx.background_spawn(async move {
            let mut file = tempfile::NamedTempFile::new()?;
            file.write_all(&image.bytes)?;
            upload_for_similarity(Site::Ex, file.path())
        });
        cx.spawn_in(w, async move |view, cx| {
            let result = job.await;
            let _ = view.update_in(cx, |s, w, cx| {
                s.reader.exporting = false;
                cx.notify();
                if !s.current_tools(epoch) {
                    return;
                }
                match result {
                    Ok(hash) => s.search_picture(hash, w, cx),
                    Err(error) => s.reader.notice = error.to_string(),
                }
            });
        })
        .detach();
    }
    pub(super) fn page_menu(&self, g: &Gallery, cx: &Context<Self>) -> AnyElement {
        fn item(
            id: &'static str,
            label: &'static str,
            f: impl Fn(&mut Desk, &mut Window, &mut Context<Desk>) + 'static,
        ) -> MenuItem {
            MenuItem::new(id, label, move |s, w, cx| {
                s.close_reader_panel(w, cx);
                f(s, w, cx);
            })
        }
        let page = self.reader.selected;
        let local = g.site == Site::Local;
        let too_large = self.page_too_large(g, page);
        let loaded = !too_large && self.displayed_image(g, page).is_some();
        let free = !self.reader.exporting;
        let mut items = vec![];
        let visible = self.visible_pages(g);
        if visible.len() > 1 {
            for p in visible {
                items.push(
                    MenuItem::new(
                        format!("select-action-page-{p}"),
                        format!("{} {p}", self.tr("Page")),
                        move |s, _, _| {
                            s.reader.selected = p;
                            s.reader.tools_epoch = s.reader.tools_epoch.wrapping_add(1);
                        },
                    )
                    .on(page == p),
                );
            }
            items.push(MenuItem::rule());
        }
        let bookmarked = self.is_bookmarked(g, page);
        let mark_book = g.clone();
        items.push(
            item(
                "reader-menu-bookmark",
                if bookmarked {
                    "Remove bookmark"
                } else {
                    "Bookmark page"
                },
                move |s, _, _| s.toggle_bookmark(&mark_book, page),
            )
            .on(bookmarked),
        );
        if loaded && free {
            items.push(
                item("reader-copy", "Copy picture", |s, _, cx| s.copy_picture(cx)).key(if APPLE {
                    "⌘C"
                } else {
                    "Ctrl+C"
                }),
            );
        }
        if !local && free {
            items.push(item(
                "reader-page-link",
                "Copy link to this page",
                |s, _, cx| s.copy_link(cx),
            ));
        }
        #[cfg(windows)]
        if loaded && free {
            items.push(item("reader-share", "Share", Self::share_image));
        }
        if restore::on_device(self, g) {
            items.push(MenuItem::rule());
            items.push(item("reader-enhance", "Enhance…", |s, w, cx| {
                s.enhance_in_reader(w, cx)
            }));
            if self.restore.engine.has_masks(&g.url, page) {
                items.push(item(
                    "reader-decensor",
                    "Review and Decen…",
                    move |s, _, cx| s.open_compare(page, cx),
                ));
            } else {
                items.push(item(
                    "reader-detect",
                    "Find censored areas",
                    move |s, w, cx| s.find_censored_areas(page, w, cx),
                ));
            }
            if self.restore.engine.has_page(&g.url, page) {
                items.push(item(
                    "reader-compare",
                    "Compare with the original",
                    move |s, _, cx| s.open_compare(page, cx),
                ));
            }
        }
        items.push(MenuItem::rule());
        if loaded && free {
            items.push(
                item("reader-save", "Save picture", |s, _, cx| s.save_picture(cx)).key(if APPLE {
                    "⌘S"
                } else {
                    "Ctrl+S"
                }),
            );
            items.push(item(
                "reader-save-in",
                "Save in another folder",
                |s, _, cx| s.pick_image_folder(SaveKind::Displayed, cx),
            ));
        }
        if !local && free {
            items.push(item(
                "reader-original",
                "Save the original from the site",
                |s, _, cx| s.pick_image_folder(SaveKind::Original, cx),
            ));
        }
        if loaded && free {
            items.push(item("reader-viewer", "Open in another app", |s, _, cx| {
                s.save_image(SaveKind::Viewer, s.image_folder(), cx)
            }));
        }
        items.push(item("reader-folder", "Open image folder", |s, _, cx| {
            let folder = s.image_folder();
            if folder.is_dir() {
                cx.open_with_system(&folder);
            } else {
                s.reader.notice = "The folder is created when you save an image.".into();
            }
        }));
        items.push(MenuItem::rule());
        if SHARPENS && loaded && page == self.page {
            items.push(
                item("reader-sharpen", "Make this picture sharper", |s, w, cx| {
                    s.sharpen(w, cx)
                })
                .key("E"),
            );
        }
        if loaded && free {
            items.push(item(
                "reader-search-picture",
                "Search with this picture",
                Self::search_with_picture,
            ));
            items.push(item(
                "reader-isolate",
                "Show this picture alone",
                |s, w, cx| s.open_panel(Panel::Inspect, w, cx),
            ));
        }
        if too_large {
            items.push(item("tool-limit", "Change limit", |s, _, cx| {
                s.open_reading_settings(cx)
            }));
        }
        items.push(
            item("reader-retry", "Load this page again", move |s, _, _| {
                if let Some(g) = s.active.clone() {
                    s.retry_image(&g, page);
                }
            })
            .key("U"),
        );
        items.push(MenuItem::rule());
        items.push(
            item("tool-more", "Zoom in", |s, _, _| {
                s.zoom(s.reader.zoom * 1.2)
            })
            .key("+"),
        );
        items.push(
            item("tool-less", "Zoom out", |s, _, _| {
                s.zoom(s.reader.zoom / 1.2)
            })
            .key("−"),
        );
        items.push(item("tool-reset", "Reset zoom", |s, _, _| s.zoom(1.)).key("0"));
        items.push(
            item("reader-all-pages", "Show all pages", |s, w, cx| {
                s.open_panel(Panel::Pages, w, cx)
            })
            .key("T"),
        );
        items.push(MenuItem::rule());
        items.push(item("reader-hide", "Hide controls", |s, _, _| {
            s.reader.toggle_controls(false)
        }));
        items.push(item("reader-fullscreen", "Toggle fullscreen", |_, w, _| {
            w.toggle_fullscreen()
        }));
        for (d, id, label) in [
            (-1, "reader-book-previous", "Previous book"),
            (1, "reader-book-next", "Next book"),
        ] {
            if self.lib.adjacent_book(g, d).is_some() {
                items.push(item(id, label, move |s, w, cx| s.change_book(d, w, cx)));
            }
        }
        let panel = column()
            .child(self.menu(cx, "reader-page-menu", items))
            .child(div().px(px(18.)).child(self.watched_tags(g, cx)));
        deferred(
            anchored()
                .position(self.reader.menu_at)
                .snap_to_window_with_margin(px(8.))
                .child(self.popover(Some(320.), panel)),
        )
        .into_any_element()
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
                    .w_full()
                    .flex_none()
                    .h(px(64.))
                    .px(px(self.pad()))
                    .gap(px(24.))
                    .child(self.action(
                        cx,
                        "inspect-return",
                        ButtonKind::Quiet,
                        Icon::Back,
                        "Back",
                        |s, w, cx| {
                            s.close_reader_panel(w, cx);
                        },
                    ))
                    .child(
                        heading(format!("{} {page}", self.tr("Page")), 18.)
                            .flex_1()
                            .min_w_0()
                            .truncate(),
                    ),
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
        } else if !self.restored_pending(g, page) && self.image_failed(g, page) {
            stage = stage.child(self.button(
                cx,
                "inspect-retry",
                ButtonKind::Primary,
                "Load again",
                move |s, _, _| {
                    if let Some(g) = s.active.clone() {
                        s.retry_image(&g, page);
                    }
                },
            ));
        } else {
            stage = stage.child(
                row()
                    .w_full()
                    .min_h(px(40.))
                    .px(px(self.pad()))
                    .child(meta("Loading image…", t).truncate()),
            );
        }
        stage.into_any_element()
    }
}
