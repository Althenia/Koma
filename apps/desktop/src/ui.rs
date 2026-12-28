#[path = "input.rs"]
mod input;
use async_channel::Sender;
use folio_domain::{Gallery, Library, Query, Site, Tag, toggle};
use folio_provider as net;
use gpui::{prelude::*, *};
use std::{
    collections::HashMap,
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
fn root() -> PathBuf {
    PathBuf::from(std::env::var_os("LOCALAPPDATA").expect("Windows user profile")).join("Folio")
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
struct Transfer {
    gallery: Gallery,
    control: Arc<AtomicU8>,
    done: usize,
    status: String,
}
struct Desk {
    focus: FocusHandle,
    input: Entity<input::TextInput>,
    tab: usize,
    lib: Library,
    query: Query,
    items: Vec<Gallery>,
    tags: Vec<Tag>,
    active: Option<Gallery>,
    page: usize,
    images: HashMap<String, Arc<Image>>,
    jobs: Vec<Transfer>,
    status: String,
    tx: Sender<Event>,
    epoch: u64,
    palette: bool,
    sort: bool,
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
    fn receive(&mut self, e: Event) {
        match e {
            Event::Results(id, site, result) if id == self.epoch => match result {
                Ok(data) => {
                    self.status
                        .push_str(&format!("   {} · {}", site.host(), data.len()));
                    for g in &data {
                        for t in &g.tags {
                            if !self.tags.contains(t) {
                                self.tags.push(t.clone())
                            }
                        }
                    }
                    let tx = self.tx.clone();
                    self.items.extend(data.clone());
                    thread::spawn(move || {
                        for g in data {
                            photo(&tx, &g, 0)
                        }
                    });
                }
                Err(msg) => self.status.push_str(&format!("   {} · {msg}", site.host())),
            },
            Event::Results(..) => {}
            Event::Photo(key, data) => {
                let f = if data.starts_with(b"RIFF") {
                    ImageFormat::Webp
                } else if data.starts_with(b"GIF") {
                    ImageFormat::Gif
                } else if data.starts_with(b"\x89PNG") {
                    ImageFormat::Png
                } else {
                    ImageFormat::Jpeg
                };
                if self.images.len() > 150 {
                    self.images.retain(|k, _| {
                        k.ends_with(":0") && self.items.iter().any(|g| k.starts_with(&g.url))
                    })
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
                    job.control.store(3, Ordering::Release)
                }
            }
        }
    }
    fn hints(&self) -> Vec<Tag> {
        self.tags
            .iter()
            .filter(|t| {
                t.matches(&self.query.text) && !self.query.chips.iter().any(|(a, _)| a == *t)
            })
            .take(6)
            .cloned()
            .collect()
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
        if self.query.text.trim().is_empty() && self.query.chips.is_empty() {
            self.status = "Enter a title or choose a tag".into();
            return;
        }
        self.epoch += 1;
        self.tab = 1;
        self.active = None;
        self.items.clear();
        self.status = "Results".into();
        for site in Site::ALL {
            if self.query.source.is_some_and(|s| s != site) {
                continue;
            }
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
            self.save()
        }
        thread::spawn(move || {
            photo(&tx, &g, p);
            if p > 0 && spread && p < g.pages {
                photo(&tx, &g, p + 1)
            }
        });
    }
    fn turn(&mut self, d: isize) {
        if let Some(g) = self.active.clone().filter(|g| g.pages > 0) {
            let p = (self.page as isize
                + d * (if self.lib.spread { 2 } else { 1 }) * (if self.lib.rtl { -1 } else { 1 }))
            .clamp(1, g.pages as isize);
            self.show(g, p as usize)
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
        let tx = self.tx.clone();
        let png = self.lib.png;
        self.jobs.push(Transfer {
            gallery: g.clone(),
            done: 0,
            status: "Downloading".into(),
            control: control.clone(),
        });
        thread::spawn(move || {
            let result = net::archive(&g, &root().join("Downloads"), png, |n| {
                let _ = tx.send_blocking(Event::Progress(g.url.clone(), n));
                while control.load(Ordering::Acquire) == 1 {
                    thread::sleep(std::time::Duration::from_millis(150))
                }
                anyhow::ensure!(control.load(Ordering::Acquire) != 2, "Canceled");
                Ok(())
            });
            let s = match result {
                Ok(()) => "Complete".into(),
                Err(e) => format!("Stopped · {e}"),
            };
            let _ = tx.send_blocking(Event::Finished(g.url, s));
        });
    }
    fn button(
        &self,
        cx: &Context<Self>,
        label: impl Into<String>,
        f: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> AnyElement {
        let label = label.into();
        let accent = label == "Search";
        div()
            .id(ElementId::Name(SharedString::from(label.clone())))
            .px_3()
            .py_2()
            .rounded_sm()
            .cursor_pointer()
            .bg(rgb(if accent {
                if self.lib.dark { 0x6bdba8 } else { 0x006948 }
            } else if self.lib.dark {
                0x253349
            } else {
                0xe5eeff
            }))
            .when(accent, |d| {
                d.text_color(rgb(if self.lib.dark { 0x141a23 } else { 0xffffff }))
            })
            .hover(|d| d.bg(rgb(0x38695e)).text_color(white()))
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
            let tx = self.tx.clone();
            let cached: Vec<_> = self
                .lib
                .entries
                .iter()
                .filter(|g| {
                    !self.images.contains_key(&format!("{}:0", g.url))
                        && net::archive_path(g, &root().join("Downloads"))
                            .is_ok_and(|p| p.is_file())
                })
                .cloned()
                .collect();
            thread::spawn(move || {
                for g in cached {
                    photo(&tx, &g, 0)
                }
            });
        }
        self.tab = i;
        self.active = None;
        self.palette = false;
        self.status.clear()
    }
}
impl Render for Desk {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dark = self.lib.dark;
        let (paper, panel, ink, accent) = if dark {
            (0x141a23, 0x1b2431, 0xdce6f8, 0x6bdba8)
        } else {
            (0xf8f9ff, 0xeff4ff, 0x0b1c30, 0x006948)
        };
        let mut nav = div()
            .flex()
            .flex_col()
            .gap_2()
            .w(px(170.))
            .h_full()
            .bg(rgb(panel))
            .p_3()
            .child(div().text_xl().text_color(rgb(accent)).p_2().child("Folio"));
        for (i, n) in NAV.iter().enumerate() {
            nav = nav.child(self.button(cx, *n, move |s, _, _| s.navigate(i)))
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
            let mut bar = row().id("commands");
            for (i, n) in NAV.iter().enumerate() {
                bar = bar.child(self.button(cx, *n, move |s, _, _| s.navigate(i)))
            }
            body = body.child(bar)
        }
        body = body.child(self.status.clone());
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
                let mut info = row().child(format!("{}   ·   {} pages", g.site.host(), g.pages));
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
                            let g = s.active.as_ref().unwrap();
                            if i == 2 && selected {
                                s.lib.entries.retain(|e| e.url != g.url);
                                s.lib.favorites.retain(|x| x != &g.url);
                                s.lib.later.retain(|x| x != &g.url);
                                s.lib.history.retain(|x| x != &g.url);
                                return;
                            }
                            s.lib.keep(g);
                            match i {
                                0 => toggle(&mut s.lib.favorites, g.url.clone()),
                                1 => toggle(&mut s.lib.later, g.url.clone()),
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
                    let mut tile = div().flex().flex_col();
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
                        .child(format!("{current} / {}", g.pages))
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
                        .child(self.button(cx, "Retry", |s, _, _| s.turn(0))),
                );
                let mut pics = div()
                    .flex()
                    .w_full()
                    .h(px(650.))
                    .flex_shrink_0()
                    .when(self.lib.rtl, |d| d.flex_row_reverse());
                for p in current..=(current + usize::from(self.lib.spread)).min(g.pages) {
                    pics = if let Some(pic) = self.images.get(&format!("{}:{p}", g.url)) {
                        pics.child(
                            img(pic.clone())
                                .flex_1()
                                .h_full()
                                .object_fit(ObjectFit::Contain),
                        )
                    } else {
                        pics.child(format!("Page {p}…"))
                    };
                }
                body = body.child(pics)
            }
        } else if self.tab == 7 {
            body = body.child(self.button(
                cx,
                if dark {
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
            body = body.child("Accounts   ·   Windows Credential Manager");
            for site in [Site::Ex, Site::Nh] {
                let mut bar = row().id(site.host()).child(site.host());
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
        } else if self.tab == 3 {
            body = body.child(root().join("Downloads").display().to_string());
            for g in &self.lib.entries {
                if net::archive_path(g, &root().join("Downloads")).is_ok_and(|p| p.is_file()) {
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
            for (i, j) in self.jobs.iter().enumerate() {
                let state = j.control.load(Ordering::Acquire);
                let mut bar = row()
                    .id(("job", i))
                    .child(j.gallery.title.clone())
                    .child(format!(
                        "{} / {}   {}",
                        if j.status == "Complete" {
                            j.gallery.pages
                        } else {
                            j.done
                        },
                        j.gallery.pages,
                        j.status
                    ));
                if state < 2 {
                    bar = bar
                        .child(self.button(
                            cx,
                            if state == 0 { "Pause" } else { "Resume" },
                            move |s, _, _| s.jobs[i].control.store(1 - state, Ordering::Release),
                        ))
                        .child(self.button(cx, "Cancel", move |s, _, _| {
                            s.jobs[i].control.store(2, Ordering::Release)
                        }))
                }
                if state == 3 {
                    if j.status != "Complete" {
                        bar = bar.child(self.button(cx, "Retry", move |s, _, _| {
                            let j = s.jobs.remove(i);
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
            if self.tab == 1 {
                let mut bar = row()
                    .child(div().flex_1().text_color(black()).child(self.input.clone()))
                    .child(self.button(cx, "Search", |s, _, _| s.search()));
                bar = bar.child(self.button(cx, "Reset", |s, w, c| {
                    s.input.update(c, |i, c| i.reset(w, c));
                    s.query = Query::default();
                    s.items.clear();
                    s.epoch += 1;
                    s.status.clear()
                }));
                body = body.child(bar);
                let mut sites = row();
                for choice in [None, Some(Site::Eh), Some(Site::Ex), Some(Site::Nh)] {
                    let name = choice.map_or("All sources", Site::host);
                    sites = sites.child(self.button(
                        cx,
                        format!(
                            "{}{name}",
                            if self.query.source == choice {
                                "✓ "
                            } else {
                                ""
                            }
                        ),
                        move |s, _, _| s.query.source = choice,
                    ))
                }
                body = body.child(sites);
                let mut chips = row();
                for (i, (tag, no)) in self.query.chips.iter().enumerate() {
                    chips = chips.child(
                        row()
                            .id(("chip", i))
                            .child(self.button(
                                cx,
                                format!("{} {}", if *no { "−" } else { "+" }, tag.name),
                                move |s, _, _| s.query.chips[i].1 ^= true,
                            ))
                            .child(self.button(cx, "×", move |s, _, _| {
                                s.query.chips.remove(i);
                            })),
                    )
                }
                body = body.child(chips);
                let mut hints = row();
                for (i, t) in self.hints().into_iter().enumerate() {
                    let mut hint = row()
                        .id(("suggest", i))
                        .when(self.hint == Some(i), |v| {
                            v.border_1().border_color(rgb(accent))
                        })
                        .child(format!("{} · {}", t.kind, t.name));
                    for no in [false, true] {
                        let tag = t.clone();
                        hint = hint.child(self.button(
                            cx,
                            if no { "−" } else { "+" },
                            move |s, w, c| {
                                s.query.add(tag.clone(), no);
                                s.input.update(c, |i, c| i.reset(w, c));
                                s.query.text.clear()
                            },
                        ))
                    }
                    hints = hints.child(hint)
                }
                body = body.child(hints);
                let mut searches = row().child(self.button(cx, "Save search", |s, _, _| {
                    if !s.lib.searches.contains(&s.query) {
                        s.lib.searches.push(s.query.clone())
                    }
                }));
                for (i, q) in self.lib.searches.iter().enumerate() {
                    searches = searches.child(
                        row()
                            .id(("saved", i))
                            .child(self.button(cx, q.compile(Site::Nh), move |s, w, c| {
                                s.query = s.lib.searches[i].clone();
                                let v = s.query.text.clone();
                                s.input.update(c, |t, c| {
                                    t.reset(w, c);
                                    t.content = v.into()
                                });
                                s.search()
                            }))
                            .child(self.button(cx, "Delete", move |s, _, _| {
                                s.lib.searches.remove(i);
                            })),
                    )
                }
                body = body.child(searches)
            }
            body = body.child(
                row()
                    .child(self.button(
                        cx,
                        if self.lib.list { "Grid" } else { "List" },
                        |s, _, _| s.lib.list = !s.lib.list,
                    ))
                    .child(self.button(
                        cx,
                        if self.sort { "Original order" } else { "A–Z" },
                        |s, _, _| s.sort = !s.sort,
                    )),
            );
            let mut items: Vec<_> = match self.tab {
                1 => self.items.iter().collect(),
                0 | 4 => self
                    .lib
                    .history
                    .iter()
                    .filter_map(|url| self.lib.entries.iter().find(|g| g.url == *url))
                    .collect(),
                _ => self
                    .lib
                    .entries
                    .iter()
                    .filter(|g| match self.tab {
                        5 => self.lib.favorites.contains(&g.url),
                        6 => self.lib.later.contains(&g.url),
                        _ => true,
                    })
                    .collect(),
            };
            if self.tab == 0 {
                if let Some(g) = items.first() {
                    let book = (*g).clone();
                    let p = self.lib.progress.get(&book.url).copied().unwrap_or(1);
                    body = body.child(self.button(
                        cx,
                        format!("Continue reading · {} · Page {p}", book.title),
                        move |s, w, c| {
                            w.focus(&s.focus, c);
                            s.show(book.clone(), p)
                        },
                    ));
                }
                items = self.lib.entries.iter().rev().collect();
            }
            if self.sort {
                items.sort_by_key(|g| g.title.to_lowercase())
            }
            if items.is_empty() && self.tab != 1 {
                body = body.child(self.button(cx, "Discover galleries", |s, _, _| s.navigate(1)))
            }
            let mut cards = row().flex_shrink_0();
            for (i, g) in items.iter().enumerate() {
                let gallery = (*g).clone();
                let mut card = div()
                    .id(("book", i))
                    .bg(rgb(panel))
                    .p_3()
                    .flex()
                    .gap_2()
                    .cursor_pointer()
                    .when(self.lib.list, |d| d.w_full().items_center())
                    .when(!self.lib.list, |d| d.w(px(212.)).flex_col())
                    .hover(|d| d.border_1().border_color(rgb(accent)))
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
                            .child(div().text_xs().text_color(rgb(accent)).child(format!(
                                "{} · {} / {} pages",
                                g.site.host(),
                                self.lib.progress.get(&g.url).unwrap_or(&0),
                                g.pages
                            )))
                            .child(
                                g.tags
                                    .iter()
                                    .take(4)
                                    .map(|t| t.name.clone())
                                    .collect::<Vec<_>>()
                                    .join(" · "),
                            ),
                    ),
                )
            }
            body = body.child(cards)
        }
        div()
            .size_full()
            .bg(rgb(paper))
            .text_color(rgb(ink))
            .font_family("Segoe UI")
            .text_size(px(13.))
            .flex()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|s, e: &KeyDownEvent, w, c| {
                match e.keystroke.key.as_str() {
                    "k" if e.keystroke.modifiers.control => s.palette = !s.palette,
                    "f" if e.keystroke.modifiers.control => {
                        s.navigate(1);
                        w.focus(&s.input.focus_handle(c), c)
                    }
                    "down" | "up" if s.tab == 1 && s.active.is_none() => {
                        let count = s.hints().len();
                        if count > 0 {
                            s.hint = Some(if e.keystroke.key == "down" {
                                s.hint.map_or(0, |i| (i + 1) % count)
                            } else {
                                s.hint.map_or(count - 1, |i| (i + count - 1) % count)
                            })
                        }
                    }
                    "enter" if s.tab == 1 && s.active.is_none() && s.hint.is_some() => {
                        if let Some(t) = s.hints().get(s.hint.take().unwrap()) {
                            s.query.add(t.clone(), e.keystroke.modifiers.shift);
                            s.input.update(c, |i, c| i.reset(w, c));
                            s.query.text.clear();
                            s.save();
                        }
                    }
                    "enter" if s.tab == 1 && s.active.is_none() => s.search(),
                    "escape" => {
                        s.active = None;
                        s.hint = None;
                        s.palette = false
                    }
                    "left" if s.active.is_some() && s.page > 0 => s.turn(-1),
                    "right" if s.active.is_some() && s.page > 0 => s.turn(1),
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
                    let tags = ["full color", "story arc", "webtoon", "rough translation"]
                        .into_iter()
                        .map(|t| Tag::new("tag", t))
                        .chain(
                            ["english", "japanese", "chinese", "spanish"]
                                .into_iter()
                                .map(|t| Tag::new("language", t)),
                        )
                        .collect();
                    Desk {
                        focus,
                        input,
                        lib,
                        tx,
                        tags,
                        query: Query::default(),
                        tab: 1,
                        items: vec![],
                        active: None,
                        page: 0,
                        images: HashMap::new(),
                        jobs: vec![],
                        status: "Choose a tag or type a title".into(),
                        epoch: 0,
                        palette: false,
                        sort: false,
                        hint: None,
                        preview: 1,
                    }
                })
            },
        )
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}
