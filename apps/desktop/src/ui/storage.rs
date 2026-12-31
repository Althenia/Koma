use super::*;
use koma_desktop::pictures::size_text;
use net::local;
use std::{
    cell::RefCell,
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

const PICTURE_LIMIT: &str = "picture-limit";
const LIMITS: [u64; 6] = [
    0,
    500_000_000,
    1_000_000_000,
    2_000_000_000,
    5_000_000_000,
    10_000_000_000,
];

#[derive(Default)]
struct Room {
    folder: PathBuf,
    asked: Option<Instant>,
    free: Option<u64>,
    pictures: Option<u64>,
}

#[derive(Default)]
pub(super) struct Storage {
    picking: bool,
    moving: bool,
    destination: Option<String>,
    job: Option<Arc<AtomicBool>>,
    notice: String,
    failed: bool,
    room: RefCell<Room>,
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
}

#[cfg(target_os = "macos")]
fn free_space(folder: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(folder.as_os_str().as_bytes()).ok()?;
    let mut room = std::mem::MaybeUninit::<libc::statvfs>::zeroed();
    let room = unsafe {
        if libc::statvfs(path.as_ptr(), room.as_mut_ptr()) != 0 {
            return None;
        }
        room.assume_init()
    };
    Some(u64::from(room.f_bavail) * room.f_frsize)
}

#[cfg(windows)]
fn free_space(folder: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let path: Vec<u16> = folder.as_os_str().encode_wide().chain([0]).collect();
    let mut free = 0;
    let read = unsafe {
        GetDiskFreeSpaceExW(
            path.as_ptr(),
            &mut free,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    (read != 0).then_some(free)
}

fn existing(folder: &Path) -> &Path {
    folder
        .ancestors()
        .find(|path| path.is_dir())
        .unwrap_or(folder)
}

pub(super) fn display_path(path: &str) -> String {
    #[cfg(target_os = "macos")]
    if let Some(home) = std::env::var_os("HOME")
        && let Ok(rest) = Path::new(path).strip_prefix(home)
    {
        return Path::new("~").join(rest).to_string_lossy().into_owned();
    }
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
                desk.storage.room.get_mut().asked = None;
                match result {
                    _ if moving && canceled => desk.storage_notice(
                        "Canceled. Folder unchanged. Retry to reuse completed copies.",
                        false,
                    ),
                    Ok(value) => done(desk, value, cx),
                    Err(_) if canceled => desk.storage_notice("Canceled. No books changed.", false),
                    Err(e) => desk.storage_notice(format!("{e:#}"), true),
                }
                desk.run_imports(cx);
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

    fn saving_path_allowed(&mut self, location: Location) -> bool {
        if self.protected || self.storage.busy() || self.import_running().is_some() {
            self.storage_notice(
                "Wait until Koma has finished with your files, then try again.",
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
        let copy = self.writer.copy();
        self.storage.moving = true;
        self.storage_job(
            "Copying and checking downloads…",
            cx,
            move |cancel| {
                let lib = copy.recv_blocking().map_err(|_| {
                    anyhow::anyhow!("Folder unchanged. Could not read the library. Try again.")
                })?;
                local::copy_downloads(&lib, &root().join("Downloads"), Path::new(&target), cancel)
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
                s.writer.start_over();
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
        if !self.saving_path_allowed(location) {
            return;
        }
        self.storage.picking = true;
        let selection = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(
                match location {
                    Location::Downloads => "Choose downloads folder",
                    Location::Images => "Choose image folder",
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
                        if let Some(path) = paths.pop() {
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

    fn measure_room(&self, cx: &Context<Self>) {
        let folder = self.downloads_dir();
        let mut room = self.storage.room.borrow_mut();
        if room.folder == folder
            && room
                .asked
                .is_some_and(|asked| asked.elapsed() < Duration::from_secs(10))
        {
            return;
        }
        if room.folder != folder {
            room.free = None;
        }
        room.folder.clone_from(&folder);
        room.asked = Some(Instant::now());
        let pictures = self.media.pictures.clone();
        let work =
            cx.background_spawn(async move { (free_space(existing(&folder)), pictures.size()) });
        cx.spawn(async move |this, cx| {
            let (free, pictures) = work.await;
            let _ = this.update(cx, |s, cx| {
                let room = s.storage.room.get_mut();
                if room.free != free || room.pictures != Some(pictures) {
                    room.free = free;
                    room.pictures = Some(pictures);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn apply_picture_limit(&mut self, cx: &mut Context<Self>) {
        let limit = self.lib.picture_limit;
        self.change_pictures(cx, move |pictures| pictures.set_limit(limit));
    }

    fn change_pictures(
        &mut self,
        cx: &mut Context<Self>,
        change: impl FnOnce(&koma_desktop::pictures::Pictures) + Send + 'static,
    ) {
        let pictures = self.media.pictures.clone();
        let work = cx.background_spawn(async move {
            change(&pictures);
            pictures.size()
        });
        cx.spawn(async move |this, cx| {
            let size = work.await;
            let _ = this.update(cx, |s, cx| {
                s.storage.room.get_mut().pictures = Some(size);
                cx.notify();
            });
        })
        .detach();
    }

    fn limit_name(&self, limit: u64) -> String {
        if limit == 0 {
            self.tr("Keep none").to_owned()
        } else {
            size_text(limit)
        }
    }

    pub(super) fn image_cache_rows(&self, cx: &Context<Self>) -> AnyElement {
        self.measure_room(cx);
        let t = self.theme();
        let size = self.storage.room.borrow().pictures;
        let hint = self
            .tr("{size}. Books and downloads are not part of this.")
            .replace("{size}", &size.map_or_else(|| "…".to_owned(), size_text));
        let open = self.layer_open(PICTURE_LIMIT);
        let items = LIMITS
            .into_iter()
            .map(|limit| {
                MenuItem::new(
                    format!("picture-limit-{limit}"),
                    self.limit_name(limit),
                    move |s, _, cx| {
                        s.lib.picture_limit = limit;
                        s.save();
                        s.apply_picture_limit(cx);
                    },
                )
                .on(limit == self.lib.picture_limit)
            })
            .collect();
        let limit = div()
            .relative()
            .child(self.dropdown(
                cx,
                PICTURE_LIMIT,
                self.limit_name(self.lib.picture_limit),
                open,
                |s, w, cx| s.toggle_layer(PICTURE_LIMIT, w, cx),
            ))
            .when(open, |d| {
                d.child(deferred(
                    self.popover(Some(180.), self.menu(cx, "picture-limits", items))
                        .absolute()
                        .top(px(40.))
                        .right_0(),
                ))
            });
        column()
            .w_full()
            .child(status_row(
                "pictures-cache-size",
                "Saved pictures",
                hint,
                self.button(
                    cx,
                    "empty-pictures",
                    ButtonKind::Secondary,
                    "Empty",
                    |s, _, cx| s.change_pictures(cx, |pictures| pictures.empty()),
                ),
                t,
            ))
            .child(setting_row("Largest size", "", limit.into_any_element(), t))
            .into_any_element()
    }

    fn location_row(
        &self,
        cx: &Context<Self>,
        location: Location,
        label: &'static str,
        hint: String,
        custom: bool,
    ) -> AnyElement {
        let id = match location {
            Location::Downloads => "downloads",
            Location::Images => "images",
        };
        let mut control = row()
            .w(px(if custom { 196. } else { 92. }))
            .min_h(px(40.))
            .justify_end()
            .gap(px(18.));
        if !self.storage.busy() && self.storage.destination.is_none() {
            control = control
                .when(custom, |d| {
                    d.child(self.button(
                        cx,
                        format!("storage-reset-{id}"),
                        ButtonKind::Secondary,
                        "Use default",
                        move |s, _, cx| s.save_location(location, String::new(), cx),
                    ))
                })
                .child(self.button(
                    cx,
                    format!("storage-{id}"),
                    ButtonKind::Secondary,
                    "Change",
                    move |s, _, cx| s.choose_location(location, cx),
                ));
        } else if location == Location::Downloads
            && let Some(job) = &self.storage.job
            && !job.load(Ordering::Relaxed)
        {
            control = control.child(self.button(
                cx,
                "storage-cancel",
                ButtonKind::Secondary,
                "Stop",
                |s, _, _| {
                    if let Some(job) = &s.storage.job {
                        job.store(true, Ordering::Relaxed);
                    }
                },
            ));
        }
        status_row(
            format!("storage-path-{id}"),
            label,
            hint,
            control.into_any_element(),
            self.theme(),
        )
    }

    pub(super) fn download_folder_rows(&self, cx: &Context<Self>) -> AnyElement {
        self.measure_room(cx);
        let t = self.theme();
        let folder = display_path(&self.downloads_dir().to_string_lossy());
        let hint = match self.storage.room.borrow().free {
            Some(free) => self
                .tr("{folder}, {size} free")
                .replace("{size}", &size_text(free))
                .replace("{folder}", &folder),
            None => folder,
        };
        let images = if self.lib.image_directory.is_empty() {
            root().join("Images")
        } else {
            PathBuf::from(&self.lib.image_directory)
        };
        let mut rows = column().w_full().child(self.location_row(
            cx,
            Location::Downloads,
            "Folder",
            hint,
            !self.lib.directory.is_empty(),
        ));
        if !self.storage.busy()
            && let Some(destination) = &self.storage.destination
        {
            rows = rows.child(setting_row(
                "New folder",
                self.tr("{folder}. Moving copies your books, checks every copy and keeps the old files.")
                    .replace("{folder}", &display_path(destination)),
                row()
                    .flex_wrap()
                    .gap(px(18.))
                    .child(self.button(
                        cx,
                        "storage-move",
                        ButtonKind::Primary,
                        "Copy the books too",
                        |s, _, c| s.relocate_downloads(c),
                    ))
                    .child(self.button(
                        cx,
                        "storage-switch",
                        ButtonKind::Secondary,
                        "Only new books",
                        |s, _, c| {
                            if let Some(path) = s.storage.destination.clone() {
                                s.save_location(Location::Downloads, path, c);
                            }
                        },
                    ))
                    .child(self.button(
                        cx,
                        "storage-stay",
                        ButtonKind::Secondary,
                        "Cancel",
                        |s, _, _| {
                            s.storage.destination = None;
                            s.storage_notice("Folder unchanged.", false);
                        },
                    ))
                    .into_any_element(),
                t,
            ));
        }
        rows.child(self.location_row(
            cx,
            Location::Images,
            "Pictures you save",
            display_path(&images.to_string_lossy()),
            !self.lib.image_directory.is_empty(),
        ))
        .child(
            div()
                .w_full()
                .min_h(px(39.))
                .when(!self.storage.notice.is_empty(), |d| {
                    let ink = if self.storage.failed {
                        t.coral
                    } else {
                        t.second
                    };
                    d.child(
                        told(self.storage.notice.clone(), t)
                            .id("storage-notice")
                            .w_full()
                            .when(!self.storage.failed, |d| d.truncate())
                            .role(Role::Status)
                            .py(px(10.))
                            .text_color(rgb(ink)),
                    )
                }),
        )
        .into_any_element()
    }
}
