//! Local page restoration in the app: the enhance sheet, first-use setup, jobs, the comparison
//! view with its mask editor, Settings and the enhanced pages the reader shows.

use super::*;
use koma_desktop::restore::{Fault, Feature, pipeline::Failure};
use koma_desktop::{
    pictures::size_text,
    restore_lens::Tickets,
    restore_plan::{self as plan, Target},
};
use koma_restore::{Defaults, Op, Recipe};

mod compare;
mod engine;
mod jobs;
mod preferences;
mod setup;
mod sheet;

use engine::Request;

/// Remembered between launches.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
struct Saved {
    #[serde(default)]
    defaults: Defaults,
    /// Books a person switched back to their original pages while results exist.
    #[serde(default)]
    originals: Vec<String>,
}

/// Where the enhance sheet stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Seat {
    /// Beside the page in the reader.
    Reader,
    /// Over book details or the library.
    Layer,
}

pub(super) struct Sheet {
    target: Target,
    books: Vec<Gallery>,
    recipe: Recipe,
    seat: Seat,
    customize: bool,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum AiSection {
    #[default]
    Books,
    Processing,
    Completed,
}

type PageImage = (String, Option<Arc<Image>>);

pub(super) struct Restoration {
    section: AiSection,
    saved: Saved,
    pub(super) engine: engine::Engine,
    sheet: Option<Sheet>,
    pub(super) compare: Option<compare::Compare>,
    setup_open: bool,
    setup_notices: bool,
    /// Accepted results loaded for the reader, by book and page.
    shown: HashMap<(String, usize), PageImage>,
    loading: HashMap<(String, usize), String>,
    tickets: Tickets,
    notice: String,
    /// Books picked on a library shelf for enhancing together, with the shelf they belong to.
    picked: Vec<String>,
    picked_tab: usize,
    anchor: Option<usize>,
    /// Steps the last request needs installed.
    wanted: Vec<Feature>,
    watching: bool,
    applying: Option<u64>,
    /// The page last reported as on screen.
    visible: Option<(String, usize)>,
}

fn saved_path() -> PathBuf {
    root().join("Restoration").join("preferences.json")
}

impl Restoration {
    pub(super) fn new() -> Self {
        let saved = std::fs::read(saved_path())
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        Self {
            saved,
            engine: engine::Engine::default(),
            section: AiSection::default(),
            sheet: None,
            compare: None,
            setup_open: false,
            setup_notices: false,
            shown: HashMap::new(),
            loading: HashMap::new(),
            tickets: Tickets::default(),
            notice: String::new(),
            picked: vec![],
            picked_tab: 0,
            anchor: None,
            wanted: vec![],
            watching: false,
            applying: None,
            visible: None,
        }
    }
    /// Whether the reader shows a book's accepted results.
    pub(super) fn enhanced(&self, book: &str) -> bool {
        !self.saved.originals.iter().any(|b| b == book)
    }
}

/// Pages that live on this device can be enhanced; online pages are never sent anywhere.
pub(super) fn on_device(desk: &Desk, g: &Gallery) -> bool {
    g.pages > 0 && (g.site == Site::Local || desk.offline(g))
}

impl Desk {
    fn save_restoration(&self, cx: &mut App) {
        let saved = self.restore.saved.clone();
        cx.background_spawn(async move {
            let path = saved_path();
            if let Some(folder) = path.parent()
                && std::fs::create_dir_all(folder).is_ok()
                && let Ok(bytes) = serde_json::to_vec_pretty(&saved)
            {
                let _ = koma_restore::store::write_atomic(&path, &bytes);
            }
        })
        .detach();
    }

    /// A page-menu detection is intentionally independent of the book's saved recipe.
    pub(super) fn find_censored_areas(
        &mut self,
        page: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.enhance_in_reader(w, cx);
        if let Some(sheet) = &mut self.restore.sheet {
            sheet.recipe = Recipe::detect_only();
            sheet.target = Target::Page(page);
        }
    }

    /// A shortcut for the entire book, never a change to its saved defaults.
    pub(super) fn decensor_book(&mut self, book: &Gallery, w: &mut Window, cx: &mut Context<Self>) {
        self.start_decensor(book, Seat::Layer, w, cx);
    }

    pub(super) fn decensor_in_reader(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(book) = self.active.clone() {
            self.start_decensor(&book, Seat::Reader, w, cx);
        }
    }

    fn start_decensor(
        &mut self,
        book: &Gallery,
        seat: Seat,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let snap = &self.restore.engine.snapshot;
        let warning = if !on_device(self, book) {
            Some("Download this book first. Only pages on this device are enhanced.".to_owned())
        } else {
            snap.unsupported
                .as_ref()
                .or(snap.blocker.as_ref())
                .map(|fault| self.fault_text(fault))
        };
        if let Some(warning) = warning {
            if seat == Seat::Reader {
                self.reader.notice = warning;
            } else {
                self.status = warning;
            }
            return;
        }
        self.restore.engine.wake();
        self.queue_pages(
            vec![(book.clone(), Target::Book.pages(book.pages))],
            Recipe::decensor_book(),
            true,
            seat,
            w,
            cx,
        );
    }

    pub(super) fn show_processing(&mut self) {
        self.restore.section = AiSection::Processing;
    }

    pub(super) fn decen_books(
        &mut self,
        books: Vec<Gallery>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if books.is_empty() || books.iter().any(|book| !on_device(self, book)) {
            self.status =
                "Download these books first. Only pages on this device are enhanced.".into();
            return false;
        }
        let snap = &self.restore.engine.snapshot;
        if let Some(fault) = snap.unsupported.as_ref().or(snap.blocker.as_ref()) {
            self.status = self.fault_text(fault);
            return false;
        }
        let books = books
            .into_iter()
            .map(|book| {
                let pages = Target::Book.pages(book.pages);
                (book, pages)
            })
            .collect();
        self.restore.engine.wake();
        self.queue_pages(books, Recipe::decensor_book(), true, Seat::Layer, w, cx);
        true
    }

    fn use_previews(&mut self, id: u64, cx: &mut Context<Self>) {
        if self.restore.applying.is_some() {
            return;
        }
        let engine = &self.restore.engine;
        let Some(batch) = engine.snapshot.batches.iter().find(|b| b.id == id) else {
            return;
        };
        let book = batch.book.clone();
        let expected = batch.unused;
        let Some(pipeline) = engine.exporter() else {
            self.status = failure_text(Failure::Storage).into();
            return;
        };
        self.restore.applying = Some(id);
        self.status = "Applying previews…".into();
        let task = cx.background_spawn(async move { pipeline.use_previews(id, expected) });
        cx.spawn(async move |view, cx| {
            let result = task.await;
            let _ = view.update(cx, |s, cx| {
                s.restore.applying = None;
                s.status = match result {
                    Ok(()) => {
                        s.forget_restored(cx);
                        s.show_enhanced(&book, true, cx);
                        "Previews applied. Previous choices were kept."
                    }
                    Err(Failure::SourceChanged) => "The page changed. Find censored areas again.",
                    Err(Failure::ModelOutput) => "The result file is missing. Run the page again.",
                    Err(failure) => failure_text(failure),
                }
                .into();
                cx.notify();
            });
        })
        .detach();
    }

    /// Opens the enhance sheet for pages of the open book, beside the reader.
    pub(super) fn enhance_in_reader(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(g) = self.active.clone() else {
            return;
        };
        if !on_device(self, &g) {
            self.reader.notice =
                "Download this book first. Only pages on this device are enhanced.".into();
            return;
        }
        let pages = self.screen_pages(&g, self.page);
        let target = match (pages.first(), pages.last()) {
            (Some(a), Some(b)) if a != b => Target::Range(*a.min(b), *a.max(b)),
            _ => Target::Page(self.page),
        };
        let recipe = self.restore.saved.defaults.for_book(&g.url).clone();
        self.restore.notice.clear();
        self.restore.engine.wake();
        self.restore.sheet = Some(Sheet {
            target,
            books: vec![g],
            recipe,
            seat: Seat::Reader,
            customize: false,
        });
        self.open_enhance_panel(w, cx);
    }

    /// Opens the enhance sheet for whole books, from details or a library selection.
    pub(super) fn enhance_books(&mut self, books: Vec<Gallery>, cx: &mut Context<Self>) {
        let books: Vec<_> = books.into_iter().filter(|g| on_device(self, g)).collect();
        if books.is_empty() {
            self.status =
                "Download these books first. Only pages on this device are enhanced.".into();
            return;
        }
        let recipe = if let [g] = books.as_slice() {
            self.restore.saved.defaults.for_book(&g.url).clone()
        } else {
            self.restore.saved.defaults.recipe.clone()
        };
        self.restore.engine.wake();
        self.restore.notice.clear();
        let target = if books.len() == 1 {
            Target::Book
        } else {
            Target::Books(books.iter().map(|g| g.url.clone()).collect())
        };
        self.restore.sheet = Some(Sheet {
            target,
            books,
            recipe,
            seat: Seat::Layer,
            customize: false,
        });
        cx.notify();
    }

    /// Esc closes the topmost restoration layer. Returns whether one was open.
    pub(super) fn close_restoration(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.restore.setup_open {
            self.restore.setup_open = false;
        } else if self
            .restore
            .sheet
            .as_ref()
            .is_some_and(|s| s.seat == Seat::Layer)
        {
            self.restore.sheet = None;
        } else if self.restore.compare.is_some() {
            self.close_compare(cx);
        } else if !self.restore.picked.is_empty() {
            self.clear_picked();
        } else {
            return false;
        }
        self.focus.focus(w, cx);
        cx.notify();
        true
    }

    /// The recipe as it can run here: without rebuilding when this computer can't rebuild.
    pub(super) fn runnable(&self, recipe: &Recipe) -> Recipe {
        plan::runnable(recipe, self.restore.engine.snapshot.blocker.is_none())
    }

    /// Queues the sheet's pages and, on first use, sets the runtime up first. The job starts
    /// by itself once setup is done.
    fn run_sheet(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(sheet) = self.restore.sheet.take() else {
            return;
        };
        let books: Vec<_> = sheet
            .books
            .iter()
            .map(|g| (g.clone(), sheet.target.pages(g.pages)))
            .filter(|(_, pages)| !pages.is_empty())
            .collect();
        if books.is_empty() || !self.sheet_runnable(&sheet) {
            self.restore.sheet = Some(sheet);
            return;
        }
        self.queue_pages(
            books,
            self.runnable(&sheet.recipe),
            matches!(sheet.target, Target::Book | Target::Books(_))
                && sheet.recipe == Recipe::decensor_book(),
            sheet.seat,
            w,
            cx,
        );
    }

    fn queue_pages(
        &mut self,
        books: Vec<(Gallery, Vec<usize>)>,
        recipe: Recipe,
        automatic: bool,
        seat: Seat,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let visible = (seat == Seat::Reader)
            .then(|| self.active.as_ref().map(|g| (g.url.clone(), self.page)))
            .flatten();
        let features = plan::features(&recipe);
        if !self.restore.engine.snapshot.ready_for(&features) {
            self.restore.wanted = features.clone();
            self.restore.engine.send(Request::Provision(features));
            self.restore.setup_open = true;
        }
        self.show_processing();
        if automatic {
            for (g, _) in &books {
                self.restore.saved.originals.retain(|url| url != &g.url);
            }
            self.save_restoration(cx);
        }
        self.restore.engine.send(Request::Enqueue {
            automatic,
            books,
            recipe,
            visible,
        });
        if seat == Seat::Reader {
            self.close_reader_panel(w, cx);
            self.reader.notice = "Queued. Your originals stay as they are.".into();
        } else {
            self.clear_picked();
            self.status = "Queued. Your originals stay as they are.".into();
        }
        cx.notify();
    }

    fn remember_for_book(&mut self, cx: &mut Context<Self>) {
        let Some(sheet) = &self.restore.sheet else {
            return;
        };
        let recipe = sheet.recipe.clone();
        for g in &sheet.books {
            self.restore.saved.defaults.set_book(&g.url, recipe.clone());
        }
        self.restore.notice = "Remembered for this book.".into();
        self.save_restoration(cx);
    }

    fn make_default(&mut self, cx: &mut Context<Self>) {
        let Some(sheet) = &self.restore.sheet else {
            return;
        };
        self.restore.saved.defaults.recipe = sheet.recipe.clone();
        self.restore.notice = "Used for every book without its own recipe.".into();
        self.save_restoration(cx);
    }

    /// Switches a book between its accepted results and its originals. Page order, spreads,
    /// direction, bookmarks, position and history stay as they are: only the pictures change.
    pub(super) fn show_enhanced(&mut self, book: &str, on: bool, cx: &mut Context<Self>) {
        let originals = &mut self.restore.saved.originals;
        originals.retain(|b| b != book);
        if !on {
            originals.push(book.to_owned());
        }
        self.save_restoration(cx);
        cx.notify();
    }

    // A spread has two independent requests. Comparison and prefetch must not invalidate either.
    pub(super) fn restored_image(&self, g: &Gallery, page: usize) -> Option<Arc<Image>> {
        if !self.restore.enhanced(&g.url) {
            return None;
        }
        let key = (g.url.clone(), page);
        let (id, image) = self.restore.shown.get(&key)?;
        self.restore
            .engine
            .accepted(&g.url, page)
            .filter(|v| v.id == *id)
            .and(image.clone())
    }

    pub(super) fn restored_pending(&self, g: &Gallery, page: usize) -> bool {
        self.restore.enhanced(&g.url)
            && self.restore.engine.accepted(&g.url, page).is_some_and(|v| {
                !self
                    .restore
                    .shown
                    .get(&(g.url.clone(), page))
                    .is_some_and(|(id, _)| *id == v.id)
            })
    }

    pub(super) fn load_restored(&mut self, g: &Gallery, pages: &[usize], cx: &mut Context<Self>) {
        let here = pages.first().map(|p| (g.url.clone(), *p));
        if here != self.restore.visible && !self.restore.engine.snapshot.batches.is_empty() {
            self.restore.visible.clone_from(&here);
            self.restore.engine.send(Request::Visible(here));
        }
        if !self.restore.enhanced(&g.url) || !self.restore.engine.has_results(&g.url) {
            return;
        }
        // The canvas includes both sides of the flip and neighboring spreads.
        // Never fill the entire interval between distant pages after a jump.
        let wanted = |key: &(String, usize)| key.0 == g.url && pages.contains(&key.1);
        self.restore.shown.retain(|key, (_, image)| {
            if wanted(key) {
                return true;
            }
            if let Some(image) = image.take() {
                ImageSource::Image(image).remove_asset(cx);
            }
            false
        });
        self.restore.loading.retain(|key, _| wanted(key));
        for &page in pages {
            let key = (g.url.clone(), page);
            let Some(variant) = self.restore.engine.accepted(&g.url, page) else {
                continue;
            };
            if self
                .restore
                .shown
                .get(&key)
                .is_some_and(|(id, _)| *id == variant.id)
                || self.restore.loading.get(&key) == Some(&variant.id)
            {
                continue;
            }
            self.restore.loading.insert(key.clone(), variant.id.clone());
            let task = cx.background_spawn(async move { std::fs::read(variant.path) });
            cx.spawn(async move |view, cx| {
                let bytes = task.await;
                let _ = view.update(cx, |s, cx| {
                    if s.restore.loading.get(&key) != Some(&variant.id) {
                        return;
                    }
                    s.restore.loading.remove(&key);
                    if !s
                        .restore
                        .engine
                        .accepted(&key.0, key.1)
                        .is_some_and(|v| v.id == variant.id)
                    {
                        return;
                    }
                    let image = bytes
                        .ok()
                        .map(|data| Arc::new(Image::from_bytes(ImageFormat::Png, data)));
                    if image.is_none() {
                        s.reader.notice = "The result file is missing. Run the page again.".into();
                    }
                    if let Some((_, Some(old))) = s.restore.shown.insert(key, (variant.id, image)) {
                        ImageSource::Image(old).remove_asset(cx);
                    }
                    cx.notify();
                });
            })
            .detach();
        }
    }

    /// Leaving a book or the reader forgets its loaded results.
    pub(super) fn forget_restored(&mut self, cx: &mut App) {
        self.restore.tickets.forget();
        self.restore.loading.clear();
        for (_, (_, image)) in self.restore.shown.drain() {
            if let Some(image) = image {
                ImageSource::Image(image).remove_asset(cx);
            }
        }
    }

    /// Book menu entries for enhancing, switching versions and reverting.
    pub(super) fn restore_menu_items(&self, g: &Gallery) -> Vec<MenuItem> {
        let mut items = vec![];
        if !on_device(self, g) {
            return items;
        }
        let book = g.clone();
        items.push(MenuItem::new(
            "menu-decensor-book",
            "Decen book",
            move |s, w, c| s.decensor_book(&book, w, c),
        ));
        let book = g.clone();
        items.push(MenuItem::new(
            "menu-enhance",
            "Enhance…",
            move |s, _, c| s.enhance_books(vec![book.clone()], c),
        ));
        if self.restore.engine.has_results(&g.url) {
            let url = g.url.clone();
            let on = self.restore.enhanced(&g.url);
            items.push(
                MenuItem::new("menu-enhanced", "Show enhanced pages", move |s, _, c| {
                    s.show_enhanced(&url, !on, c)
                })
                .on(on),
            );
            let url = g.url.clone();
            items.push(
                MenuItem::new("menu-revert", "Revert to originals", move |s, _, c| {
                    s.restore.engine.send(Request::RevertBook(url.clone()));
                    s.forget_restored(c);
                    s.status = "Results removed. The original pages were never changed.".into();
                })
                .danger(),
            );
        }
        items
    }

    /// The layer over everything for setup and for the sheet opened from details or a library
    /// selection.
    pub(super) fn restoration_layer(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let body = if self.restore.setup_open {
            self.setup_sheet(cx)
        } else {
            let sheet = self
                .restore
                .sheet
                .as_ref()
                .filter(|s| s.seat == Seat::Layer)?;
            self.sheet_card(sheet, cx)
        };
        let t = self.theme();
        Some(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_stretch()
                .justify_end()
                .bg(rgba(if t.is_dark() {
                    0x0a0b0fb8
                } else {
                    0x191927 << 8 | 0x52
                }))
                .occlude()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|s, _, w, cx| {
                        s.close_restoration(w, cx);
                    }),
                )
                .child(
                    self.popover(Some(560.), body)
                        .flex()
                        .flex_col()
                        .overflow_hidden()
                        .h_full()
                        .max_w_full(),
                )
                .into_any_element(),
        )
    }

    fn device_line(&self) -> String {
        match &self.restore.engine.snapshot.device {
            Some(d) => {
                let name = d.name.clone().unwrap_or_else(|| d.backend.to_uppercase());
                if d.ok {
                    self.tr("Runs on {name}").replace("{name}", &name)
                } else {
                    self.tr("{name} could not be verified. Runs on the processor.")
                        .replace("{name}", &name)
                }
            }
            None => self.tr("Checked with the first page").to_owned(),
        }
    }

    /// A runtime fault in the reader's language.
    pub(super) fn fault_text(&self, fault: &Fault) -> String {
        let size = |n: &u64| self.bytes(*n);
        match fault {
            Fault::Offline => self.tr("No connection. Setup resumes where it stopped when you are back online.").into(),
            Fault::NoRoom { needed, free } => self
                .tr("Needs {needed}, {free} free. Free some room, then resume.")
                .replace("{needed}", &size(needed))
                .replace("{free}", &size(free)),
            Fault::Damaged { component } => self
                .tr("{name} did not match its checksum, so it was not used. Resume downloads it again.")
                .replace("{name}", component),
            Fault::Disk => self.tr("Koma could not write its enhancement folder. Check free space and permissions.").into(),
            Fault::Unsupported | Fault::NoProfile => self.tr("Enhancement does not run on this computer yet.").into(),
            Fault::OsTooOld { needed } => self
                .tr("Enhancement needs macOS {version} or newer.")
                .replace("{version}", needed),
            Fault::NoGpu => self.tr("No NVIDIA graphics card was found. Only enlarging runs, on the processor.").into(),
            Fault::Driver { found, needed } => self
                .tr("The graphics driver is {found}; enhancement needs {needed} or newer. Update it, then try again.")
                .replace("{found}", found)
                .replace("{needed}", needed),
            Fault::GpuTooOld { name } => self
                .tr("{name} is too old for rebuilding censored areas. Enlarging and deblurring still run.")
                .replace("{name}", name),
            Fault::DeviceTest => self.tr("The graphics device failed Koma's test, so it is not used.").into(),
            Fault::ProcessorOnly => self.tr("Rebuilding censored areas would take hours on the processor, so it is off here.").into(),
            Fault::GraphicsMemory { available, needed } => self
                .tr("Rebuilding needs {needed} of graphics memory; {available} is available.")
                .replace("{needed}", &size(needed))
                .replace("{available}", &size(available)),
            Fault::NotInstalled => self.tr("The runtime is not installed. Set it up again.").into(),
            Fault::Stopped => self.tr("Setup was stopped. Downloaded parts are kept.").into(),
            Fault::StartFailed | Fault::WorkerStopped => self.tr("The runtime stopped. Koma restarts it with the next page.").into(),
            Fault::OutOfMemory => self.tr("Graphics memory ran out. Close other apps that use the graphics card and retry.").into(),
            Fault::SmokeFailed => self.tr("The new runtime failed Koma's test, so the one you had stays.").into(),
            Fault::UnreadableInput | Fault::NotPng | Fault::NoOutput | Fault::Runtime => {
                self.tr("The runtime could not finish this page.").into()
            }
            Fault::UpdateRefused => self.tr("A runtime update was not signed by Koma, so it was refused.").into(),
            Fault::NeedsApp { version } => self
                .tr("The next runtime needs Koma {version} or newer.")
                .replace("{version}", version),
            Fault::Install => self.tr("Installing the runtime failed. Resume to try again.").into(),
        }
    }

    /// Starts reading enhancement state into the views; runs for as long as the window does.
    pub(super) fn watch_restoration(&mut self, cx: &mut Context<Self>) {
        if self.restore.watching {
            return;
        }
        self.restore.watching = true;
        let folder = self.downloads_dir();
        self.restore.engine.register(&self.lib.entries, folder);
        let probe = Arc::new(self.restore.engine.probe());
        // Every change the pipeline reports shows at once.
        if let Some(changed) = self.restore.engine.changed.clone() {
            let read = probe.clone();
            cx.spawn(async move |view, cx| {
                while changed.recv().await.is_ok() {
                    if !Self::read_restoration(&read, &view, cx).await {
                        return;
                    }
                }
            })
            .detach();
        }
        // Setup and the device have no events; look again often while something runs.
        cx.spawn(async move |view, cx| {
            loop {
                let Some(busy) = Self::read_restoration_busy(&probe, &view, cx).await else {
                    return;
                };
                cx.background_executor()
                    .timer(Duration::from_millis(if busy { 400 } else { 2000 }))
                    .await;
            }
        })
        .detach();
    }

    async fn read_restoration(
        probe: &Arc<engine::Probe>,
        view: &WeakEntity<Self>,
        cx: &mut AsyncApp,
    ) -> bool {
        Self::read_restoration_busy(probe, view, cx).await.is_some()
    }

    /// Reads the state off the window's thread and shows it. None once the window is gone.
    async fn read_restoration_busy(
        probe: &Arc<engine::Probe>,
        view: &WeakEntity<Self>,
        cx: &mut AsyncApp,
    ) -> Option<bool> {
        let read = probe.clone();
        let wanted = view.update(cx, |s, _| s.restore.wanted.clone()).ok()?;
        let snapshot = cx.background_spawn(async move { read.read(&wanted) }).await;
        let busy = matches!(snapshot.setup, engine::SetupView::Working(_))
            || matches!(
                snapshot.repair,
                Some(koma_desktop::restore::Repair::Checking)
            )
            || matches!(snapshot.import, Some(engine::ImportState::Importing))
            || snapshot.batches.iter().any(|b| {
                matches!(
                    b.state,
                    koma_desktop::restore::pipeline::BatchState::Running
                )
            });
        view.update(cx, |s, cx| {
            if s.restore.engine.snapshot != snapshot {
                s.restore.engine.snapshot = snapshot;
                cx.notify();
            }
            s.refresh_decensor(cx);
        })
        .ok()?;
        Some(busy)
    }

    pub(super) fn notice_rows(&self, t: Theme) -> Div {
        let notices = &self.restore.engine.snapshot.notices;
        if notices.is_empty() {
            return column().child(meta("No runtime license notices are listed.", t).py(px(6.)));
        }
        let mut list = column().border_t_1().border_color(rgb(t.rule));
        for notice in notices {
            list = list.child(
                row()
                    .w_full()
                    .py(px(8.))
                    .gap(px(16.))
                    .items_start()
                    .justify_between()
                    .border_b_1()
                    .border_color(rgb(t.rule))
                    .child(
                        column()
                            .flex_1()
                            .min_w_0()
                            .gap(px(2.))
                            .child(
                                div()
                                    .min_w_0()
                                    .text_size(px(13.))
                                    .line_height(px(18.))
                                    .text_color(rgb(t.ink))
                                    .child(notice.component.clone()),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .text_size(px(12.))
                                    .line_height(px(16.))
                                    .text_color(rgb(t.third))
                                    .child(notice.origin.clone()),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(12.))
                            .line_height(px(18.))
                            .text_color(rgb(t.second))
                            .child(notice.license.clone()),
                    ),
            );
        }
        list
    }

    fn bytes(&self, n: u64) -> String {
        size_text(n)
    }
}

impl Desk {
    fn picks(&self) -> &[String] {
        if self.restore.picked_tab == self.tab {
            &self.restore.picked
        } else {
            &[]
        }
    }
    pub(super) fn picked(&self, url: &str) -> bool {
        self.picks().iter().any(|u| u == url)
    }
    pub(super) fn clear_picked(&mut self) {
        self.restore.picked.clear();
        self.restore.anchor = None;
    }
    /// Cmd or Ctrl adds or removes one book; Shift adds every book from the last one picked.
    pub(super) fn pick_books(&mut self, index: usize, books: Vec<String>, add: bool) {
        if self.restore.picked_tab != self.tab {
            self.clear_picked();
            self.restore.picked_tab = self.tab;
        }
        let picked = &mut self.restore.picked;
        for url in books {
            match picked.iter().position(|u| *u == url) {
                Some(at) if !add => {
                    picked.remove(at);
                }
                Some(_) => {}
                None => picked.push(url),
            }
        }
        self.restore.anchor = Some(index);
    }
    pub(super) fn pick_anchor(&self) -> Option<usize> {
        self.restore
            .anchor
            .filter(|_| self.restore.picked_tab == self.tab)
    }

    /// The bar under a shelf while books are picked.
    pub(super) fn pick_bar(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let count = self.picks().len();
        if count == 0 {
            return None;
        }
        let label = self
            .tr(if count == 1 {
                "1 book picked"
            } else {
                "{n} books picked"
            })
            .replace("{n}", &count.to_string());
        let bar = row()
            .w_full()
            .min_h(px(64.))
            .px(px(24.))
            .gap(px(18.))
            .child(heading(label, 18.).w(px(176.)).min_w_0().truncate())
            .child(self.action(
                cx,
                "pick-enhance",
                ButtonKind::Primary,
                Icon::Plus,
                "Enhance…",
                |s, _, cx| {
                    let urls = s.picks().to_vec();
                    let books: Vec<_> = s
                        .lib
                        .entries
                        .iter()
                        .filter(|g| urls.contains(&g.url))
                        .cloned()
                        .collect();
                    s.enhance_books(books, cx);
                },
            ))
            .child(
                self.button(cx, "pick-clear", ButtonKind::Quiet, "Clear", |s, _, _| {
                    s.clear_picked()
                }),
            )
            .child(
                meta(
                    "Cmd or Ctrl-click picks a book, Shift-click a run, X the selected one",
                    self.theme(),
                )
                .flex_1()
                .min_w_0()
                .truncate(),
            );
        Some(
            self.popover(None, bar)
                .mx(px(self.pad()))
                .mb(px(24.))
                .into_any_element(),
        )
    }
}

pub(super) fn failure_text(failure: Failure) -> &'static str {
    match failure {
        Failure::SourceMissing => "The original file is missing. Your library is unchanged.",
        Failure::SourceChanged => "The original page changed. Its old results were removed.",
        Failure::Unreadable => "This page is not a picture Koma can read.",
        Failure::NotInstalled => "Waiting for setup to finish.",
        Failure::GraphicsMemory => {
            "Graphics memory ran out. Close other apps that use the graphics card and retry."
        }
        Failure::WorkerStopped => "The runtime stopped. Retry runs the pages again.",
        Failure::ModelOutput => "The runtime could not finish this page.",
        Failure::Storage => {
            "Koma could not write its enhancement folder. Check free space and permissions."
        }
        Failure::Unsupported => "This computer can't run this step.",
    }
}

pub(super) fn ops_text(desk: &Desk, ops: &[Op]) -> String {
    plan::op_names(ops)
        .into_iter()
        .map(|s| desk.tr(s))
        .collect::<Vec<_>>()
        .join(" → ")
}

pub(super) fn steps_text(desk: &Desk, recipe: &Recipe) -> String {
    let steps = plan::effective(recipe);
    if steps.is_empty() {
        return desk.tr("Nothing to do").to_owned();
    }
    steps
        .into_iter()
        .map(|s| desk.tr(s))
        .collect::<Vec<_>>()
        .join(" → ")
}
