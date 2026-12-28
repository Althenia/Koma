mod advanced;
mod collections;
mod community;
mod components;
mod connection;
mod discover;
mod downloads;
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
mod settings;
mod shell;
mod sources;
mod storage;
mod usage;

use async_channel::Sender;
use components::*;
use gpui::{prelude::*, *};
use koma_desktop::{
    caption::Caption,
    catalog::{Catalog, Request, Results, SourceState},
    profile::Profile,
    theme::{self, Theme},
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

const NAV: [(&str, Icon); 8] = [
    ("Home", Icon::Home),
    ("Discover", Icon::Discover),
    ("Library", Icon::Library),
    ("Downloads", Icon::Download),
    ("History", Icon::Clock),
    ("Favorites", Icon::Heart),
    ("Read later", Icon::Bookmark),
    ("Settings", Icon::Settings),
];

struct AppTheme(Theme, koma_desktop::locale::Locale);
impl Global for AppTheme {}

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
    Results(Request, Results, Option<koma_domain::ResultCount>),
    Hints(u64, Site, Vec<Tag>),
    Photo(media::Photo),
    Transfer(downloads::TransferEvent),
    Offline(u64, HashSet<String>),
    Account(settings::AccountEvent),
    SaveFailed,
    Link(u64, Result<(Gallery, usize), String>),
}

struct Desk {
    focus: FocusHandle,
    input: Entity<input::TextInput>,
    fields: [Entity<input::TextInput>; 8],
    commands: Entity<input::TextInput>,
    palette: bool,
    command_index: usize,
    prior_focus: Option<FocusHandle>,
    source_focus: Option<FocusHandle>,
    tab: usize,
    lib: Library,
    writer: persist::Writer,
    protected: bool,
    save_error: bool,
    query: Query,
    queries: [Query; 8],
    catalog: Catalog,
    search_pool: discover::SearchPool,
    feed: net::Feed,
    search_tools: discover::Tools,
    suggestion_tags: Vec<(Site, Tag)>,
    vocabulary: Vec<Tag>,
    hint: Option<usize>,
    hint_open: bool,
    hint_namespace: Option<&'static str>,
    advanced: advanced::Panel,
    shelves: [collections::Shelf; 8],
    shelf_languages: Vec<String>,
    shelf_language_status: LanguageStatus,
    active: Option<Gallery>,
    page: usize,
    reader: reader::Reader,
    media: media::Media,
    transfers: downloads::Transfers,
    storage: storage::Storage,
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
    viewport: (f32, f32),
    available: f32,
    compact_override: Option<bool>,
    cover_origin: Option<Bounds<Pixels>>,
    lift: Option<motion::Lift>,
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
        let fields = std::array::from_fn(|tab| {
            let field = input::create(
                cx,
                if tab == 1 {
                    "Search titles, keywords, or type to add tags…"
                } else {
                    "Filter by title, artist, or type to add tags…"
                },
            );
            cx.observe(&field, move |s: &mut Self, entry, c| {
                if s.tab != tab {
                    return;
                }
                let new = &entry.read(c).content;
                if s.query.text != new.as_str() {
                    s.query.text = new.to_string();
                    s.query_changed();
                    s.hint_open = true;
                    s.search_tools = discover::Tools::Closed;
                    s.request_hints(c);
                    c.notify();
                }
            })
            .detach();
            field
        });
        let commands = input::create(cx, "Find a command or paste a gallery link");
        cx.observe(&commands, |s: &mut Self, _, c| {
            s.command_index = 0;
            c.notify()
        })
        .detach();
        let tab = lib.startup.min(7);
        let input = fields[tab].clone();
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
            input,
            fields,
            commands,
            palette: false,
            command_index: 0,
            prior_focus: None,
            source_focus: None,
            tab,
            lib,
            writer: persist::Writer::start(tx.clone()),
            protected,
            save_error: false,
            query: Query::default(),
            queries: Default::default(),
            catalog: Catalog::default(),
            search_pool: discover::SearchPool::new(&tx),
            feed: net::Feed::Newest,
            search_tools: Default::default(),
            suggestion_tags: vec![],
            vocabulary: vec![],
            hint: None,
            hint_open: false,
            hint_namespace: None,
            advanced: advanced::Panel::new(cx),
            shelves: Default::default(),
            shelf_languages: vec![],
            shelf_language_status: LanguageStatus::Any,
            active: None,
            page: 0,
            reader: reader::Reader::new(cx),
            media: media::Media::new(&tx),
            transfers: downloads::Transfers::new(cx),
            storage: Default::default(),
            records: records::Records::new(cx),
            community: community::Community::new(cx),
            settings: Default::default(),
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
            viewport: (1200., 820.),
            available: 944.,
            compact_override: None,
            cover_origin: None,
            lift: None,
            layer_start: Instant::now() - Duration::from_secs(1),
            link_epoch: 0,
            link_queue,
            link_control: None,
            opening_link: None,
            after_unlock: None,
        };
        desk.guard_session(w, cx);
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
        cx.observe_window_activation(w, |s, w, c| {
            s.follow_appearance(w, c);
            if !w.is_window_active() {
                s.revealed = None;
                s.lift = None;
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
            self.start_maintenance(cx);
            self.init_vocabulary();
            self.restore_downloads();
            self.refresh_offline();
            self.account_status();
        }
        self.schedule_usage(cx);
        if let Some(link) = self.after_unlock.take() {
            self.open_link(link);
        }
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
        platform::remember(&mut self.lib, w, cx);
        self.save();
        if self.writer.finish() || platform::discard_changes(w) {
            return true;
        }
        self.writer = persist::Writer::start(self.tx.clone());
        self.save_error = true;
        self.leave_reader();
        self.page = 0;
        cx.notify();
        false
    }
    fn save(&mut self) {
        if !self.protected {
            self.lib.schema = 1;
            self.writer.save(&self.lib);
        }
    }
    fn theme(&self) -> Theme {
        self.colors
    }
    fn apply_preferences(&mut self, cx: &mut App) {
        self.colors = platform::colors(&self.lib);
        self.motion = !self.lib.reduced_motion && motion::enabled();
        cx.set_reduce_motion(!self.motion);
        if !self.motion {
            self.lift = None;
        }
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
            Event::Offline(id, urls) => self.media.scanned(id, urls),
            Event::Account(event) => self.receive_account(event, w, cx),
            Event::Results(job, result, count) => {
                if self.catalog.finish_counted(job, result, count) {
                    self.shelves[1].dirty = true;
                    self.init_vocabulary();
                }
            }
            Event::Hints(id, site, tags) => {
                if id == self.search_pool.serial() && self.tab == 1 {
                    self.suggestion_tags.retain(|(source, _)| *source != site);
                    self.suggestion_tags
                        .extend(tags.into_iter().map(|tag| (site, tag)));
                }
            }
            Event::SaveFailed => {
                self.save_error = true;
                self.note_save_failure();
            }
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
                        self.leave_reader();
                        self.reset_detail();
                        self.cover_origin = None;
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
            net::gallery_link(&link, self.lib.forum_links)
                .map_err(|_| std::io::ErrorKind::InvalidInput.into())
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
    fn navigate(&mut self, tab: usize) {
        if tab != self.tab {
            self.history_tabs.retain(|t| *t != self.tab);
            self.history_tabs.push(self.tab);
        }
        self.close_shelf_overlay();
        self.exit_prompt = None;
        self.revealed = None;
        self.leave_reader();
        self.reset_detail();
        self.cancel_link();
        self.active = None;
        self.page = 0;
        self.source_focus = None;
        self.cover_origin = None;
        self.lift = None;
        self.hint = None;
        self.hint_open = false;
        self.hint_namespace = None;
        self.status.clear();
        self.palette = false;
        self.search_tools = discover::Tools::Closed;
        if tab != self.tab {
            self.queries[self.tab] = std::mem::take(&mut self.query);
            self.tab = tab;
            self.query = std::mem::take(&mut self.queries[tab]);
            self.input = self.fields[tab].clone();
        }
        if tab == 3 {
            self.refresh_offline();
        }
    }
    pub(super) fn matches_shelf_language(&self, g: &Gallery) -> bool {
        g.matches_languages(&self.shelf_languages, self.shelf_language_status)
    }
    fn invalidate(&mut self) {
        for shelf in &mut self.shelves {
            shelf.dirty = true;
        }
    }
    fn details(&mut self, g: Gallery, w: &mut Window, cx: &mut Context<Self>) {
        if self.active.is_none() {
            self.reset_detail();
            self.source_focus = w.focused(cx);
        }
        self.cancel_link();
        self.hint_open = false;
        self.status.clear();
        self.page = 0;
        if self.active.as_ref().is_none_or(|prior| prior.url != g.url) {
            self.revealed = None;
        }
        self.lift(&g, false);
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
        self.lift = None;
        self.focus.focus(w, cx);
        self.show(g, p);
    }
    fn back(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.status.clear();
        if self.page > 0 {
            self.leave_reader();
            self.page = 0;
            self.focus.focus(w, cx);
        } else if self.active.is_some() && self.detail_back(w, cx) {
            self.focus.focus(w, cx);
        } else if let Some(book) = self.active.take() {
            self.revealed = None;
            self.lift(&book, true);
            self.cover_origin = None;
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
            self.navigate(2);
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
        self.frame_style(w);
        let size = w.viewport_size();
        self.viewport = (f32::from(size.width), f32::from(size.height));
        self.available = (self.viewport.0 - self.rail_width() - 2. * self.margin()).max(180.);
        let t = self.theme();
        let mut base = div()
            .relative()
            .size_full()
            .overflow_hidden()
            .font(self.settings.font.clone())
            .text_size(px(13.))
            .line_height(px(20.))
            .text_color(rgb(t.ink))
            .bg(rgb(t.stage))
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(Self::handle_key))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::begin_swipe))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::finish_swipe));
        if self.lock.locked() {
            self.suspend_reader();
            return base.child(self.render_lock(cx));
        }
        self.media
            .expire(u64::from(self.lib.connection.image_minutes), cx);
        if self.lib.privacy && !w.is_window_active() {
            self.suspend_reader();
            return base.flex().items_center().justify_center().child(mark(
                self.lib.dark,
                128.,
                false,
            ));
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
            let stage = self.render_stage(w, cx);
            base = base.child(
                div()
                    .size_full()
                    .flex()
                    .child(self.navigation(cx))
                    .child(stage),
            );
        }
        if let Some(lift) = self.flying_cover(w, cx) {
            base = base.child(lift);
        }
        let opacity = self.layer_opacity(w, cx);
        if self.palette || opacity > 0. {
            base = base.child(self.render_palette(opacity, cx));
        }
        base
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
        let window = cx.open_window(
            WindowOptions {
                window_bounds: Some(window_bounds),
                display_id,
                window_min_size: Some(gpui::size(px(theme::MIN_WIDTH), px(theme::MIN_HEIGHT))),
                app_id: Some("Althenia.Koma".into()),
                titlebar: Some(TitlebarOptions {
                    title: Some("Koma".into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            move |w, cx| {
                w.set_window_title("Koma");
                cx.new(|cx| Desk::new(lib, protected, incoming, w, cx))
            },
        );
        cx.spawn(async move |c| {
            if window.await.is_err() {
                #[cfg(windows)]
                startup_error("Koma could not open a window. Start it in an interactive Windows desktop with Direct3D 11 available.");
                #[cfg(target_os = "macos")]
                startup_error("Koma could not open a window. Start it in an interactive macOS desktop session with Metal available.");
                c.update(|cx|cx.quit());
            }
        }).detach();
        cx.activate(true);
    });
}
