#[path = "input.rs"]
mod input;
use async_channel::Sender;
use gpui::{prelude::*, *};
use koma_domain::{
    Gallery, Library, LibraryView, Query, ReaderFit, Site, SortOrder, Tag, interleave_results,
    rank_suggestions, spread_pages, step_page, toggle,
};
use koma_provider as net;
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU8, Ordering},
    },
    thread,
};

const NAV: [&str; 8] = [
    "Home",
    "Discover",
    "Library",
    "Downloads",
    "History",
    "Favorites",
    "Read later",
    "Settings",
];

const MAX_CONCURRENT_DOWNLOADS: usize = 2;
const MAX_CACHED_IMAGES: usize = 120;

#[derive(Clone, Copy)]
struct Theme {
    stage: u32,
    surface: u32,
    surface_1: u32,
    surface_2: u32,
    selection: u32,
    selection_edge: u32,
    ink: u32,
    ink_muted: u32,
    rule: u32,
    trace: u32,
    on_trace: u32,
    attention: u32,
    attention_subtle: u32,
    danger: u32,
    danger_subtle: u32,
    info: u32,
}

impl Theme {
    fn for_mode(dark: bool) -> Self {
        if dark {
            Self {
                stage: 0x141a23,
                surface: 0x0b0e13,
                surface_1: 0x18202b,
                surface_2: 0x1f2833,
                selection: 0x1b2a3d,
                selection_edge: 0x62a2e7,
                ink: 0xdce6f8,
                ink_muted: 0xa8b4c8,
                rule: 0x677384,
                trace: 0x6bdba8,
                on_trace: 0x0b0e13,
                attention: 0xf0be62,
                attention_subtle: 0x1c0e00,
                danger: 0xef7d84,
                danger_subtle: 0x280207,
                info: 0x62a2e7,
            }
        } else {
            Self {
                stage: 0xf8f9ff,
                surface: 0xeff4ff,
                surface_1: 0xeff4ff,
                surface_2: 0xe5eeff,
                selection: 0xd6e5fb,
                selection_edge: 0x2a67b3,
                ink: 0x0b1c30,
                ink_muted: 0x48586e,
                rule: 0x647387,
                trace: 0x006948,
                on_trace: 0xffffff,
                attention: 0x976821,
                attention_subtle: 0xfef3e7,
                danger: 0xd1383d,
                danger_subtle: 0xfff2f0,
                info: 0x2a67b3,
            }
        }
    }
}

fn root() -> PathBuf {
    PathBuf::from(std::env::var_os("LOCALAPPDATA").expect("Windows user profile")).join("Koma")
}

fn state() -> PathBuf {
    root().join("library.json")
}

fn row() -> Div {
    div().flex().items_center().gap_2().flex_wrap()
}

enum Event {
    Results(u64, Site, Result<Vec<Gallery>, String>),
    Photo(String, Vec<u8>),
    Notice(String),
    Progress(String, usize),
    Finished(String, String),
}

#[derive(Clone, PartialEq, Eq)]
enum SiteState {
    Loading,
    Ready(usize),
    Error(String),
}

struct Transfer {
    gallery: Gallery,
    control: Arc<AtomicU8>,
    done: usize,
    status: String,
    started: bool,
}

struct Desk {
    focus: FocusHandle,
    input: Entity<input::TextInput>,
    tab: usize,
    lib: Library,
    query: Query,
    site_rows: Vec<(Site, Vec<Gallery>)>,
    site_states: Vec<(Site, SiteState)>,
    items: Vec<Gallery>,
    tags: Vec<Tag>,
    active: Option<Gallery>,
    page: usize,
    images: HashMap<String, Arc<Image>>,
    inflight_covers: HashSet<String>,
    jobs: Vec<Transfer>,
    status: String,
    tx: Sender<Event>,
    epoch: u64,
    palette: bool,
    hint: Option<usize>,
    preview: usize,
}

fn photo(tx: &Sender<Event>, g: &Gallery, n: usize) {
    match net::read_page(g, n, &root().join("Downloads")) {
        Ok(data) => {
            let _ = tx.send_blocking(Event::Photo(format!("{}:{n}", g.url), data));
        }
        Err(_) if n > 0 => {
            let _ = tx.send_blocking(Event::Notice(format!(
                "Page {n} unavailable. Select Retry."
            )));
        }
        _ => {}
    }
}

impl Desk {
    fn save(&mut self) {
        if state().exists()
            && std::fs::read(state())
                .ok()
                .and_then(|b| serde_json::from_slice::<Library>(&b).ok())
                .is_none()
        {
            self.status = "Existing library unreadable. Saving disabled to preserve it.".into();
            return;
        }
        let tmp = state().with_extension("tmp");
        if std::fs::create_dir_all(root())
            .and_then(|_| std::fs::write(&tmp, serde_json::to_vec(&self.lib)?))
            .and_then(|_| std::fs::rename(tmp, state()))
            .is_err()
        {
            self.status = "Could not save library".into()
        }
    }

    fn request_covers(&mut self, galleries: &[Gallery]) {
        let mut to_fetch = Vec::new();
        for g in galleries {
            let key = format!("{}:0", g.url);
            if !self.images.contains_key(&key) && self.inflight_covers.insert(g.url.clone()) {
                to_fetch.push(g.clone());
            }
        }
        if to_fetch.is_empty() {
            return;
        }
        let tx = self.tx.clone();
        thread::spawn(move || {
            for g in to_fetch {
                photo(&tx, &g, 0);
            }
        });
    }

    fn pump_downloads(&mut self) {
        let active_count = self
            .jobs
            .iter()
            .filter(|j| j.started && j.control.load(Ordering::Acquire) < 2)
            .count();
        if active_count >= MAX_CONCURRENT_DOWNLOADS {
            return;
        }
        let slots = MAX_CONCURRENT_DOWNLOADS - active_count;
        let mut launched = 0;
        for job in &mut self.jobs {
            if launched >= slots {
                break;
            }
            if !job.started && job.control.load(Ordering::Acquire) == 0 {
                job.started = true;
                job.status = "Downloading".into();
                let g = job.gallery.clone();
                let control = job.control.clone();
                let tx = self.tx.clone();
                let png = self.lib.png;
                thread::spawn(move || {
                    let dir = root().join("Downloads");
                    let result = net::archive(&g, &dir, png, |n| {
                        let _ = tx.send_blocking(Event::Progress(g.url.clone(), n));
                        while control.load(Ordering::Acquire) == 1 {
                            thread::sleep(std::time::Duration::from_millis(150))
                        }
                        anyhow::ensure!(control.load(Ordering::Acquire) != 2, "Canceled");
                        Ok(())
                    });
                    if control.load(Ordering::Acquire) == 2 {
                        net::cleanup_part(&g, &dir);
                    }
                    let s = match result {
                        Ok(()) => "Complete".into(),
                        Err(e) => format!("Stopped · {e}"),
                    };
                    let _ = tx.send_blocking(Event::Finished(g.url, s));
                });
                launched += 1;
            }
        }
    }

    fn receive(&mut self, e: Event) {
        match e {
            Event::Results(id, site, result) if id == self.epoch => match result {
                Ok(data) => {
                    for t in data.iter().flat_map(|g| g.tags.iter()) {
                        if !self.tags.contains(t) {
                            self.tags.push(t.clone())
                        }
                    }
                    if let Some((_, st)) = self.site_states.iter_mut().find(|(s, _)| *s == site) {
                        *st = SiteState::Ready(data.len());
                    }
                    self.site_rows.retain(|(s, _)| *s != site);
                    self.site_rows.push((site, data.clone()));
                    self.items = interleave_results(&self.site_rows);
                    self.request_covers(&data);
                }
                Err(msg) => {
                    if let Some((_, st)) = self.site_states.iter_mut().find(|(s, _)| *s == site) {
                        *st = SiteState::Error(msg);
                    }
                }
            },
            Event::Results(..) => {}
            Event::Photo(key, data) => {
                if let Some(url) = key.strip_suffix(":0") {
                    self.inflight_covers.remove(url);
                }
                let f = if data.starts_with(b"RIFF") {
                    ImageFormat::Webp
                } else if data.starts_with(b"GIF") {
                    ImageFormat::Gif
                } else if data.starts_with(b"\x89PNG") {
                    ImageFormat::Png
                } else {
                    ImageFormat::Jpeg
                };
                if self.images.len() >= MAX_CACHED_IMAGES {
                    let active_url = self.active.as_ref().map(|g| g.url.as_str());
                    self.images.retain(|k, _| {
                        active_url.is_some_and(|u| k.starts_with(u))
                            || (k.ends_with(":0")
                                && self.items.iter().any(|g| k.starts_with(&g.url)))
                    });
                }
                self.images
                    .insert(key, Arc::new(Image::from_bytes(f, data)));
            }
            Event::Notice(s) => self.status = s,
            Event::Progress(id, n) => {
                if let Some(job) = self.jobs.iter_mut().find(|j| j.gallery.url == id) {
                    job.done = n
                }
            }
            Event::Finished(id, s) => {
                if let Some(job) = self.jobs.iter_mut().find(|j| j.gallery.url == id) {
                    job.status = s;
                    job.control.store(3, Ordering::Release);
                }
                self.pump_downloads();
            }
        }
    }

    fn hints(&self) -> Vec<Tag> {
        rank_suggestions(&self.tags, &self.query, 8)
    }

    fn previews(&mut self, start: usize) {
        let Some(g) = self.active.clone() else { return };
        self.preview = start;
        let tx = self.tx.clone();
        let missing: Vec<_> = (start..=(start + 3).min(g.pages))
            .filter(|p| !self.images.contains_key(&format!("{}:{p}", g.url)))
            .collect();
        thread::spawn(move || {
            for p in missing {
                photo(&tx, &g, p)
            }
        });
    }

    fn search(&mut self) {
        if self.query.is_empty() {
            self.status = "Enter a title or choose a tag".into();
            return;
        }
        self.epoch += 1;
        self.tab = 1;
        self.active = None;
        self.items.clear();
        self.site_rows.clear();
        self.site_states.clear();
        self.status.clear();
        for site in Site::ALL {
            if self.query.source.is_some_and(|s| s != site) {
                continue;
            }
            self.site_states.push((site, SiteState::Loading));
            let (id, tx, q) = (self.epoch, self.tx.clone(), self.query.clone());
            thread::spawn(move || {
                let r = net::search(site, &q).map_err(|e| e.to_string());
                let _ = tx.send_blocking(Event::Results(id, site, r));
            });
        }
    }

    fn show(&mut self, g: Gallery, p: usize) {
        self.active = Some(g.clone());
        self.page = p;
        if p == 0 {
            self.preview = 1;
        }
        self.status.clear();
        let tx = self.tx.clone();
        let spread = self.lib.spread;
        if p > 0 {
            self.lib.read(&g, p);
            self.save();
        }
        let pages = if p == 0 {
            vec![0]
        } else {
            spread_pages(p, g.pages, spread)
        };
        thread::spawn(move || {
            for target in pages {
                photo(&tx, &g, target);
            }
        });
    }

    fn turn(&mut self, d: isize) {
        if let Some(g) = self.active.clone().filter(|g| g.pages > 0) {
            let p = step_page(self.page, g.pages, d, self.lib.spread, self.lib.rtl);
            self.show(g, p)
        }
    }

    fn download(&mut self, g: Gallery) {
        self.lib.keep(&g);
        self.tab = 3;
        self.active = None;
        if self.jobs.iter().any(|j| j.gallery.url == g.url) {
            return;
        }
        let control = Arc::new(AtomicU8::new(0));
        self.jobs.push(Transfer {
            gallery: g,
            done: 0,
            status: "Queued".into(),
            control,
            started: false,
        });
        self.pump_downloads();
    }

    fn button(
        &self,
        cx: &Context<Self>,
        label: impl Into<String>,
        f: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> AnyElement {
        let theme = Theme::for_mode(self.lib.dark);
        let label = label.into();
        let primary = label == "Search" || label == "Read";
        div()
            .id(ElementId::Name(SharedString::from(label.clone())))
            .px_3()
            .py_1()
            .rounded_sm()
            .cursor_pointer()
            .border_1()
            .border_color(rgb(if primary { theme.trace } else { theme.rule }))
            .bg(rgb(if primary {
                theme.trace
            } else {
                theme.surface_2
            }))
            .text_color(rgb(if primary { theme.on_trace } else { theme.ink }))
            .hover(move |d| d.bg(rgb(theme.selection)).border_color(rgb(theme.info)))
            .child(label)
            .on_click(cx.listener(move |s, _, w, c| {
                f(s, w, c);
                s.save();
                c.notify()
            }))
            .into_any_element()
    }

    fn navigate(&mut self, i: usize) {
        if matches!(i, 0 | 2 | 4 | 5 | 6) {
            let entries = self.lib.entries.clone();
            self.request_covers(&entries);
        }
        self.tab = i;
        self.active = None;
        self.palette = false;
        self.status.clear()
    }
}

impl Render for Desk {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::for_mode(self.lib.dark);
        let active_jobs = self
            .jobs
            .iter()
            .filter(|j| j.control.load(Ordering::Acquire) < 2)
            .count();

        let mut nav = div()
            .flex()
            .flex_col()
            .gap_1()
            .w(px(184.))
            .h_full()
            .bg(rgb(theme.surface))
            .border_r_1()
            .border_color(rgb(theme.surface_2))
            .p_3()
            .child(
                div()
                    .text_xl()
                    .font_family("Consolas")
                    .text_color(rgb(theme.trace))
                    .p_2()
                    .child("Koma"),
            );
        for (i, n) in NAV.iter().enumerate() {
            let selected = self.tab == i && self.active.is_none();
            let suffix = match i {
                2 if !self.lib.entries.is_empty() => format!(" ({})", self.lib.entries.len()),
                3 if active_jobs > 0 => format!(" ({active_jobs})"),
                5 if !self.lib.favorites.is_empty() => format!(" ({})", self.lib.favorites.len()),
                6 if !self.lib.later.is_empty() => format!(" ({})", self.lib.later.len()),
                _ => String::new(),
            };
            nav = nav.child(
                div()
                    .id(("nav", i))
                    .px_3()
                    .py_2()
                    .rounded_sm()
                    .cursor_pointer()
                    .when(selected, |d| {
                        d.bg(rgb(theme.selection))
                            .border_l_2()
                            .border_color(rgb(theme.selection_edge))
                            .text_color(rgb(theme.info))
                    })
                    .when(!selected, |d| {
                        d.text_color(rgb(theme.ink))
                            .hover(move |h| h.bg(rgb(theme.surface_2)))
                    })
                    .child(format!("{n}{suffix}"))
                    .on_click(cx.listener(move |s, _, _, c| {
                        s.navigate(i);
                        c.notify()
                    })),
            );
        }

        let mut body = div()
            .id("workspace")
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_y_scroll()
            .p_5()
            .flex()
            .flex_col()
            .gap_3();
        body = body.child(
            row()
                .justify_between()
                .child(div().text_xl().child(NAV[self.tab]))
                .child(self.button(cx, "Go to   Ctrl K", |s, _, _| s.palette = !s.palette)),
        );
        if self.palette {
            let mut bar = row()
                .id("commands")
                .p_2()
                .rounded_sm()
                .bg(rgb(theme.surface_1))
                .border_1()
                .border_color(rgb(theme.info));
            for (i, n) in NAV.iter().enumerate() {
                bar = bar.child(self.button(cx, *n, move |s, _, _| s.navigate(i)))
            }
            bar = bar.child(self.button(
                cx,
                if self.lib.dark {
                    "Switch to Light"
                } else {
                    "Switch to Dark"
                },
                |s, _, _| {
                    s.lib.dark = !s.lib.dark;
                    s.palette = false;
                },
            ));
            body = body.child(bar)
        }
        if !self.status.is_empty() {
            body = body.child(
                div()
                    .text_xs()
                    .text_color(rgb(theme.ink_muted))
                    .child(self.status.clone()),
            );
        }

        if let Some(g) = self.active.clone() {
            let current = self.page;
            body = body.child(
                row()
                    .child(self.button(cx, "Back", |s, _, _| {
                        if s.page > 0 {
                            s.page = 0
                        } else {
                            s.active = None
                        }
                    }))
                    .child(g.title.clone()),
            );
            if current == 0 {
                let mut meta = vec![g.site.host().to_owned(), format!("{} pages", g.pages)];
                if let Some(a) = g.artist() {
                    meta.push(format!("Artist: {a}"));
                }
                if let Some(l) = g.language() {
                    meta.push(format!("Language: {l}"));
                }
                let mut info = row().child(
                    div()
                        .text_xs()
                        .text_color(rgb(theme.ink_muted))
                        .child(meta.join(" · ")),
                );
                if let Some(pic) = self.images.get(&format!("{}:0", g.url)) {
                    info = info.child(
                        img(pic.clone())
                            .w(px(145.))
                            .h(px(210.))
                            .object_fit(ObjectFit::Contain),
                    )
                }
                if g.pages > 0 {
                    info = info
                        .child(self.button(cx, "Read", |s, w, c| {
                            let g = s.active.clone().unwrap();
                            let p = *s.lib.progress.get(&g.url).unwrap_or(&1);
                            w.focus(&s.focus, c);
                            s.show(g, p)
                        }))
                        .child(self.button(cx, "Download", |s, _, _| {
                            s.download(s.active.clone().unwrap())
                        }))
                }
                for (i, (label, selected)) in [
                    ("Favorites", self.lib.favorites.contains(&g.url)),
                    ("Read later", self.lib.later.contains(&g.url)),
                    ("Library", self.lib.entries.iter().any(|e| e.url == g.url)),
                ]
                .into_iter()
                .enumerate()
                {
                    info = info.child(self.button(
                        cx,
                        format!(
                            "{} {label}",
                            if selected { "Remove from" } else { "Add to" }
                        ),
                        move |s, _, _| {
                            let url = s.active.as_ref().unwrap().url.clone();
                            if i == 2 && selected {
                                s.lib.remove(&url);
                                return;
                            }
                            let g = s.active.clone().unwrap();
                            s.lib.keep(&g);
                            match i {
                                0 => toggle(&mut s.lib.favorites, url),
                                1 => toggle(&mut s.lib.later, url),
                                _ => (),
                            }
                        },
                    ))
                }
                body = body.child(info);
                let mut tags = row();
                for t in g.tags.clone() {
                    tags = tags.child(self.button(
                        cx,
                        format!("{} · {}", t.kind, t.name),
                        move |s, w, c| {
                            s.input.update(c, |i, c| i.reset(w, c));
                            s.query = Query::default();
                            s.query.add(t.clone(), false);
                            s.search()
                        },
                    ))
                }
                body = body.child(tags);
                let mut jump =
                    row().child(self.button(cx, "Preview pages", |s, _, _| s.previews(s.preview)));
                if self.preview > 1 {
                    jump = jump.child(self.button(cx, "Previous four", |s, _, _| {
                        s.previews(s.preview.saturating_sub(4).max(1))
                    }))
                }
                for p in self.preview..=(self.preview + 3).min(g.pages) {
                    let mut tile = div().flex().flex_col().gap_1();
                    if let Some(pic) = self.images.get(&format!("{}:{p}", g.url)) {
                        tile = tile.child(
                            img(pic.clone())
                                .w(px(94.))
                                .h(px(124.))
                                .object_fit(ObjectFit::Contain),
                        )
                    }
                    jump = jump.child(tile.child(self.button(
                        cx,
                        format!("Page {p}"),
                        move |s, w, c| {
                            w.focus(&s.focus, c);
                            s.show(s.active.clone().unwrap(), p)
                        },
                    )))
                }
                if self.preview + 3 < g.pages {
                    jump = jump
                        .child(self.button(cx, "Next four", |s, _, _| s.previews(s.preview + 4)))
                }
                body = body.child(jump)
            } else {
                body = body.child(
                    row()
                        .child(self.button(cx, "←", |s, _, _| s.turn(-1)))
                        .child(
                            div()
                                .font_family("Consolas")
                                .child(format!("{current} / {}", g.pages)),
                        )
                        .child(self.button(cx, "→", |s, _, _| s.turn(1)))
                        .child(self.button(
                            cx,
                            if self.lib.spread {
                                "Single page"
                            } else {
                                "Two pages"
                            },
                            |s, _, _| {
                                s.lib.spread = !s.lib.spread;
                                s.turn(0)
                            },
                        ))
                        .child(self.button(
                            cx,
                            if self.lib.rtl { "RTL" } else { "LTR" },
                            |s, _, _| s.lib.rtl = !s.lib.rtl,
                        ))
                        .child(self.button(cx, self.lib.fit.label(), |s, _, _| {
                            s.lib.fit = s.lib.fit.toggle();
                        }))
                        .child(self.button(cx, "Retry", |s, _, _| s.turn(0))),
                );

                let visible_pages = spread_pages(current, g.pages, self.lib.spread);
                let mut pics = div()
                    .id("reader-canvas")
                    .flex()
                    .w_full()
                    .h(px(if self.lib.fit == ReaderFit::Width {
                        920.
                    } else {
                        620.
                    }))
                    .flex_shrink_0()
                    .when(self.lib.rtl, |d| d.flex_row_reverse());
                for (idx, p) in visible_pages.iter().copied().enumerate() {
                    let step_dir: isize = if visible_pages.len() == 2 {
                        if (idx == 0) ^ self.lib.rtl { -1 } else { 1 }
                    } else {
                        1
                    };
                    let mut pane = div()
                        .id(("reader-pane", idx))
                        .flex_1()
                        .h_full()
                        .flex()
                        .items_center()
                        .cursor_pointer()
                        .on_click(cx.listener(move |s, _, _, c| {
                            s.turn(step_dir);
                            c.notify();
                        }));
                    if let Some(pic) = self.images.get(&format!("{}:{p}", g.url)) {
                        pane = pane.child(
                            img(pic.clone())
                                .w_full()
                                .h_full()
                                .object_fit(ObjectFit::Contain),
                        );
                    } else {
                        pane = pane.child(format!("Page {p}…"));
                    }
                    pics = pics.child(pane);
                }
                body = body.child(pics);

                if g.pages > 1 {
                    let mut scrubber = row()
                        .child(self.button(cx, "First", |s, _, _| {
                            if let Some(g) = s.active.clone() {
                                s.show(g, 1)
                            }
                        }))
                        .child(self.button(cx, "−10", |s, _, _| {
                            if let Some(g) = s.active.clone() {
                                s.show(g, s.page.saturating_sub(10).max(1))
                            }
                        }));
                    let stops = g.pages.min(18);
                    for i in 0..stops {
                        let target = if stops == 1 {
                            1
                        } else {
                            1 + i * (g.pages - 1) / (stops - 1)
                        };
                        let active_stop = target == current;
                        scrubber = scrubber.child(
                            div()
                                .id(("scrub", i))
                                .px_2()
                                .py_1()
                                .rounded_sm()
                                .cursor_pointer()
                                .font_family("Consolas")
                                .text_xs()
                                .bg(rgb(if active_stop {
                                    theme.info
                                } else {
                                    theme.surface_2
                                }))
                                .text_color(rgb(if active_stop {
                                    theme.on_trace
                                } else {
                                    theme.ink
                                }))
                                .child(target.to_string())
                                .on_click(cx.listener(move |s, _, _, c| {
                                    if let Some(g) = s.active.clone() {
                                        s.show(g, target);
                                    }
                                    c.notify();
                                })),
                        );
                    }
                    scrubber = scrubber
                        .child(self.button(cx, "+10", |s, _, _| {
                            if let Some(g) = s.active.clone() {
                                let target = (s.page + 10).min(g.pages);
                                s.show(g, target)
                            }
                        }))
                        .child(self.button(cx, "Last", |s, _, _| {
                            if let Some(g) = s.active.clone() {
                                let last = g.pages;
                                s.show(g, last)
                            }
                        }));
                    body = body.child(scrubber);
                }
            }
        } else if self.tab == 7 {
            body = body.child(self.button(
                cx,
                if self.lib.dark {
                    "Theme · Dark"
                } else {
                    "Theme · Light"
                },
                |s, _, _| s.lib.dark = !s.lib.dark,
            ));
            body = body.child(self.button(
                cx,
                format!(
                    "Convert WebP to PNG · {}",
                    if self.lib.png { "On" } else { "Off" }
                ),
                |s, _, _| s.lib.png = !s.lib.png,
            ));
            body = body.child(
                div()
                    .text_xs()
                    .text_color(rgb(theme.ink_muted))
                    .child("Accounts · Windows Credential Manager"),
            );
            for site in [Site::Ex, Site::Nh] {
                let mut bar = row()
                    .id(site.host())
                    .p_2()
                    .rounded_sm()
                    .bg(rgb(theme.surface_1))
                    .child(site.host());
                for (name, op) in [
                    (
                        "Sign in and remember",
                        net::account::login as fn(Site) -> anyhow::Result<()>,
                    ),
                    ("Sign in once", net::account::once),
                    ("Check access", net::account::check),
                    ("Forget", net::account::forget),
                ] {
                    bar = bar.child(self.button(cx, name, move |s, _, _| {
                        let tx = s.tx.clone();
                        s.status = format!("{} · {name}…", site.host());
                        thread::spawn(move || {
                            let r = op(site);
                            let _ = tx.send_blocking(Event::Notice(format!(
                                "{} · {name} · {}",
                                site.host(),
                                if r.is_ok() {
                                    "Done"
                                } else {
                                    "Unable to complete. Check access and the sign-in helper."
                                }
                            )));
                        });
                    }))
                }
                body = body.child(bar)
            }
            body = body.child(
                div()
                    .pt_2()
                    .text_xs()
                    .text_color(rgb(theme.ink_muted))
                    .child(format!(
                        "About · Koma {} ({}) · {} · Data: {}",
                        env!("CARGO_PKG_VERSION"),
                        env!("KOMA_GIT_SHA"),
                        env!("KOMA_TARGET"),
                        root().display()
                    )),
            );
        } else if self.tab == 3 {
            let mut has_offline = false;
            for g in &self.lib.entries {
                if net::archive_path(g, &root().join("Downloads")).is_ok_and(|p| p.is_file()) {
                    has_offline = true;
                    let book = g.clone();
                    body = body.child(self.button(
                        cx,
                        format!("Read offline · {} · {}", g.title, g.site.host()),
                        move |s, w, c| {
                            let p = s.lib.progress.get(&book.url).copied().unwrap_or(1);
                            w.focus(&s.focus, c);
                            s.show(book.clone(), p)
                        },
                    ));
                }
            }
            if !has_offline && self.jobs.is_empty() {
                body = body.child(
                    div()
                        .text_xs()
                        .text_color(rgb(theme.ink_muted))
                        .child("No active downloads or offline archives."),
                );
            }
            for (i, j) in self.jobs.iter().enumerate() {
                let state = j.control.load(Ordering::Acquire);
                let (badge_bg, badge_fg) = if j.status == "Complete" {
                    (theme.selection, theme.trace)
                } else if j.status.starts_with("Stopped") {
                    (theme.danger_subtle, theme.danger)
                } else {
                    (theme.attention_subtle, theme.attention)
                };
                let mut bar = row()
                    .id(("job", i))
                    .p_2()
                    .rounded_sm()
                    .bg(rgb(theme.surface_1))
                    .child(j.gallery.title.clone())
                    .child(
                        div()
                            .px_2()
                            .py_1()
                            .rounded_sm()
                            .font_family("Consolas")
                            .text_xs()
                            .bg(rgb(badge_bg))
                            .text_color(rgb(badge_fg))
                            .child(format!(
                                "{} / {} · {}",
                                if j.status == "Complete" {
                                    j.gallery.pages
                                } else {
                                    j.done
                                },
                                j.gallery.pages,
                                j.status
                            )),
                    );
                if state < 2 {
                    bar = bar
                        .child(self.button(
                            cx,
                            if state == 0 { "Pause" } else { "Resume" },
                            move |s, _, _| {
                                let next = 1 - state;
                                s.jobs[i].control.store(next, Ordering::Release);
                                s.jobs[i].status = if next == 1 {
                                    "Paused".into()
                                } else if s.jobs[i].started {
                                    "Downloading".into()
                                } else {
                                    "Queued".into()
                                };
                            },
                        ))
                        .child(self.button(cx, "Cancel", move |s, _, _| {
                            s.jobs[i].control.store(2, Ordering::Release);
                            if !s.jobs[i].started {
                                s.jobs[i].status = "Stopped · Canceled".into();
                                s.jobs[i].control.store(3, Ordering::Release);
                            }
                        }))
                }
                if state == 3 {
                    if j.status != "Complete" {
                        bar = bar.child(self.button(cx, "Retry", move |s, _, _| {
                            let j = s.jobs.remove(i);
                            net::cleanup_part(&j.gallery, &root().join("Downloads"));
                            s.download(j.gallery)
                        }))
                    }
                    bar = bar.child(self.button(cx, "Dismiss", move |s, _, _| {
                        s.jobs.remove(i);
                    }));
                }
                body = body.child(bar)
            }
        } else {
            let bar = row()
                .child(
                    div()
                        .flex_1()
                        .rounded_sm()
                        .bg(rgb(theme.surface_2))
                        .border_1()
                        .border_color(rgb(theme.rule))
                        .text_color(black())
                        .child(self.input.clone()),
                )
                .when(self.tab == 1, |d| {
                    d.child(self.button(cx, "Search", |s, _, _| s.search()))
                })
                .child(self.button(cx, "Reset", |s, w, c| {
                    s.input.update(c, |i, c| i.reset(w, c));
                    s.query = Query::default();
                    if s.tab == 1 {
                        s.items.clear();
                        s.site_rows.clear();
                        s.site_states.clear();
                        s.epoch += 1;
                    }
                    s.status.clear()
                }));
            body = body.child(bar);

            let mut sites = row();
            for choice in [None, Some(Site::Eh), Some(Site::Ex), Some(Site::Nh)] {
                let name = choice.map_or("All sources", Site::host);
                let active_site = self.query.source == choice;
                sites = sites.child(
                    div()
                        .id(ElementId::Name(SharedString::from(format!("src-{name}"))))
                        .px_3()
                        .py_1()
                        .rounded_sm()
                        .cursor_pointer()
                        .border_1()
                        .border_color(rgb(if active_site {
                            theme.selection_edge
                        } else {
                            theme.rule
                        }))
                        .bg(rgb(if active_site {
                            theme.selection
                        } else {
                            theme.surface_2
                        }))
                        .text_color(rgb(if active_site { theme.info } else { theme.ink }))
                        .child(format!("{}{name}", if active_site { "✓ " } else { "" }))
                        .on_click(cx.listener(move |s, _, _, c| {
                            s.query.source = choice;
                            c.notify();
                        })),
                );
            }
            body = body.child(sites);

            if !self.query.chips.is_empty() {
                let mut chips = row();
                for (i, (tag, no)) in self.query.chips.iter().enumerate() {
                    let (bg, border, fg) = if *no {
                        (theme.danger_subtle, theme.danger, theme.danger)
                    } else {
                        (theme.selection, theme.selection_edge, theme.info)
                    };
                    chips = chips.child(
                        row()
                            .id(("chip", i))
                            .px_2()
                            .py_1()
                            .rounded_sm()
                            .border_1()
                            .border_color(rgb(border))
                            .bg(rgb(bg))
                            .text_color(rgb(fg))
                            .child(
                                div()
                                    .id(("chip-toggle", i))
                                    .cursor_pointer()
                                    .child(format!("{} {}", if *no { "−" } else { "+" }, tag.name))
                                    .on_click(cx.listener(move |s, _, _, c| {
                                        s.query.chips[i].1 ^= true;
                                        c.notify();
                                    })),
                            )
                            .child(
                                div()
                                    .id(("chip-rm", i))
                                    .px_2()
                                    .cursor_pointer()
                                    .child("×")
                                    .on_click(cx.listener(move |s, _, _, c| {
                                        s.query.chips.remove(i);
                                        c.notify();
                                    })),
                            ),
                    )
                }
                body = body.child(chips);
            }

            let suggestions = self.hints();
            if !suggestions.is_empty() && (self.tab == 1 || !self.query.text.trim().is_empty()) {
                let mut hints = row();
                for (i, t) in suggestions.into_iter().enumerate() {
                    let t_inc = t.clone();
                    let t_exc = t.clone();
                    let hint = row()
                        .id(("suggest", i))
                        .px_2()
                        .py_1()
                        .rounded_sm()
                        .bg(rgb(theme.surface_1))
                        .border_1()
                        .border_color(rgb(if self.hint == Some(i) {
                            theme.selection_edge
                        } else {
                            theme.surface_2
                        }))
                        .child(format!("{} · {}", t.kind, t.name))
                        .child(self.button(cx, "+", move |s, w, c| {
                            s.query.add(t_inc.clone(), false);
                            s.input.update(c, |inp, c| inp.reset(w, c));
                            s.query.text.clear();
                        }))
                        .child(self.button(cx, "−", move |s, w, c| {
                            s.query.add(t_exc.clone(), true);
                            s.input.update(c, |inp, c| inp.reset(w, c));
                            s.query.text.clear();
                        }));
                    hints = hints.child(hint)
                }
                body = body.child(hints);
            }

            if self.tab == 1 {
                if !self.site_states.is_empty() {
                    let mut pills = row();
                    for (site, st) in &self.site_states {
                        let (bg, fg, label) = match st {
                            SiteState::Loading => (
                                theme.attention_subtle,
                                theme.attention,
                                format!("{} · Loading…", site.host()),
                            ),
                            SiteState::Ready(n) => (
                                theme.selection,
                                theme.trace,
                                format!("{} · {n}", site.host()),
                            ),
                            SiteState::Error(msg) => (
                                theme.danger_subtle,
                                theme.danger,
                                format!("{} · {msg}", site.host()),
                            ),
                        };
                        pills = pills.child(
                            div()
                                .px_2()
                                .py_1()
                                .rounded_sm()
                                .font_family("Consolas")
                                .text_xs()
                                .bg(rgb(bg))
                                .text_color(rgb(fg))
                                .child(label),
                        );
                    }
                    body = body.child(pills);
                }

                let mut searches = row().child(self.button(cx, "Save search", |s, _, _| {
                    if !s.lib.searches.contains(&s.query) {
                        s.lib.searches.push(s.query.clone())
                    }
                }));
                for (i, q) in self.lib.searches.iter().enumerate() {
                    searches = searches.child(
                        row()
                            .id(("saved", i))
                            .child(self.button(cx, q.label(), move |s, w, c| {
                                s.query = s.lib.searches[i].clone();
                                let v = s.query.text.clone();
                                s.input.update(c, |t, c| {
                                    t.reset(w, c);
                                    t.content = v.into()
                                });
                                s.search()
                            }))
                            .child(self.button(cx, "×", move |s, _, _| {
                                s.lib.searches.remove(i);
                            })),
                    )
                }
                body = body.child(searches);
            }

            body = body.child(
                row()
                    .child(self.button(
                        cx,
                        if self.lib.list { "Grid" } else { "List" },
                        |s, _, _| s.lib.list = !s.lib.list,
                    ))
                    .child(self.button(cx, self.lib.sort.label(), |s, _, _| {
                        s.lib.sort = s.lib.sort.next()
                    })),
            );

            if self.tab == 0
                && let Some(g) = self
                    .lib
                    .history
                    .first()
                    .and_then(|url| self.lib.entries.iter().find(|e| e.url == *url))
                    .cloned()
            {
                let p = self.lib.progress.get(&g.url).copied().unwrap_or(1);
                body = body.child(self.button(
                    cx,
                    format!("Continue reading · {} · Page {p}", g.title),
                    move |s, w, c| {
                        w.focus(&s.focus, c);
                        s.show(g.clone(), p)
                    },
                ));
            }

            let mut items: Vec<&Gallery> = match self.tab {
                1 => {
                    let mut v: Vec<&Gallery> = self.items.iter().collect();
                    match self.lib.sort {
                        SortOrder::Recent => {}
                        SortOrder::TitleAsc => v.sort_by_key(|g| g.title.to_lowercase()),
                        SortOrder::PagesDesc => v.sort_by(|a, b| {
                            b.pages.cmp(&a.pages).then_with(|| a.title.cmp(&b.title))
                        }),
                    }
                    v
                }
                0 => self
                    .lib
                    .filtered(LibraryView::Home, &self.query, self.lib.sort),
                2 => self
                    .lib
                    .filtered(LibraryView::Library, &self.query, self.lib.sort),
                4 => self
                    .lib
                    .filtered(LibraryView::History, &self.query, self.lib.sort),
                5 => self
                    .lib
                    .filtered(LibraryView::Favorites, &self.query, self.lib.sort),
                _ => self
                    .lib
                    .filtered(LibraryView::Later, &self.query, self.lib.sort),
            };

            if items.is_empty() && self.tab != 1 {
                body = body.child(self.button(cx, "Discover galleries", |s, _, _| s.navigate(1)))
            }
            let mut cards = row().flex_shrink_0();
            for (i, g) in items.drain(..).enumerate() {
                let gallery = g.clone();
                let mut card = div()
                    .id(("book", i))
                    .bg(rgb(theme.surface_1))
                    .border_1()
                    .border_color(rgb(theme.surface_2))
                    .rounded_sm()
                    .p_3()
                    .flex()
                    .gap_2()
                    .cursor_pointer()
                    .when(self.lib.list, |d| d.w_full().items_center())
                    .when(!self.lib.list, |d| d.w(px(212.)).flex_col())
                    .hover(move |d| d.border_color(rgb(theme.selection_edge)))
                    .on_click(cx.listener(move |s, _, _, cx| {
                        s.show(gallery.clone(), 0);
                        cx.notify()
                    }));
                if let Some(pic) = self.images.get(&format!("{}:0", g.url)) {
                    card = card.child(
                        img(pic.clone())
                            .w(px(if self.lib.list { 72. } else { 185. }))
                            .h(px(if self.lib.list { 98. } else { 245. }))
                            .object_fit(ObjectFit::Contain),
                    )
                }
                cards = cards.child(
                    card.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(g.title.clone())
                            .child(
                                div()
                                    .text_xs()
                                    .font_family("Consolas")
                                    .text_color(rgb(theme.trace))
                                    .child(format!(
                                        "{} · {} / {} pages",
                                        g.site.host(),
                                        self.lib.progress.get(&g.url).unwrap_or(&0),
                                        g.pages
                                    )),
                            )
                            .child(
                                div().text_xs().text_color(rgb(theme.ink_muted)).child(
                                    g.tags
                                        .iter()
                                        .take(4)
                                        .map(|t| t.name.clone())
                                        .collect::<Vec<_>>()
                                        .join(" · "),
                                ),
                            ),
                    ),
                )
            }
            body = body.child(cards)
        }

        div()
            .size_full()
            .bg(rgb(theme.stage))
            .text_color(rgb(theme.ink))
            .font_family("Segoe UI")
            .text_size(px(13.))
            .flex()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|s, e: &KeyDownEvent, w, c| {
                let ctrl = e.keystroke.modifiers.control;
                match e.keystroke.key.as_str() {
                    "k" if ctrl => s.palette = !s.palette,
                    "f" if ctrl => {
                        if matches!(s.tab, 3 | 7) {
                            s.navigate(1);
                        }
                        w.focus(&s.input.focus_handle(c), c)
                    }
                    "1" if ctrl => s.navigate(0),
                    "2" if ctrl => s.navigate(1),
                    "3" if ctrl => s.navigate(2),
                    "4" if ctrl => s.navigate(3),
                    "5" if ctrl => s.navigate(4),
                    "6" if ctrl => s.navigate(5),
                    "7" if ctrl => s.navigate(6),
                    "8" if ctrl => s.navigate(7),
                    "backspace"
                        if s.active.is_none()
                            && s.query.text.is_empty()
                            && !s.query.chips.is_empty() =>
                    {
                        s.query.chips.pop();
                    }
                    "down" | "up" if s.active.is_none() && !matches!(s.tab, 3 | 7) => {
                        let count = s.hints().len();
                        if count > 0 {
                            s.hint = Some(if e.keystroke.key == "down" {
                                s.hint.map_or(0, |i| (i + 1) % count)
                            } else {
                                s.hint.map_or(count - 1, |i| (i + count - 1) % count)
                            })
                        }
                    }
                    "enter"
                        if s.active.is_none() && !matches!(s.tab, 3 | 7) && s.hint.is_some() =>
                    {
                        if let Some(t) = s.hints().get(s.hint.take().unwrap()) {
                            s.query.add(t.clone(), e.keystroke.modifiers.shift);
                            s.input.update(c, |i, c| i.reset(w, c));
                            s.query.text.clear();
                            s.save();
                        }
                    }
                    "enter" if s.tab == 1 && s.active.is_none() => s.search(),
                    "escape" => {
                        if s.palette {
                            s.palette = false
                        } else if s.hint.is_some() {
                            s.hint = None
                        } else if s.page > 0 {
                            s.page = 0
                        } else {
                            s.active = None
                        }
                    }
                    "left" if s.active.is_some() && s.page > 0 => s.turn(-1),
                    "right" if s.active.is_some() && s.page > 0 => s.turn(1),
                    "home" if s.active.is_some() && s.page > 0 => {
                        if let Some(g) = s.active.clone() {
                            s.show(g, 1)
                        }
                    }
                    "end" if s.active.is_some() && s.page > 0 => {
                        if let Some(g) = s.active.clone() {
                            let last = g.pages;
                            s.show(g, last)
                        }
                    }
                    "r" if s.active.is_some() && s.page > 0 => {
                        s.lib.rtl = !s.lib.rtl;
                        s.save();
                    }
                    "s" if s.active.is_some() && s.page > 0 => {
                        s.lib.spread = !s.lib.spread;
                        s.save();
                        s.turn(0);
                    }
                    "f" if s.active.is_some() && s.page > 0 => {
                        s.lib.fit = s.lib.fit.toggle();
                        s.save();
                    }
                    _ => return,
                }
                c.notify()
            }))
            .child(nav)
            .child(body)
    }
}

pub fn run() {
    gpui_platform::application().run(|cx| {
        let bounds = Bounds::centered(None, size(px(1200.), px(820.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            |w, cx| {
                let input = input::create(cx);
                cx.new(|cx| {
                    let focus = cx.focus_handle();
                    w.focus(&focus, cx);
                    let (tx, rx) = async_channel::bounded(40);
                    cx.spawn(async move |this, cx| {
                        while let Ok(event) = rx.recv().await {
                            if this
                                .update(cx, |s: &mut Desk, c| {
                                    s.receive(event);
                                    c.notify()
                                })
                                .is_err()
                            {
                                break;
                            }
                        }
                    })
                    .detach();
                    cx.observe(&input, |s: &mut Desk, i, c| {
                        s.query.text = i.read(c).content.to_string();
                        s.hint = None;
                        c.notify()
                    })
                    .detach();
                    let lib: Library = std::fs::read(state())
                        .ok()
                        .and_then(|b| serde_json::from_slice(&b).ok())
                        .unwrap_or_default();
                    let mut tags: Vec<Tag> = [
                        "full color",
                        "story arc",
                        "webtoon",
                        "rough translation",
                        "multi-work series",
                    ]
                    .into_iter()
                    .map(|t| Tag::new("tag", t))
                    .chain(
                        ["english", "japanese", "chinese", "spanish"]
                            .into_iter()
                            .map(|t| Tag::new("language", t)),
                    )
                    .collect();
                    for t in lib.entries.iter().flat_map(|g| g.tags.iter()) {
                        if !tags.contains(t) {
                            tags.push(t.clone());
                        }
                    }
                    let mut desk = Desk {
                        focus,
                        input,
                        lib,
                        tx,
                        tags,
                        query: Query::default(),
                        tab: 0,
                        site_rows: vec![],
                        site_states: vec![],
                        items: vec![],
                        active: None,
                        page: 0,
                        images: HashMap::new(),
                        inflight_covers: HashSet::new(),
                        jobs: vec![],
                        status: "Choose a tag or type a title".into(),
                        epoch: 0,
                        palette: false,
                        hint: None,
                        preview: 1,
                    };
                    let entries = desk.lib.entries.clone();
                    desk.request_covers(&entries);
                    desk
                })
            },
        )
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}
