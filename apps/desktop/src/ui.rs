mod advanced;
mod collections;
mod community;
mod components;
mod connection;
mod discover;
mod downloads;
mod import;
#[path = "input.rs"]
mod input;
mod lock;
mod maintenance;
mod media;
mod motion;
mod persist;
mod platform;
mod provider_view;
mod reader;
mod records;
mod restore;
mod settings;
mod shell;
mod sources;
mod storage;
mod usage;

use async_channel::Sender;
use components::{MenuItem, *};
use gpui::{prelude::*, *};
use koma_desktop::{
    caption::{Caption, Message},
    catalog::{Catalog, Page, Request},
    frame::{self, Place},
    profile::Profile,
    start,
    theme::{self, Theme},
    update::{Arrival, GitHub},
};
use koma_domain::*;
use koma_provider as net;
use net::connection::ReadControl;
use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

struct AppTheme(Theme, koma_desktop::locale::Locale);
impl Global for AppTheme {}

struct ReleaseSource(GitHub);
impl Global for ReleaseSource {}

const CLIPBOARD_BUSY: &str = "Couldn't copy to the clipboard. Try again.";

fn copy_item(item: ClipboardItem, cx: &App) -> bool {
    #[cfg(windows)]
    {
        cx.active_window().is_some() && gpui_platform_windows::try_write_to_clipboard(item).is_ok()
    }
    #[cfg(target_os = "macos")]
    {
        if cx.active_window().is_none() {
            return false;
        }
        cx.write_to_clipboard(item);
        true
    }
}
fn copy_text(text: &str, cx: &App) -> bool {
    !text.is_empty()
        && !text.contains('\0')
        && copy_item(ClipboardItem::new_string(text.to_string()), cx)
}

fn root() -> PathBuf {
    koma_desktop::profile::data_dir()
}
fn state() -> PathBuf {
    root().join("library.json")
}

enum Event {
    Results(Box<(Request, Result<Page, String>)>),
    Hints(u64, Site, Vec<Tag>),
    Photo(media::Photo),
    Transfer(downloads::TransferEvent),
    Offline(Vec<(String, bool)>),
    Account(settings::AccountEvent),
    Link(u64, Result<(Gallery, usize), String>),
}

#[derive(Clone, PartialEq)]
enum FolderForm {
    New,
    Rename(String),
    Remove(String),
}

/// Your own folders while they are made, renamed, removed or filled, and the Library tag list.
struct Shelving {
    name: Entity<input::TextInput>,
    find: Entity<input::TextInput>,
    form: FolderForm,
    error: &'static str,
    /// The book that goes into the folder about to be made.
    file: Option<String>,
    picking: Option<(String, Point<Pixels>)>,
    dragging: Option<String>,
    tags: Option<usize>,
    tag_kind: Option<String>,
}

impl Shelving {
    fn new(cx: &mut App) -> Self {
        Self {
            name: input::inline(cx, "Folder name"),
            find: input::inline(cx, "Find a tag"),
            form: FolderForm::New,
            error: "",
            file: None,
            picking: None,
            dragging: None,
            tags: None,
            tag_kind: None,
        }
    }
}

struct Desk {
    focus: FocusHandle,
    bar_focus: FocusHandle,
    bar_away: bool,
    #[cfg(target_os = "macos")]
    lights_away: bool,
    input: Entity<input::TextInput>,
    fields: [Entity<input::TextInput>; Place::ALL.len()],
    commands: Entity<input::TextInput>,
    palette: bool,
    command_index: usize,
    prior_focus: Option<FocusHandle>,
    source_focus: Option<FocusHandle>,
    focused: Option<FocusHandle>,
    layer: Option<SharedString>,
    layer_focus: Option<FocusHandle>,
    pressed_layer: Option<SharedString>,
    bar_pressed: bool,
    dropping: Option<shell::Dropping>,
    tab: usize,
    lib: Library,
    writer: persist::Writer,
    protected: bool,
    save_error: bool,
    adopting: bool,
    query: Query,
    queries: [Query; Place::ALL.len()],
    catalog: Catalog,
    search_pool: discover::SearchPool,
    sites: discover::Sites,
    suggestion_tags: Vec<(Site, Tag)>,
    vocabulary: Vec<Tag>,
    hint: Option<usize>,
    hint_open: bool,
    hint_namespace: Option<&'static str>,
    advanced: advanced::Panel,
    shelves: [collections::Shelf; frame::TABS],
    collections: collections::Collections,
    shelving: Shelving,
    active: Option<Gallery>,
    page: usize,
    reader: reader::Reader,
    media: media::Media,
    transfers: downloads::Transfers,
    restore: restore::Restoration,
    storage: storage::Storage,
    import: import::Import,
    records: records::Records,
    community: community::Community,
    settings: settings::Settings,
    connection: connection::Panel,
    sources: sources::Sources,
    lock: lock::Lock,
    usage: usage::Usage,
    maintenance: maintenance::Maintenance,
    started: bool,
    clipboard_link: Option<String>,
    status: String,
    tx: Sender<Event>,
    motion: bool,
    page_entered: Option<Instant>,
    covers: motion::Covers,
    viewport: (f32, f32),
    available: f32,
    layer_start: Instant,
    colors: Theme,
    chrome: Option<platform::Frame>,
    #[cfg(windows)]
    window_icons: [Option<platform::WindowIcon>; 2],
    revealed: Option<String>,
    history_tabs: Vec<usize>,
    exit_prompt: Option<Instant>,
    swipe_start: Option<Point<Pixels>>,
    link_epoch: u64,
    link_queue: Sender<(u64, String, ReadControl)>,
    link_control: Option<ReadControl>,
    opening_link: Option<String>,
    after_unlock: Option<String>,
}

impl Desk {
    fn new(
        lib: Library,
        protected: bool,
        incoming: async_channel::Receiver<Option<String>>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        focus.focus(w, cx);
        let (tx, rx) = async_channel::bounded(64);
        let fields = Place::ALL.map(|place| {
            let field = input::inline(cx, place.search_hint());
            cx.observe(&field, move |s: &mut Self, entry, c| {
                let text = &entry.read(c).content;
                if s.place() != place || s.query.text == text.as_str() {
                    return;
                }
                s.query.text = text.to_string();
                if place != Place::Settings {
                    s.query_changed();
                }
                if place.site().is_some() {
                    s.hint_open = true;
                    s.request_hints(c);
                }
                c.notify();
            })
            .detach();
            field
        });
        let commands = input::inline(cx, "Type a command or paste a book link");
        cx.observe(&commands, |s: &mut Self, _, c| {
            s.command_index = 0;
            c.notify()
        })
        .detach();
        let tab = frame::start_tab(lib.startup);
        let input = fields[Place::of(tab) as usize].clone();
        let motion = !cx.reduce_motion();
        let (link_queue, jobs) = async_channel::bounded::<(u64, String, ReadControl)>(1);
        let answers = tx.clone();
        thread::spawn(move || {
            while let Ok((epoch, url, control)) = jobs.recv_blocking() {
                let result = control.run(|| net::open_link(&url)).map_err(|_| {
                    "Cannot open this gallery link. Check the address and source access.".into()
                });
                if answers.send_blocking(Event::Link(epoch, result)).is_err() {
                    break;
                }
            }
        });
        let mut desk = Self {
            colors: platform::colors(&lib),
            chrome: None,
            #[cfg(windows)]
            window_icons: [None, None],
            revealed: None,
            history_tabs: vec![],
            exit_prompt: None,
            swipe_start: None,
            focus,
            bar_focus: cx.focus_handle(),
            bar_away: false,
            #[cfg(target_os = "macos")]
            lights_away: false,
            input,
            fields,
            commands,
            palette: false,
            command_index: 0,
            prior_focus: None,
            source_focus: None,
            focused: None,
            layer: None,
            layer_focus: None,
            pressed_layer: None,
            bar_pressed: false,
            dropping: None,
            tab,
            catalog: Catalog::new(&lib.discovery),
            lib,
            writer: persist::Writer::start(cx),
            protected,
            save_error: false,
            adopting: false,
            query: Query::default(),
            queries: Default::default(),
            search_pool: discover::SearchPool::new(&tx),
            sites: discover::Sites::new(cx),
            suggestion_tags: vec![],
            vocabulary: vec![],
            hint: None,
            hint_open: false,
            hint_namespace: None,
            advanced: advanced::Panel::new(),
            shelves: Default::default(),
            collections: Default::default(),
            shelving: Shelving::new(cx),
            active: None,
            page: 0,
            reader: reader::Reader::new(cx),
            media: media::Media::new(&tx),
            transfers: downloads::Transfers::new(cx),
            restore: restore::Restoration::new(),
            storage: Default::default(),
            import: import::Import::new(),
            records: records::Records::new(cx),
            community: community::Community::new(cx),
            settings: settings::Settings::new(cx),
            connection: connection::Panel::new(cx),
            sources: Default::default(),
            lock: lock::Lock::new(cx),
            usage: Default::default(),
            maintenance: Default::default(),
            started: false,
            clipboard_link: None,
            status: String::new(),
            tx,
            motion,
            page_entered: None,
            covers: Default::default(),
            viewport: (1200., 820.),
            available: 944.,
            layer_start: Instant::now() - Duration::from_secs(1),
            link_epoch: 0,
            link_queue,
            link_control: None,
            opening_link: None,
            after_unlock: None,
        };
        desk.restore_tab_queries(w, cx);
        desk.guard_session(w, cx);
        desk.watch_tag_field(cx);
        cx.observe(&desk.shelving.find, |_, _, c| c.notify())
            .detach();
        desk.pause_hidden_pictures(w, cx);
        if !desk.lock.locked() {
            desk.unlocked(w, cx);
        }
        cx.spawn_in(w, async move |this, c| {
            while let Ok(link) = incoming.recv().await {
                if this
                    .update_in(c, |s, w, c| {
                        w.activate_window();
                        if let Some(url) = link {
                            if s.lock.locked() {
                                s.after_unlock = Some(url);
                            } else {
                                s.open_link(url);
                            }
                        }
                        c.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        cx.spawn_in(w, async move |this, c| {
            while let Ok(e) = rx.recv().await {
                if this
                    .update_in(c, |s, w, c| {
                        s.receive(e, w, c);
                        for _ in 0..15 {
                            let Ok(next) = rx.try_recv() else {
                                break;
                            };
                            s.receive(next, w, c);
                        }
                        c.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        // A pressed button can leave with its page. Without a focus no shortcut arrives.
        cx.on_focus(&desk.bar_focus.clone(), w, |s, w, c| s.focus.focus(w, c))
            .detach();
        cx.on_focus_lost(w, |s, w, c| s.focus.focus(w, c)).detach();
        cx.observe_window_activation(w, |s, w, c| {
            s.follow_appearance(w, c);
            if !w.is_window_active() {
                s.revealed = None;
                s.swipe_start = None;
                s.suspend_reader();
                s.hint_open = false;
                s.lock_background(w, c);
            } else if !s.lock.locked() && s.lib.clipboard {
                s.detect_link(c);
            }
            c.notify();
        })
        .detach();
        cx.observe_window_appearance(w, |s, w, c| {
            s.follow_appearance(w, c);
            c.notify();
        })
        .detach();
        cx.observe_window_bounds(w, |s, w, c| platform::remember(&mut s.lib, w, c))
            .detach();
        cx.on_app_quit(|s, _| {
            if !s.protected {
                s.writer.finish(&s.lib);
            }
            async {}
        })
        .detach();
        let view = cx.weak_entity();
        w.on_window_should_close(cx, move |w, cx| {
            view.update(cx, |s, c| s.prepare_close(w, c))
                .unwrap_or(true)
        });
        desk
    }
    fn unlocked(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(w, cx);
        if !self.started {
            self.started = true;
            self.restore_connection(w, cx);
            net::use_nh_server(self.lib.nh_server.as_deref());
            self.start_maintenance(cx);
            self.init_vocabulary();
            self.adopt_downloads(cx);
            self.account_status();
        }
        self.schedule_usage(cx);
        if let Some(link) = self.after_unlock.take() {
            self.open_link(link);
        }
    }
    fn adopt_downloads(&mut self, cx: &mut Context<Self>) {
        self.adopting = true;
        let downloaded = start::downloaded(&self.lib);
        let folder = self.downloads_dir();
        cx.spawn(async move |this, c| {
            let moved = c
                .background_spawn(async move { start::adopt(downloaded, &folder) })
                .await;
            let _ = this.update(c, |s, c| {
                s.adopting = false;
                if !moved.is_empty() {
                    s.lib.rename_files(&moved);
                    s.writer.start_over();
                    if let Some(book) = &mut s.active {
                        for link in [&mut book.url, &mut book.cover] {
                            if let Some(new) = moved.get(link) {
                                link.clone_from(new);
                            }
                        }
                    }
                    s.invalidate();
                    s.save();
                }
                s.restore_downloads();
                s.refresh_offline();
                s.start_imports(c);
                c.notify();
            });
        })
        .detach();
    }
    fn cancel_link(&mut self) {
        if let Some(control) = self.link_control.take() {
            control.cancel();
        }
        self.opening_link = None;
        self.link_epoch = self.link_epoch.wrapping_add(1);
    }
    fn detect_link(&mut self, cx: &mut App) {
        let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else {
            self.clipboard_link = None;
            return;
        };
        self.clipboard_link = koma_desktop::instance::open_address(&text).ok();
    }
    fn prepare_close(&mut self, w: &Window, cx: &mut Context<Self>) -> bool {
        if self.protected {
            self.restore.engine.shutdown();
            return true;
        }
        platform::remember(&mut self.lib, w, cx);
        self.save();
        if self.writer.finish(&self.lib) || platform::discard_changes(w) {
            self.restore.engine.shutdown();
            return true;
        }
        self.save_error = true;
        self.leave_reader(cx);
        self.page = 0;
        cx.notify();
        false
    }
    fn toggle_bookmark(&mut self, book: &Gallery, page: usize) {
        if self.page > 0 {
            self.reader.toggle_controls(true);
        }
        self.lib.toggle_bookmark(book, page);
        self.invalidate();
        self.save();
        self.writer.hurry();
    }

    fn save(&mut self) {
        if !self.protected {
            self.writer.changed();
        }
        self.transfers.stale = true;
    }
    fn theme(&self) -> Theme {
        self.colors
    }
    fn apply_preferences(&mut self, cx: &mut App) {
        self.colors = platform::colors(&self.lib);
        self.motion = !self.lib.reduced_motion && motion::enabled();
        cx.set_reduce_motion(!self.motion);
        let locale = koma_desktop::locale::Locale::from_code(&self.lib.locale);
        if cx.global::<AppTheme>().0 != self.theme() || cx.global::<AppTheme>().1 != locale {
            cx.set_global(AppTheme(self.theme(), locale));
            cx.refresh_windows();
        }
    }
    fn downloads_dir(&self) -> PathBuf {
        let dir = PathBuf::from(&self.lib.directory);
        if dir.is_absolute() {
            dir
        } else {
            root().join("Downloads")
        }
    }
    fn receive(&mut self, e: Event, w: &mut Window, cx: &mut Context<Self>) {
        match e {
            Event::Photo(photo) => self.media.store(photo, cx),
            Event::Transfer(event) => self.receive_transfer(event, cx),
            Event::Offline(found) => {
                self.media.checked(found);
                self.transfers.stale = true;
            }
            Event::Account(event) => {
                self.receive_account(event, w, cx);
                self.access_checked();
            }
            Event::Results(answer) => self.receive_results(answer.0, answer.1),
            Event::Hints(serial, site, tags) => self.receive_hints(serial, site, tags),
            Event::Link(epoch, result) if epoch == self.link_epoch => {
                self.link_control = None;
                let link = self.opening_link.take();
                if self.lock.locked() {
                    self.after_unlock = link;
                    return;
                }
                match result {
                    Ok((g, _)) if self.lib.blocking.gallery(&g) => {
                        self.status = "This gallery is hidden by your rules.".into()
                    }
                    Ok((g, p)) => {
                        self.palette = false;
                        self.status.clear();
                        self.leave_reader(cx);
                        self.reset_detail();
                        if p > 0 {
                            self.open_reader(g, p, w, cx);
                        } else {
                            self.details(g, w, cx);
                        }
                    }
                    Err(message) => self.status = message,
                }
            }
            Event::Link(..) => {}
        }
    }
    fn open_link(&mut self, url: String) {
        let Ok(url) = koma_desktop::instance::open_address(&url).and_then(|link| {
            net::gallery_link(&link).map_err(|_| std::io::ErrorKind::InvalidInput.into())
        }) else {
            self.status = "Copy a full HTTPS gallery or page link from a supported source.".into();
            return;
        };
        if self.opening_link.as_ref() == Some(&url) {
            return;
        }
        self.cancel_link();
        let control = ReadControl::default();
        self.status = "Opening gallery…".into();
        if self
            .link_queue
            .force_send((self.link_epoch, url.clone(), control.clone()))
            .is_err()
        {
            self.status = "Could not start opening this gallery. Try again.".into();
        } else {
            self.link_control = Some(control);
            self.opening_link = Some(url);
        }
    }
    fn navigate(&mut self, tab: usize, cx: &mut App) {
        let (from, to) = (self.place(), Place::of(tab));
        if from != to {
            self.leave_site();
        }
        if tab != self.tab {
            self.page_entered = self.motion.then(Instant::now);
            self.history_tabs.retain(|t| *t != self.tab);
            self.history_tabs.push(self.tab);
            self.shelves[tab].dirty |= to.site().is_none();
        }
        self.layer = None;
        self.show_bar(tab);
        self.covers.land();
        self.exit_prompt = None;
        self.revealed = None;
        self.leave_reader(cx);
        self.cancel_link();
        self.page = 0;
        self.reset_detail();
        self.active = None;
        self.source_focus = None;
        self.hint = None;
        self.hint_open = false;
        self.hint_namespace = None;
        self.status.clear();
        self.palette = false;
        if from != to {
            self.queries[from as usize] = std::mem::take(&mut self.query);
            self.query = std::mem::take(&mut self.queries[to as usize]);
            self.input = self.fields[to as usize].clone();
        }
        self.tab = tab;
        if to == Place::Downloads {
            self.refresh_offline();
        }
    }
    fn invalidate(&mut self) {
        self.transfers.stale = true;
        for shelf in &mut self.shelves {
            shelf.dirty = true;
        }
    }
    fn details(&mut self, g: Gallery, w: &mut Window, cx: &mut Context<Self>) {
        if self.active.is_none() {
            self.reset_detail();
            self.source_focus = w.focused(cx);
        } else if let Some(prior) = self.active.as_ref().filter(|prior| prior.url != g.url) {
            let versions = &mut self.community.pane.versions;
            if versions.last().is_none_or(|v| v.0.url != prior.url) {
                versions.clear();
                if !self.focus.is_focused(w) {
                    self.source_focus = w.focused(cx);
                }
            }
        }
        self.cancel_link();
        self.hint_open = false;
        self.layer = None;
        self.status.clear();
        self.page = 0;
        if self.active.as_ref().is_none_or(|prior| prior.url != g.url) {
            self.revealed = None;
            self.lift(&g);
        }
        self.active = Some(g);
        self.focus.focus(w, cx);
    }
    fn open_reader(&mut self, g: Gallery, p: usize, w: &mut Window, cx: &mut Context<Self>) {
        if g.pages == 0 {
            self.status = "Page count unavailable. Refresh details and try again.".into();
            return;
        }
        if self.active.is_none() {
            self.reset_detail();
            self.source_focus = w.focused(cx);
        }
        self.cancel_link();
        self.hint_open = false;
        self.layer = None;
        self.covers.land();
        self.focus.focus(w, cx);
        self.show(g, p);
    }
    fn back(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.status.clear();
        if self.page > 0 {
            self.leave_reader(cx);
            self.page = 0;
            self.focus.focus(w, cx);
        } else if self.active.is_some() && self.detail_back(w, cx) {
            self.focus.focus(w, cx);
        } else if let Some(book) = self.active.take() {
            self.revealed = None;
            self.lift(&book);
            self.focus.focus(w, cx);
            if let Some(handle) = self.source_focus.take() {
                cx.on_next_frame(w, move |s, w, cx| {
                    if s.active.is_none() && !s.palette && s.focus.is_focused(w) {
                        handle.focus(w, cx);
                    }
                });
            }
        }
    }
    fn search_tag(&mut self, t: Tag, w: &mut Window, cx: &mut Context<Self>) {
        if t.kind == "local" || self.active.as_ref().is_some_and(|g| g.site == Site::Local) {
            self.navigate(2, cx);
            let mut query = Query {
                source: (t.kind != "local").then_some(Site::Local),
                ..Default::default()
            };
            query.add(t, false);
            self.restore_query(query, w, cx);
        } else {
            self.follow_tag(t, w, cx);
        }
    }
    fn related(&mut self, g: &Gallery, w: &mut Window, cx: &mut Context<Self>) {
        if g.site == Site::Nh
            && let Some(id) = g
                .url
                .trim_end_matches('/')
                .rsplit('/')
                .next()
                .and_then(|id| id.parse().ok())
        {
            self.follow_related(g.clone(), id, w, cx);
        }
    }
}

impl Render for Desk {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // GPUI misses a focused button that leaves right after another one did, and then no key
        // arrives. Look again once this frame is drawn.
        let drawn = w.focused(cx);
        cx.defer_in(w, move |s, w, c| {
            if w.focused(c) == drawn && !s.focus.contains_focused(w, c) {
                s.focus.focus(w, c);
            }
        });
        self.settle_bar(w, cx);
        self.frame_style(w);
        let size = w.viewport_size();
        self.viewport = (f32::from(size.width), f32::from(size.height));
        self.available = self.viewport.0;
        self.focused = w.focused(cx);
        if !cx.has_active_drag() {
            self.dropping = None;
        }
        let t = self.theme();
        let mut base = div()
            .relative()
            .size_full()
            .overflow_hidden()
            .font(self.settings.font.clone())
            .text_size(px(14.))
            .line_height(px(20.))
            .text_color(rgb(t.ink))
            .bg(rgb(t.ground))
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(Self::handle_key))
            .on_key_up(cx.listener(|s, e: &KeyUpEvent, _, cx| {
                if s.compare_key_up(&e.keystroke.key) {
                    cx.notify();
                }
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::begin_press))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::finish_press))
            .on_drag_move(cx.listener(Self::drag_files))
            .on_drop(cx.listener(Self::drop_files));
        if self.lock.locked() {
            self.suspend_reader();
            return base.child(self.render_lock(w, cx));
        }
        self.begin_pictures(w, cx);
        self.watch_restoration(cx);
        if self.lib.privacy && !w.is_window_active() {
            self.suspend_reader();
            return base
                .flex()
                .items_center()
                .justify_center()
                .child(mark(self.lib.dark, 64.));
        }
        self.observe_display(w);
        if self.active.is_some() && self.page > 0 {
            let policy = self.image_policy(self.active.as_ref().unwrap(), self.page);
            if policy == ImageAccess::Open {
                base = base.child(self.render_reader(w, cx));
            } else {
                self.suspend_reader();
                base = base.child(self.image_curtain(policy, cx));
            }
        } else {
            let flying = self.flying_cover(w, cx);
            base = base.child(self.render_frame(w, cx)).children(flying);
        }
        base = base.children(self.cover_layer(w, cx));
        base = base.children(self.restoration_layer(cx));
        let opacity = self.layer_opacity(w, cx);
        if self.palette || opacity > 0. {
            base = base.child(self.render_palette(opacity, cx));
        }
        base.children(self.drop_frame())
    }
}

#[cfg(windows)]
fn startup_error(text: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MessageBoxW};
    let message: Vec<_> = text.encode_utf16().chain([0]).collect();
    let title: Vec<_> = "Koma\0".encode_utf16().collect();
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            message.as_ptr(),
            title.as_ptr(),
            MB_ICONERROR,
        );
    }
}

#[cfg(target_os = "macos")]
fn startup_error(text: &str) {
    eprintln!("{text}");
    let _ = std::process::Command::new("/usr/bin/osascript")
        .args([
            "-e",
            "on run argv\ndisplay alert \"Koma\" message (item 1 of argv) as critical\nend run",
            "--",
            text,
        ])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
}

pub fn run() {
    let args = koma_desktop::instance::filter_platform_args(std::env::args_os().skip(1));
    let chosen = koma_desktop::stand_in::sites(args.collect())
        .and_then(|(sites, args)| Ok((sites, GitHub::chosen(args)?)));
    #[cfg_attr(not(debug_assertions), allow(unused_variables))]
    let (sites, (github, args)) = match chosen {
        Ok(chosen) => chosen,
        Err(reason) => {
            eprintln!("{reason}");
            std::process::exit(2);
        }
    };
    #[cfg(debug_assertions)]
    if let Some(sites) = &sites {
        net::connection::stand_in(sites);
    }
    let (arrival, args) = Arrival::read(args);
    let primary = match koma_desktop::instance::launch(&root(), args) {
        Ok(Some(primary)) => primary,
        Ok(None) => return,
        Err(_) => {
            startup_error(
                "Cannot open Koma. Check the gallery link or close the other copy of Koma and try again.",
            );
            return;
        }
    };
    let incoming = primary.incoming();
    let result = Profile::load(&state());
    let protected = result.is_err();
    let mut lib = result.unwrap_or_default();
    gpui_platform::application().run(move |cx| {
        cx.set_app_identity("Althenia.Koma", "Koma");
        cx.set_global(ReleaseSource(github));
        cx.text_system()
            .add_fonts(theme::bundled_fonts())
            .expect("Koma's bundled fonts could not be loaded");
        if !lib.manual_theme {lib.dark=platform::dark(cx.window_appearance());}
        cx.set_global(AppTheme(platform::colors(&lib),koma_desktop::locale::Locale::from_code(&lib.locale)));
        cx.set_reduce_motion(lib.reduced_motion || !motion::enabled());
        input::bind(cx);
        let (window_bounds,display_id)=platform::restore(&lib,cx);
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit()
            }
        })
        .detach();
        let arrived = arrival.clone();
        let window = cx.open_window(
            WindowOptions {
                window_bounds: Some(window_bounds),
                display_id,
                window_min_size: Some(gpui::size(px(theme::MIN_WIDTH), px(theme::MIN_HEIGHT))),
                app_id: Some("Althenia.Koma".into()),
                titlebar: Some(TitlebarOptions {
                    title: Some("Koma".into()),
                    appears_transparent: cfg!(target_os = "macos"),
                    traffic_light_position: cfg!(target_os = "macos")
                        .then(|| platform::LIGHTS),
                }),
                ..Default::default()
            },
            move |w, cx| {
                w.set_window_title("Koma");
                cx.new(|cx| {
                    let mut desk = Desk::new(lib, protected, incoming, w, cx);
                    if arrived != Arrival::Ordinary {
                        desk.status = arrived.message(env!("CARGO_PKG_VERSION"));
                    }
                    desk
                })
            },
        );
        cx.spawn(async move |c| {
            if window.await.is_err() {
                #[cfg(windows)]
                startup_error("Koma could not open a window. Start it in an interactive Windows desktop with Direct3D 11 available.");
                #[cfg(target_os = "macos")]
                startup_error("Koma could not open a window. Start it in an interactive macOS desktop session with Metal available.");
                c.update(|cx|cx.quit());
            } else if let Ok(program) = std::env::current_exe() {
                c.background_spawn(async move { arrival.settle(&program, &maintenance::downloads()) })
                    .await;
            }
        }).detach();
        cx.activate(true);
    });
}
