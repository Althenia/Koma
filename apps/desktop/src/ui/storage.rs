use super::*;
use net::local;
use std::sync::atomic::{AtomicBool, Ordering};

const SOURCES_PER_PAGE: usize = 4;

#[derive(Default)]
pub(super) struct Storage {
    picking: bool,
    moving: bool,
    destination: Option<String>,
    job: Option<Arc<AtomicBool>>,
    notice: String,
    failed: bool,
    offset: usize,
}

impl Storage {
    pub(super) fn moving(&self) -> bool {
        self.moving
    }

    fn busy(&self) -> bool {
        self.picking || self.job.is_some()
    }
}

impl Drop for Storage {
    fn drop(&mut self) {
        if let Some(job) = &self.job {
            job.store(true, Ordering::Relaxed);
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Location {
    Downloads,
    Images,
    Folders,
    Archives,
}

fn display_path(path: &str) -> String {
    if let Some(unc) = path.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{unc}")
    } else {
        path.strip_prefix(r"\\?\").unwrap_or(path).to_owned()
    }
}

impl Desk {
    fn storage_notice(&mut self, text: impl Into<String>, failed: bool) {
        self.storage.failed = failed;
        self.storage.notice = text.into();
        self.status.clone_from(&self.storage.notice);
    }

    fn storage_job<T: Send + 'static>(
        &mut self,
        label: &'static str,
        cx: &mut Context<Self>,
        work: impl FnOnce(&AtomicBool) -> anyhow::Result<T> + Send + 'static,
        done: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    ) {
        if self.storage.busy() {
            self.status = "A storage operation is already running.".into();
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.storage.job = Some(cancel.clone());
        self.storage_notice(label, false);
        let job = cx.background_spawn(async move { work(&cancel) });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |desk, cx| {
                let canceled = desk
                    .storage
                    .job
                    .take()
                    .is_some_and(|job| job.load(Ordering::Relaxed));
                let moving = std::mem::take(&mut desk.storage.moving);
                match result {
                    _ if moving && canceled => desk.storage_notice(
                        "Canceled. Folder unchanged. Retry to reuse completed copies.",
                        false,
                    ),
                    Ok(value) => done(desk, value, cx),
                    Err(_) if canceled => desk.storage_notice("Canceled. No books changed.", false),
                    Err(e) => desk.storage_notice(format!("{e:#}"), true),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn copy_local(&mut self, g: Gallery, cx: &mut Context<Self>) {
        let folder = self.downloads_dir();
        self.storage_job(
            "Copying to Downloads…",
            cx,
            move |cancel| local::copy_to_downloads(&g, &folder, cancel),
            |s, saved, cx| {
                if let Some(book) = s.lib.entries.iter_mut().find(|b| b.url == saved.url) {
                    book.cover.clone_from(&saved.cover);
                    if let Some(active) = &mut s.active
                        && active.url == saved.url
                    {
                        active.cover.clone_from(&saved.cover);
                    }
                    s.invalidate();
                    s.refresh_offline();
                    s.clear_images(cx);
                    s.save();
                    s.storage_notice("Copy ready in Downloads. Original kept.", false);
                } else {
                    s.storage_notice("Copy saved in Downloads. Book no longer in Library.", false);
                }
            },
        );
    }

    fn scan_books(&mut self, paths: Vec<PathBuf>, remember: bool, cx: &mut Context<Self>) {
        self.storage_job(
            "Scanning for books…",
            cx,
            move |cancel| local::scan(&paths, cancel),
            move |s, mut scan, cx| {
                let count = scan.books.len();
                let skipped = scan.skipped;
                let error = scan.first_error.take();
                if remember {
                    let known: HashSet<_> = s.lib.scan_roots.iter().collect();
                    scan.roots.retain(|path| !known.contains(path));
                    s.lib.scan_roots.append(&mut scan.roots);
                }
                let added = scan.apply(&mut s.lib);
                if let Some(active) = &mut s.active
                    && active.site == Site::Local
                    && let Some(book) = s.lib.entries.iter().find(|b| b.url == active.url)
                {
                    active.pages = book.pages;
                    s.page = s.page.min(book.pages);
                }
                s.invalidate();
                s.refresh_offline();
                s.clear_images(cx);
                s.save();
                let mut text = format!("{count} found · {added} added to Library");
                if let Some(reason) = error {
                    text.push_str(&format!(
                        " · {skipped} skipped. {reason}. Check the source and scan again."
                    ));
                } else if count == 0 {
                    text.push_str(". Choose a folder with images or a ZIP or CBZ file.");
                }
                s.storage_notice(text, skipped > 0);
            },
        );
    }

    fn saving_path_allowed(&mut self, location: Location) -> bool {
        if self.protected || self.storage.busy() {
            self.storage_notice(
                "Recover the library or finish the current storage operation first.",
                true,
            );
            return false;
        }
        if location == Location::Downloads && self.active_downloads() != 0 {
            self.storage_notice(
                "Finish or cancel queued and paused downloads before changing folders.",
                true,
            );
            return false;
        }
        true
    }

    fn save_location(&mut self, location: Location, path: String, cx: &mut Context<Self>) {
        if !self.saving_path_allowed(location) {
            return;
        }
        if location == Location::Downloads {
            if let Err(e) = local::switch_downloads(&mut self.lib, path) {
                self.storage_notice(e.to_string(), true);
                return;
            }
            self.storage.destination = None;
            self.invalidate();
            self.refresh_offline();
            self.clear_images(cx);
        } else {
            self.lib.image_directory = path;
        }
        self.save();
        self.storage_notice("Folder updated. Existing files stayed in place.", false);
    }

    pub(super) fn reset_downloads(&mut self, cx: &mut Context<Self>) {
        if self.lib.directory.is_empty() {
            self.storage_notice("Downloads already uses the default folder.", false);
        } else {
            self.save_location(Location::Downloads, String::new(), cx);
        }
    }

    fn relocate_downloads(&mut self, cx: &mut Context<Self>) {
        if !self.saving_path_allowed(Location::Downloads) {
            return;
        }
        let Some(target) = self.storage.destination.clone() else {
            return;
        };
        let lib = self.lib.clone();
        self.storage.moving = true;
        self.storage_job(
            "Copying and checking downloads…",
            cx,
            move |cancel| {
                local::copy_downloads(
                    &lib,
                    &root().join("Downloads"),
                    std::path::Path::new(&target),
                    cancel,
                )
                .map_err(|e| {
                    anyhow::anyhow!(
                        "Folder unchanged. {e} Originals kept. Retry to reuse complete copies."
                    )
                })
            },
            |s, copy, cx| {
                if !s.saving_path_allowed(Location::Downloads) {
                    return;
                }
                if let Err(e) = copy.apply(&mut s.lib) {
                    s.storage_notice(e.to_string(), true);
                    return;
                }
                if let Some(active) = &mut s.active {
                    copy.update_book(active);
                }
                s.storage.destination = None;
                s.invalidate();
                s.refresh_offline();
                s.clear_images(cx);
                s.save();
                s.storage_notice(
                    format!(
                        "Downloads switched · {} files checked. Originals kept.",
                        copy.files
                    ),
                    false,
                );
            },
        );
    }

    fn choose_location(&mut self, location: Location, cx: &mut Context<Self>) {
        if self.storage.busy() || !self.saving_path_allowed(location) {
            return;
        }
        self.storage.picking = true;
        let selection = cx.prompt_for_paths(PathPromptOptions {
            files: location == Location::Archives,
            directories: location != Location::Archives,
            multiple: matches!(location, Location::Folders | Location::Archives),
            prompt: Some(
                match location {
                    Location::Downloads => "Choose downloads folder",
                    Location::Images => "Choose image folder",
                    Location::Folders => "Scan folders",
                    Location::Archives => "Import ZIP or CBZ",
                }
                .into(),
            ),
        });
        cx.spawn(async move |this, cx| {
            let picked = selection.await;
            let _ = this.update(cx, |s, cx| {
                s.storage.picking = false;
                match picked {
                    Ok(Ok(Some(mut paths))) if !paths.is_empty() => {
                        if matches!(location, Location::Folders | Location::Archives) {
                            s.scan_books(paths, true, cx);
                        } else if let Some(path) = paths.pop() {
                            s.storage_job(
                                "Checking folder…",
                                cx,
                                move |cancel| {
                                    let folder = local::writable_directory(&path)
                                        .map_err(|e| anyhow::anyhow!("Cannot save here. {e}"))?;
                                    anyhow::ensure!(!cancel.load(Ordering::Relaxed), "Canceled");
                                    Ok(folder)
                                },
                                move |s, folder, cx| {
                                    if location == Location::Downloads {
                                        s.storage.destination = Some(folder);
                                        s.storage_notice(
                                            "Choose what to do with existing downloads.",
                                            false,
                                        );
                                    } else {
                                        s.save_location(location, folder, cx);
                                    }
                                },
                            );
                        }
                    }
                    Ok(Ok(_)) => (),
                    _ => s.storage_notice("Could not open the file picker. Try again.", true),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn storage_settings(&self, cx: &Context<Self>) -> AnyElement {
        let t = self.theme();
        let busy = self.storage.busy();
        let roots = &self.lib.scan_roots;
        let mut panel = div()
            .flex()
            .flex_col()
            .gap_2()
            .w_full()
            .min_w_0()
            .child(heading("Storage", 18.))
            .child(meta(
                "Choose a folder for new downloads or copy your existing downloads too. Ctrl+Shift+R resets Downloads without deleting files.",
                t,
            ));
        for (location, id, label, path, custom) in [
            (
                Location::Downloads,
                "downloads",
                "Downloads",
                display_path(&self.downloads_dir().to_string_lossy()),
                !self.lib.directory.is_empty(),
            ),
            (
                Location::Images,
                "images",
                "Saved images",
                if self.lib.image_directory.is_empty() {
                    "Default".into()
                } else {
                    display_path(&self.lib.image_directory)
                },
                !self.lib.image_directory.is_empty(),
            ),
        ] {
            let mut controls = row().flex_wrap().child(label);
            if !busy && self.storage.destination.is_none() {
                controls = controls.child(self.button(
                    cx,
                    format!("storage-{id}"),
                    ButtonKind::Secondary,
                    format!("Choose {} folder", label.to_lowercase()),
                    move |s, _, cx| s.choose_location(location, cx),
                ));
                if custom {
                    controls = controls.child(self.button(
                        cx,
                        format!("storage-reset-{id}"),
                        ButtonKind::Quiet,
                        "Use default",
                        move |s, _, cx| s.save_location(location, String::new(), cx),
                    ));
                }
            }
            panel = panel
                .child(controls)
                .child(meta(path, t).w_full().truncate());
        }
        if !busy && let Some(destination) = &self.storage.destination {
            panel=panel.child(title("New downloads folder")).child(meta(display_path(destination),t))
                .child(meta("Copy and switch keeps the originals and checks every copy before switching. Switch only leaves files here and may make offline books unavailable.",t))
                .child(row().flex_wrap().child(self.button(cx,"storage-move",ButtonKind::Primary,"Copy and switch",|s,_,c|s.relocate_downloads(c)))
                    .child(self.button(cx,"storage-switch",ButtonKind::Secondary,"Switch only",|s,_,c|{
                        if let Some(path)=s.storage.destination.clone(){s.save_location(Location::Downloads,path,c);}
                    }))
                    .child(self.button(cx,"storage-stay",ButtonKind::Quiet,"Cancel",|s,_,_|{
                        s.storage.destination=None;
                        s.storage_notice("Folder unchanged.",false);
                    })));
        }
        panel = panel.child(heading("Local books", 18.).mt_2()).child(meta(
            "Each folder of images becomes a book. ZIP and CBZ files open in place. Scan again to pick up changes.",
            t,
        ));
        if let Some(job) = &self.storage.job {
            if job.load(Ordering::Relaxed) {
                panel = panel.child(meta("Canceling…", t));
            } else {
                panel = panel.child(row().child(self.button(
                    cx,
                    "storage-cancel",
                    ButtonKind::Secondary,
                    "Cancel",
                    |s, _, _| {
                        if let Some(job) = &s.storage.job {
                            job.store(true, Ordering::Relaxed);
                        }
                    },
                )));
            }
        } else if !busy {
            let mut actions = row()
                .flex_wrap()
                .child(self.button(
                    cx,
                    "storage-folders",
                    ButtonKind::Primary,
                    "Add folders",
                    |s, _, cx| s.choose_location(Location::Folders, cx),
                ))
                .child(self.button(
                    cx,
                    "storage-files",
                    ButtonKind::Secondary,
                    "Add ZIP or CBZ",
                    |s, _, cx| s.choose_location(Location::Archives, cx),
                ));
            if !roots.is_empty() {
                actions = actions.child(self.button(
                    cx,
                    "storage-rescan",
                    ButtonKind::Secondary,
                    "Scan again",
                    |s, _, cx| {
                        let paths = s.lib.scan_roots.iter().map(PathBuf::from).collect();
                        s.scan_books(paths, false, cx);
                    },
                ));
            }
            panel = panel.child(actions);
        }
        if !self.storage.notice.is_empty() {
            let tone = if self.storage.failed {
                t.danger
            } else if busy {
                t.attention
            } else {
                t.ink
            };
            panel = panel.child(meta(self.storage.notice.clone(), t).text_color(rgb(tone)));
        }
        if !roots.is_empty() {
            let start = self
                .storage
                .offset
                .min((roots.len() - 1) / SOURCES_PER_PAGE * SOURCES_PER_PAGE);
            let end = (start + SOURCES_PER_PAGE).min(roots.len());
            let mut pages = row().flex_wrap().child(meta(
                format!("Scan sources {}–{} of {}", start + 1, end, roots.len()),
                t,
            ));
            if start > 0 {
                pages = pages.child(self.button(
                    cx,
                    "storage-prev",
                    ButtonKind::Quiet,
                    "Previous",
                    move |s, _, _| s.storage.offset = start - SOURCES_PER_PAGE,
                ));
            }
            if end < roots.len() {
                pages = pages.child(self.button(
                    cx,
                    "storage-next",
                    ButtonKind::Quiet,
                    "Next",
                    move |s, _, _| s.storage.offset = end,
                ));
            }
            panel = panel.child(pages);
            for root in &roots[start..end] {
                let mut source = row().w_full().min_w_0().child(
                    meta(display_path(root), t)
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .id(format!("scan-root-{root}"))
                        .aria_label(display_path(root)),
                );
                if !busy {
                    let path = root.clone();
                    source = source.child(self.button(
                        cx,
                        format!("storage-forget-{root}"),
                        ButtonKind::Quiet,
                        "Forget source",
                        move |s, _, _| {
                            s.lib.scan_roots.retain(|r| *r != path);
                            s.save();
                            s.storage_notice("Source forgotten. Books and files kept.", false);
                        },
                    ));
                }
                panel = panel.child(source);
            }
        }
        panel.into_any_element()
    }
}
