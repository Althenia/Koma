use super::*;
use crate::ui::motion::book_rise;
use koma_desktop::book::{
    self, BookTab, DownloadStep, Facts, download_step, link_label, links, page_span,
};
use koma_desktop::pictures::size_text;
use net::community::Topic;

mod memo;
mod tilt;
pub(in crate::ui) use memo::DetailMemo;

const DIAMOND: &[u8] =
    b"<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 8 8'><path fill='currentColor' d='M4 0L8 4L4 8L0 4Z'/></svg>";

fn ground_fade(hex: u32, alpha: u32) -> Hsla {
    rgba((hex << 8) | (alpha & 0xff)).into()
}

const MENU: &str = "book-menu";
const TAG_MENU: &str = "tag-menu";

impl Desk {
    pub(in crate::ui) fn reset_book_scroll(&mut self) {
        self.reader.detail_scroll = ScrollHandle::new();
    }

    pub(in crate::ui) fn reset_detail(&mut self) {
        self.stop_book_reads();
        self.reader.detail.clear();
        self.reader.refreshing = false;
        self.reader.confirm = None;
        let generation = self.community.pane.generation.wrapping_add(1);
        self.community.pane = Default::default();
        self.community.pane.generation = generation;
    }
    fn stop_book_reads(&mut self) {
        if let Some(control) = self.community.pane.reading.take() {
            control.cancel();
            self.reader.refreshing = false;
        }
        self.community.stop_reading();
        self.sources.stop_reading();
    }
    pub(in crate::ui) fn detail_back(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let state = &mut self.community.pane;
        if state.tab == BookTab::Download && self.sources.leave_review() {
            self.reader.detail_scroll = ScrollHandle::new();
        } else if state.all_comments {
            state.all_comments = false;
        } else if self.reader.confirm.is_some() {
            self.reader.confirm = None;
        } else if let Some((book, scroll, preview, data)) = state.versions.pop() {
            if let Some(control) = state.reading.take() {
                control.cancel();
            }
            state.generation = state.generation.wrapping_add(1);
            state.error.clear();
            state.following = false;
            state.held = false;
            state.disk = None;
            state.data = data;
            self.reader.refreshing = false;
            self.reader.detail.clone_from(&book.url);
            self.reader.detail_scroll = scroll;
            self.reader.preview = preview;
            self.revealed = None;
            self.active = Some(book);
            let tab = self.community.pane.tab;
            self.open_tab(tab, w, cx);
        } else {
            self.reset_detail();
            return false;
        }
        self.focus.focus(w, cx);
        cx.notify();
        true
    }
    pub(in crate::ui) fn can_resume_detail(&self) -> bool {
        let pane = &self.community.pane;
        !pane.all_comments
            && !pane.following
            && !self.layer_open(MENU)
            && !self.layer_open(TAG_MENU)
            && self.reader.confirm.is_none()
    }
    pub(in crate::ui) fn resume_detail(
        &mut self,
        g: Gallery,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let page = self
            .lib
            .progress
            .get(&g.url)
            .copied()
            .unwrap_or(1)
            .clamp(1, g.pages.max(1));
        self.open_reader(g, page, w, cx);
    }
    pub(in crate::ui) fn band_narrow(&self) -> bool {
        self.available < koma_desktop::frame::SNUG
    }
    pub(in crate::ui) fn band_height(&self) -> f32 {
        book::height(self.book_view())
    }
    fn queued(&self, g: &Gallery) -> bool {
        self.lib
            .transfers
            .iter()
            .any(|job| job.gallery.url == g.url)
    }
    fn chosen_original(&self, g: &Gallery) -> bool {
        g.site == Site::Nh
            || self
                .community
                .pane
                .original
                .unwrap_or(self.lib.transfer_options.original)
    }
    fn chosen_group(&self) -> String {
        self.community
            .pane
            .group
            .clone()
            .unwrap_or_else(|| self.lib.transfer_options.preferred_group().to_owned())
    }
    /// One press of Download: queue the book with the chosen pictures and group
    /// and show its progress, or show the choices when Settings ask for them.
    pub(in crate::ui) fn start_download(
        &mut self,
        g: Gallery,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let step = download_step(
            self.offline(&g),
            self.queued(&g),
            self.lib.transfer_options.needs_picker(g.site),
        );
        match step {
            DownloadStep::Saved => self.navigate(3, cx),
            DownloadStep::Watch | DownloadStep::Choose => self.open_tab(BookTab::Download, w, cx),
            DownloadStep::Start => {
                self.open_tab(BookTab::Download, w, cx);
                let (original, group) = (self.chosen_original(&g), self.chosen_group());
                self.download_as(g, original, group);
            }
        }
    }
    fn follow_version(&mut self, target: String, w: &mut Window, cx: &mut Context<Self>) {
        let pane = &mut self.community.pane;
        if pane.following {
            return;
        }
        pane.following = true;
        let generation = pane.generation;
        let url = self.reader.detail.clone();
        let task = cx.background_spawn(async move { net::open_link(&target) });
        cx.spawn_in(w, async move |this, c| {
            let result = task.await;
            let _ = this.update_in(c, |s, w, cx| {
                let pane = &mut s.community.pane;
                if generation != pane.generation {
                    return;
                }
                pane.following = false;
                cx.notify();
                if s.page != 0 || s.active.as_ref().is_none_or(|v| v.url != url) || s.lock.locked()
                {
                    return;
                }
                match result {
                    Ok((book, 0)) if !s.lib.blocking.gallery(&book) => {
                        if let Some(previous) = s.active.clone() {
                            pane.versions.push((
                                previous,
                                s.reader.detail_scroll.clone(),
                                s.reader.preview,
                                pane.data.take(),
                            ));
                        }
                        s.details(book, w, cx);
                    }
                    Ok(_) => s.status = "This version is hidden by local rules.".into(),
                    Err(e) => s.status = format!("Could not open this version. {e}"),
                }
            });
        })
        .detach();
    }
    fn fetch_details(&mut self, refresh: bool, cx: &mut Context<Self>) {
        let Some(g) = self.active.clone().filter(|g| g.site != Site::Local) else {
            return;
        };
        if self.reader.refreshing {
            return;
        }
        self.reader.refreshing = true;
        self.community.pane.error.clear();
        let generation = self.community.pane.generation;
        let url = g.url.clone();
        let control = ReadControl::default();
        self.community.pane.reading = Some(control.clone());
        let job = cx.background_spawn(async move {
            control.run(|| {
                if refresh {
                    net::gallery::refresh(&g).map(|(data, book)| (data, Some(book)))
                } else {
                    net::gallery::details(&g).map(|data| (data, None))
                }
            })
        });
        cx.spawn(async move |view, cx| {
            let result = job.await;
            let _ = view.update(cx, |s, cx| {
                if generation != s.community.pane.generation {
                    return;
                }
                s.reader.refreshing = false;
                s.community.pane.reading = None;
                cx.notify();
                if s.active.as_ref().is_none_or(|item| item.url != url) {
                    return;
                }
                match result {
                    Ok((data, book)) => {
                        let seen = &mut s.community.seen;
                        seen.retain(|(known, _)| known != &url);
                        if seen.len() >= 32 {
                            seen.remove(0);
                        }
                        seen.push((url.clone(), data.clone()));
                        s.community.pane.data = Some(data);
                        let Some(mut new) = book else {
                            return;
                        };
                        if s.page != 0 || new.url != url || new.pages == 0 {
                            s.community.pane.error =
                                "Gallery changed. Refresh before continuing.".into();
                            return;
                        }
                        if let Some(saved) = s.lib.entries.iter_mut().find(|item| item.url == url) {
                            new.restore_local_tags(saved);
                            saved.clone_from(&new);
                            if let Some(p) = s.lib.progress.get_mut(&url) {
                                *p = (*p).clamp(1, new.pages);
                            }
                            s.save();
                        } else {
                            new.tags.retain(|tag| tag.kind != "local");
                        }
                        s.active = Some(new);
                        s.clear_book_images(&url, cx);
                        s.invalidate();
                        s.status = "Gallery refreshed.".into();
                    }
                    Err(e) => {
                        s.community.pane.error =
                            format!("{} Showing previous details.", s.site_error(&e.to_string()));
                    }
                }
            });
        })
        .detach();
    }
    fn shown_book(&mut self, cx: &mut Context<Self>) -> Option<Gallery> {
        let mut g = self.active.clone()?;
        if let Some(saved) = self.lib.entries.iter().find(|entry| entry.url == g.url) {
            g.restore_local_tags(saved);
        } else if g.site != Site::Local {
            g.tags.retain(|tag| tag.kind != "local");
        }
        if g.url != self.reader.detail {
            self.reader.detail.clone_from(&g.url);
            self.reader.detail_scroll = ScrollHandle::new();
            self.reader.preview = self.lib.progress.get(&g.url).copied().unwrap_or(1);
            self.reader.confirm = None;
            self.stop_book_reads();
            self.reader.refreshing = false;
            let pane = &mut self.community.pane;
            pane.generation = pane.generation.wrapping_add(1);
            pane.error.clear();
            pane.data = None;
            pane.tab = BookTab::Pages;
            pane.all_comments = false;
            pane.original = None;
            pane.group = None;
            pane.following = false;
            pane.held = false;
            pane.disk = None;
            self.check_account();
            self.community.select(&g.url, cx);
            let known = self.community.seen.iter().find(|(url, _)| url == &g.url);
            if let Some(data) = known.map(|(_, data)| data.clone()) {
                self.community.pane.data = Some(data);
            } else {
                self.fetch_details(false, cx);
            }
            if g.site == Site::Ex {
                self.load_watch_colors(cx);
            }
        }
        let held = g.site == Site::Local || self.offline(&g);
        if held != self.community.pane.held {
            self.community.pane.held = held;
            self.community.pane.disk = None;
            if held {
                self.read_disk_size(g.clone(), cx);
            }
        }
        Some(g)
    }
    fn read_disk_size(&mut self, g: Gallery, cx: &mut Context<Self>) {
        let folder = self.downloads_dir();
        let generation = self.community.pane.generation;
        let url = g.url.clone();
        let job = cx.background_spawn(async move {
            let path = if g.site == Site::Local {
                net::local::local_path(&g).map(std::path::Path::to_path_buf)
            } else {
                net::archive_path(&g, &folder)
            };
            path.ok().and_then(|path| book::disk_size(&path))
        });
        cx.spawn(async move |view, cx| {
            let size = job.await;
            let _ = view.update(cx, |s, cx| {
                let open = s.active.as_ref().is_some_and(|g| g.url == url);
                if open && generation == s.community.pane.generation {
                    s.community.pane.disk = size;
                    cx.notify();
                }
            });
        })
        .detach();
    }
    pub(in crate::ui) fn load_similar(&mut self, cx: &mut Context<Self>) {
        let Some(g) = self.active.clone() else {
            return;
        };
        if self.community.similar.is_some() || self.community.similar_reading.is_some() {
            return;
        }
        let related = g
            .url
            .trim_end_matches('/')
            .rsplit('/')
            .next()
            .and_then(|id| id.parse().ok())
            .filter(|_| g.site == Site::Nh);
        let site = if g.site == Site::Local {
            Site::Ex
        } else {
            g.site
        };
        let query = detail_search(site, &self.book_title(&g), false).map(|(query, _)| query);
        let control = ReadControl::default();
        self.community.similar_reading = Some(control.clone());
        let reading = control.clone();
        let job = cx.background_spawn(async move {
            reading.run(|| match (related, query) {
                (Some(id), _) => {
                    Ok(
                        net::feed_page(Site::Nh, net::Feed::Related(id), &Query::default(), None)?
                            .rows,
                    )
                }
                (None, Some(query)) => net::search(site, &query),
                _ => Ok(vec![]),
            })
        });
        cx.spawn(async move |view, cx| {
            let result = job.await;
            let _ = view.update(cx, |s, cx| {
                let current = s.community.similar_reading.as_ref();
                if current.is_none_or(|c| !c.same_read(&control)) {
                    return;
                }
                s.community.similar_reading = None;
                s.community.similar = Some(match result {
                    Ok(books) => Ok(books
                        .into_iter()
                        .filter(|book| book.url != g.url && !s.lib.blocking.gallery(book))
                        .take(4)
                        .collect()),
                    Err(e) => Err(e.to_string()),
                });
                cx.notify();
            });
        })
        .detach();
    }
    fn similar_wall(&self, width: f32, cx: &Context<Self>) -> Div {
        let t = self.theme();
        let books = match &self.community.similar {
            None => return column().child(meta("Loading…", t)),
            Some(Err(message)) => {
                return column()
                    .items_start()
                    .child(told(message.clone(), t).text_color(rgb(t.amber)))
                    .child(self.button(
                        cx,
                        "similar-retry",
                        ButtonKind::Quiet,
                        "Try again",
                        |s, _, c| {
                            s.community.similar = None;
                            s.load_similar(c);
                        },
                    ));
            }
            Some(Ok(books)) if books.is_empty() => {
                return column().child(meta("No similar books found.", t));
            }
            Some(Ok(books)) => books,
        };
        let tile = ((width - 24.) / 4.).clamp(48., 132.);
        let mut wall = row().items_start().gap(px(8.));
        for (index, book) in books.iter().enumerate() {
            let open = book.clone();
            wall = wall.child(
                self.trigger(
                    format!("similar-{index}"),
                    book.title.clone(),
                    cx,
                    move |s, w, c| s.details(open.clone(), w, c),
                )
                .flex()
                .flex_col()
                .w(px(tile + 4.))
                .child(div().rounded(px(6.)).overflow_hidden().child(self.cover(
                    book,
                    tile,
                    tile * 1.5,
                )))
                .child(div().w_full().truncate().child(book.title.clone())),
            );
        }
        wall
    }
    pub(in crate::ui) fn book_title(&self, g: &Gallery) -> String {
        let Some(data) = self
            .community
            .pane
            .data
            .as_ref()
            .filter(|_| self.reader.detail == g.url)
        else {
            return g.title.clone();
        };
        if self.lib.details.japanese && !data.japanese.is_empty() {
            data.japanese.clone()
        } else if data.title.is_empty() {
            g.title.clone()
        } else {
            data.title.clone()
        }
    }
    fn uploader(&self, g: &Gallery) -> Option<String> {
        self.community
            .pane
            .data
            .as_ref()
            .filter(|_| self.reader.detail == g.url)
            .map(|d| d.uploader.clone())
            .filter(|name| !name.is_empty())
            .or_else(|| {
                g.tags
                    .iter()
                    .find(|t| t.kind == "uploader")
                    .map(|t| t.name.clone())
            })
    }
    fn matching_books(
        &mut self,
        site: Site,
        term: &str,
        uploader: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((query, filters)) = detail_search(site, term, uploader) else {
            self.status = "No searchable title available.".into();
            return;
        };
        self.search_site(query, filters, w, cx);
    }
    fn shelve(&mut self, g: &Gallery, favorite: bool) {
        self.lib.keep(g);
        toggle(
            if favorite {
                &mut self.lib.favorites
            } else {
                &mut self.lib.later
            },
            g.url.clone(),
        );
        self.invalidate();
        self.save();
    }
    pub(in crate::ui) fn open_book_at(
        &mut self,
        g: &Gallery,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.active.as_ref().is_none_or(|open| open.url != g.url) {
            self.details(g.clone(), w, cx);
        }
        self.shown_book(cx);
    }
    pub(in crate::ui) fn book_menu(
        &mut self,
        g: Gallery,
        place: Point<Pixels>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.community.menu = Some((g, place));
        if !self.layer_open(MENU) {
            self.toggle_layer(MENU, w, cx);
        }
        cx.notify();
    }
    fn open_tag_menu(
        &mut self,
        tag: Tag,
        place: Point<Pixels>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.community.tag_menu = Some((tag, place));
        if !self.layer_open(TAG_MENU) {
            self.toggle_layer(TAG_MENU, w, cx);
        }
        cx.notify();
    }
    fn tag_menu_layer(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let (tag, place) = self
            .community
            .tag_menu
            .as_ref()
            .filter(|_| self.layer_open(TAG_MENU))?;
        let items = book::TAG_SEARCHES
            .into_iter()
            .map(|(label, without)| {
                let tag = tag.clone();
                let id = if without {
                    "tag-search-without"
                } else {
                    "tag-search-with"
                };
                MenuItem::new(id, label, move |s, w, c| {
                    if without {
                        s.exclude_tag(tag.clone(), w, c);
                    } else {
                        s.search_tag(tag.clone(), w, c);
                    }
                })
            })
            .collect();
        Some(
            deferred(
                anchored()
                    .position(*place)
                    .snap_to_window_with_margin(px(8.))
                    .child(self.popover(Some(220.), self.menu(cx, "tag-menu-items", items))),
            )
            .into_any_element(),
        )
    }
    pub(in crate::ui) fn book_menu_layer(&self, cx: &Context<Self>) -> Option<AnyElement> {
        if self.layer_open(TAG_MENU) {
            return self.tag_menu_layer(cx);
        }
        let (g, place) = self
            .community
            .menu
            .as_ref()
            .filter(|_| self.layer_open(MENU))?;
        let items = self.book_menu_items(g);
        Some(
            deferred(
                anchored()
                    .position(*place)
                    .snap_to_window_with_margin(px(8.))
                    .child(self.popover(Some(290.), self.menu(cx, "book-menu-items", items))),
            )
            .into_any_element(),
        )
    }
    fn book_menu_items(&self, g: &Gallery) -> Vec<MenuItem> {
        let mut items = vec![];
        let item =
            |id: &'static str,
             label: &'static str,
             act: fn(&mut Desk, Gallery, &mut Window, &mut Context<Desk>)| {
                let book = g.clone();
                MenuItem::new(id, label, move |s, w, c| act(s, book.clone(), w, c))
            };
        let progress = self.lib.progress.get(&g.url).copied();
        let data = self
            .community
            .pane
            .data
            .as_ref()
            .filter(|_| self.reader.detail == g.url);
        if g.pages > 0 {
            let book = g.clone();
            let read = book::read_label(restore::on_device(self, g), progress, |key| self.tr(key));
            items.push(
                MenuItem::new("menu-read", read, move |s, w, c| {
                    s.resume_detail(book.clone(), w, c)
                })
                .key("Space"),
            );
        }
        items.push(item("menu-open", "Open", |s, g, w, c| s.open_book_at(&g, w, c)).key("Enter"));
        items.push(MenuItem::rule());
        if g.site != Site::Local && g.pages > 0 {
            items.push(item("menu-download", "Download", |s, g, w, c| {
                s.open_book_at(&g, w, c);
                s.start_download(g, w, c);
            }));
        }
        items.push(
            item("menu-favorite", "Favorite", |s, g, _, _| s.shelve(&g, true))
                .key("V")
                .on(self.lib.favorites.contains(&g.url)),
        );
        items.push(
            item("menu-later", "Read later", |s, g, _, _| s.shelve(&g, false))
                .key("L")
                .on(self.lib.later.contains(&g.url)),
        );
        items.push(item("menu-folder", "Move to folder…", Desk::pick_folder));
        items.extend(self.restore_menu_items(g));
        items.push(MenuItem::rule());
        items.push(item("menu-similar", "Find similar titles", |s, g, w, c| {
            let title = s.book_title(&g);
            let site = if g.site == Site::Local {
                Site::Ex
            } else {
                g.site
            };
            s.matching_books(site, &title, false, w, c);
        }));
        if g.site == Site::Ex && self.uploader(g).is_some() {
            items.push(item(
                "menu-uploader",
                "More from this uploader",
                |s, g, w, c| {
                    if let Some(name) = s.uploader(&g) {
                        s.matching_books(g.site, &name, true, w, c);
                    }
                },
            ));
        }
        items.push(item("menu-copy-title", "Copy title", |s, g, _, c| {
            let title = s.book_title(&g);
            s.status = if copy_text(&title, c) {
                "Title copied."
            } else {
                CLIPBOARD_BUSY
            }
            .into();
        }));
        if g.site == Site::Local {
            items.push(item("menu-cover", "Choose cover", |s, g, w, c| {
                s.choose_cover(&g, w, c)
            }));
            if g.url.contains("-site.") && (g.url.ends_with(".zip") || g.url.ends_with(".cbz")) {
                items.push(item(
                    "menu-extract",
                    "Extract pages and keep archive",
                    |s, g, w, c| {
                        s.open_book_at(&g, w, c);
                        s.open_tab(BookTab::Download, w, c);
                    },
                ));
            }
        } else {
            items.push(
                item("menu-copy-link", "Copy link", |s, g, _, c| {
                    s.status = if copy_text(&g.url, c) {
                        "Gallery link copied."
                    } else {
                        CLIPBOARD_BUSY
                    }
                    .into();
                })
                .key("Ctrl+C"),
            );
            items.push(item("menu-copy-koma", "Copy Koma link", |s, g, _, c| {
                s.status = match koma_desktop::instance::share_address(&g.url) {
                    Ok(link) if copy_text(&link, c) => {
                        "Koma link copied. Open with the installed app or paste into Commands."
                    }
                    Ok(_) => CLIPBOARD_BUSY,
                    Err(_) => "This book has no Koma link.",
                }
                .into();
            }));
            items.push(item("menu-browser", "Open in the browser", |s, g, _, c| {
                s.provider_page(&g.url, c)
            }));
            items.push(item("menu-refresh", "Refresh gallery", |s, g, w, c| {
                s.open_book_at(&g, w, c);
                s.fetch_details(true, c);
            }));
        }
        if let Some(data) = data
            && !data.japanese.is_empty()
            && data.japanese != data.title
        {
            items.push(item(
                "menu-japanese",
                if self.lib.details.japanese {
                    "Use original title"
                } else {
                    "Use Japanese title"
                },
                |s, _, _, _| {
                    s.lib.details.japanese = !s.lib.details.japanese;
                    s.save();
                },
            ));
        }
        if g.site == Site::Nh {
            items.push(item("menu-related", "Related books", |s, g, w, c| {
                s.related(&g, w, c)
            }));
            items.push(item(
                "menu-nh-favorite",
                "nhentai favorites",
                |s, g, w, c| {
                    s.open_book_at(&g, w, c);
                    s.open_account(Topic::Favorite, w, c);
                },
            ));
            items.push(item(
                "menu-nh-blacklist",
                "Tags blocked by your account",
                |s, g, w, c| {
                    s.open_book_at(&g, w, c);
                    s.open_account(Topic::Blacklist, w, c);
                },
            ));
        }
        if g.pages > 0 {
            items.push(item(
                "menu-previews-larger",
                "Larger previews",
                |s, _, _, _| {
                    s.lib.details.columns = (s.preview_columns() - 1).max(2) as u8;
                    s.save();
                },
            ));
            items.push(item(
                "menu-previews-smaller",
                "Smaller previews",
                |s, _, _, _| {
                    s.lib.details.columns = (s.preview_columns() + 1).min(8) as u8;
                    s.save();
                },
            ));
        }
        items.push(MenuItem::rule());
        if g.artist().is_some() {
            items.push(item(
                "menu-block-artist",
                "Block this artist",
                |s, g, _, _| {
                    if let Some(artist) = g.artist() {
                        s.quick_block(BlockField::Tag, &format!("artist:{artist}"));
                    }
                },
            ));
        }
        if self.uploader(g).is_some() {
            items.push(item(
                "menu-block-uploader",
                "Block uploader",
                |s, g, _, _| {
                    if let Some(name) = s.uploader(&g) {
                        s.quick_block(BlockField::Uploader, &name);
                    }
                },
            ));
        }
        items.push(item("menu-block-title", "Block title", |s, g, _, _| {
            s.quick_block(BlockField::Title, &g.title)
        }));
        if g.site != Site::Local {
            items.push(item("menu-hide", "Hide this book", |s, g, _, _| {
                s.quick_block(BlockField::Gallery, &g.url)
            }));
        }
        items.push(MenuItem::rule());
        if let Some(page) = progress {
            let place = self.lib.history.iter().position(|url| url == &g.url);
            let mut record = self
                .tr("Page {page} of {pages}")
                .replace("{page}", &page.to_string())
                .replace("{pages}", &g.pages.to_string());
            if let Some(index) = place {
                record.push_str(&format!(" · #{} {}", index + 1, self.tr("in History")));
            }
            items.push(MenuItem::new("menu-record", record, |s, _, c| {
                s.navigate(4, c)
            }));
            if place.is_some() {
                items.push(item("menu-forget", "Remove from History", |s, g, _, _| {
                    s.lib.forget_history(&g.url);
                    s.invalidate();
                    s.save();
                }));
            }
            items.push(item("menu-reset", "Reset progress", |s, g, w, c| {
                s.open_book_at(&g, w, c);
                s.reader.confirm = Some("reset");
            }));
        }
        if self.lib.entries.iter().any(|entry| entry.url == g.url) {
            items.push(
                item("menu-remove", "Remove from Library", |s, g, w, c| {
                    s.open_book_at(&g, w, c);
                    s.reader.confirm = Some("remove");
                })
                .danger(),
            );
        } else {
            items.push(item("menu-keep", "Add to Library", |s, g, _, _| {
                s.lib.keep(&g);
                s.invalidate();
                s.save();
            }));
        }
        items
    }
    fn confirm_removal(&self, cx: &Context<Self>) -> Div {
        let remove = self.reader.confirm == Some("remove");
        column()
            .gap(px(8.))
            .mt(px(22.))
            .child(self.tr(if remove {
                "Remove from your library, shelves and history? Files stay on disk."
            } else {
                "Clear your reading position and history for this book?"
            }))
            .child(
                row()
                    .gap(px(20.))
                    .child(self.button(
                        cx,
                        "detail-confirm",
                        ButtonKind::Danger,
                        if remove {
                            "Remove from Library"
                        } else {
                            "Reset progress"
                        },
                        move |s, _, _| {
                            if let Some(g) = &s.active {
                                if remove {
                                    s.lib.remove(&g.url);
                                    if let Some(active) = s.active.as_mut() {
                                        active.tags.retain(|tag| tag.kind != "local");
                                    }
                                } else {
                                    s.lib.reset_progress(&g.url);
                                }
                                s.reader.confirm = None;
                                s.invalidate();
                                s.save();
                            }
                        },
                    ))
                    .child(self.button(
                        cx,
                        "detail-cancel",
                        ButtonKind::Quiet,
                        "Cancel",
                        |s, _, _| s.reader.confirm = None,
                    )),
            )
    }
    fn hero_cta(
        &self,
        cx: &Context<Self>,
        id: impl Into<SharedString>,
        kind: ButtonKind,
        icon: Icon,
        label: impl Caption,
        f: impl Fn(&mut Desk, &mut Window, &mut Context<Desk>) + 'static,
    ) -> AnyElement {
        let t = self.theme();
        let label = local_label(label, cx);
        let (ink, bg, hover) = match kind {
            ButtonKind::Primary => (
                t.on_accent,
                t.accent,
                koma_desktop::theme::mix(t.accent, t.ink, 0.16),
            ),
            ButtonKind::Accent => (t.accent, t.hover, t.selected),
            ButtonKind::Selected => (t.accent, t.selected, t.hover),
            _ => (t.ink, t.hover, t.selected),
        };
        let (drop, blur, shade) = if t.is_dark() {
            (4., 12., 0x04070670)
        } else {
            (3., 8., 0x181c1724)
        };
        self.labeled_trigger(id, label.clone(), false, cx, f)
            .flex()
            .items_center()
            .flex_shrink_0()
            .h(px(44.))
            .px(px(18.))
            .gap(px(9.))
            .rounded(px(12.))
            .font_weight(FontWeight::SEMIBOLD)
            .bg(rgb(bg))
            .text_color(rgb(ink))
            .shadow(vec![
                BoxShadow::new(px(0.), px(drop), rgba(shade).into()).blur_radius(px(blur)),
            ])
            .focus_visible(move |s| {
                s.border_color(rgb(if kind == ButtonKind::Primary {
                    t.ink
                } else {
                    t.accent
                }))
            })
            .hover(move |h| h.bg(rgb(hover)))
            .child(icon.draw(16., ink))
            .child(div().min_w_0().truncate().child(label))
            .into_any_element()
    }
    fn hero_primary_actions(&self, g: &Gallery, cx: &Context<Self>) -> Div {
        let t = self.theme();
        let progress = self
            .lib
            .progress
            .get(&g.url)
            .map(|p| (*p).clamp(1, g.pages.max(1)));
        let mut actions = row().flex_wrap().items_center().gap(px(10.));
        if g.pages > 0 {
            let label = book::read_label(restore::on_device(self, g), progress, |key| self.tr(key));
            let book = g.clone();
            actions = actions.child(self.hero_cta(
                cx,
                "detail-read",
                ButtonKind::Primary,
                Icon::Play,
                label,
                move |s, w, c| s.resume_detail(book.clone(), w, c),
            ));
            let book = g.clone();
            actions = actions.child(if g.site == Site::Local {
                self.hero_cta(
                    cx,
                    "detail-copy",
                    ButtonKind::Secondary,
                    Icon::Download,
                    "Copy to Downloads",
                    move |s, _, c| s.copy_local(book.clone(), c),
                )
            } else if self.offline(g) {
                self.hero_cta(
                    cx,
                    "detail-transfers",
                    ButtonKind::Secondary,
                    Icon::Check,
                    "In Downloads",
                    |s, _, c| s.navigate(3, c),
                )
            } else {
                let queued = self.queued(g);
                let book = g.clone();
                self.hero_cta(
                    cx,
                    "detail-download",
                    if queued {
                        ButtonKind::Selected
                    } else {
                        ButtonKind::Secondary
                    },
                    Icon::Download,
                    if queued { "Downloading" } else { "Download" },
                    move |s, w, c| s.start_download(book.clone(), w, c),
                )
            });
        } else {
            actions = actions.child(meta("Page count unavailable", t));
        }
        if restore::on_device(self, g) {
            let book = g.clone();
            actions = actions.child(self.hero_cta(
                cx,
                "detail-decensor",
                ButtonKind::Accent,
                Icon::Spark,
                "Decen book",
                move |s, w, cx| s.decensor_book(&book, w, cx),
            ));
        }
        actions
    }
    fn book_secondary_actions(&self, g: &Gallery, cx: &Context<Self>) -> Div {
        let narrow = self.band_narrow();
        let progress = self
            .lib
            .progress
            .get(&g.url)
            .map(|p| (*p).clamp(1, g.pages.max(1)));
        let mut more = row()
            .flex_wrap()
            .items_center()
            .gap_x(px(if narrow { 8. } else { 14. }))
            .gap_y(px(4.));
        for (favorite, id, icon, label) in [
            (true, "detail-favorite", Icon::Heart, "Favorite"),
            (false, "detail-later", Icon::Clock, "Read later"),
        ] {
            let selected = if favorite {
                self.lib.favorites.contains(&g.url)
            } else {
                self.lib.later.contains(&g.url)
            };
            let book = g.clone();
            more = more.child(self.action(
                cx,
                id,
                if selected {
                    ButtonKind::Selected
                } else {
                    ButtonKind::Quiet
                },
                icon,
                label,
                move |s, _, _| s.shelve(&book, favorite),
            ));
        }
        if progress.is_some() && g.pages > 0 {
            let book = g.clone();
            more = more.child(self.button(
                cx,
                "detail-start-over",
                ButtonKind::Quiet,
                "Start over",
                move |s, w, c| s.open_reader(book.clone(), 1, w, c),
            ));
        }
        if self.lib.entries.iter().any(|entry| entry.url == g.url) {
            let book = g.clone();
            more = more.child(self.button(
                cx,
                "detail-folder",
                ButtonKind::Quiet,
                "Move to folder…",
                move |s, w, c| {
                    let place = w.mouse_position();
                    s.community.menu = Some((book.clone(), place));
                    s.pick_folder(book.clone(), w, c);
                },
            ));
        }
        let book = g.clone();
        more.child(
            self.icon_button(cx, "detail-menu", Icon::More, "More", move |s, w, c| {
                let place = w.mouse_position();
                s.book_menu(book.clone(), place, w, c);
            }),
        )
    }
    fn book_actions(&self, g: &Gallery, cx: &Context<Self>) -> Div {
        let t = self.theme();
        let narrow = self.band_narrow();
        let progress = self
            .lib
            .progress
            .get(&g.url)
            .map(|p| (*p).clamp(1, g.pages.max(1)));
        let mut read = row().gap(px(16.)).flex_shrink_0();
        let mut more = row().gap_x(px(if narrow { 10. } else { 20. }));
        if g.pages > 0 {
            let label = book::read_label(restore::on_device(self, g), progress, |key| self.tr(key));
            let book = g.clone();
            read = read.child(self.action(
                cx,
                "detail-read",
                ButtonKind::Primary,
                Icon::Play,
                label,
                move |s, w, c| s.resume_detail(book.clone(), w, c),
            ));
            if progress.is_some() {
                let book = g.clone();
                more = more.child(self.button(
                    cx,
                    "detail-start-over",
                    ButtonKind::Quiet,
                    "Start over",
                    move |s, w, c| s.open_reader(book.clone(), 1, w, c),
                ));
            }
        } else {
            read = read.child(meta("Page count unavailable", t));
        }
        if g.pages > 0 {
            let book = g.clone();
            read = read.child(if g.site == Site::Local {
                self.action(
                    cx,
                    "detail-copy",
                    ButtonKind::Quiet,
                    Icon::Download,
                    "Copy to Downloads",
                    move |s, _, c| s.copy_local(book.clone(), c),
                )
            } else if self.offline(g) {
                self.action(
                    cx,
                    "detail-transfers",
                    ButtonKind::Quiet,
                    Icon::Check,
                    "In Downloads",
                    |s, _, c| s.navigate(3, c),
                )
            } else {
                let queued = self.queued(g);
                let book = g.clone();
                self.action(
                    cx,
                    "detail-download",
                    if queued {
                        ButtonKind::Selected
                    } else {
                        ButtonKind::Secondary
                    },
                    Icon::Download,
                    if queued { "Downloading" } else { "Download" },
                    move |s, w, c| s.start_download(book.clone(), w, c),
                )
            });
        }
        for (favorite, id, icon, label) in [
            (true, "detail-favorite", Icon::Heart, "Favorite"),
            (false, "detail-later", Icon::Clock, "Read later"),
        ] {
            let selected = if favorite {
                self.lib.favorites.contains(&g.url)
            } else {
                self.lib.later.contains(&g.url)
            };
            let book = g.clone();
            more = more.child(self.action(
                cx,
                id,
                if selected {
                    ButtonKind::Selected
                } else {
                    ButtonKind::Quiet
                },
                icon,
                label,
                move |s, _, _| s.shelve(&book, favorite),
            ));
        }
        let book = g.clone();
        more =
            more.child(
                self.icon_button(cx, "detail-menu", Icon::More, "More", move |s, w, c| {
                    let place = w.mouse_position();
                    s.book_menu(book.clone(), place, w, c);
                }),
            );
        let compact = self.band_height() < 380.;
        let decensor = restore::on_device(self, g).then(|| {
            let book = g.clone();
            self.button(
                cx,
                "detail-decensor",
                ButtonKind::Accent,
                "Decen book",
                move |s, w, cx| s.decensor_book(&book, w, cx),
            )
        });
        if compact {
            row().gap(px(10.)).child(read).children(decensor).child(
                more.flex_none()
                    .id("more-actions")
                    .overflow_x_scroll()
                    .max_w(px((self.available - 464.).max(60.))),
            )
        } else {
            column()
                .gap(px(6.))
                .child(read)
                .children(decensor)
                .child(more.flex_wrap())
        }
    }
    fn book_links(&self, g: &Gallery, cx: &Context<Self>) -> Stateful<Div> {
        let t = self.theme();
        let mut line = row()
            .id("book-tabs")
            .role(Role::TabList)
            .flex_1()
            .min_w_0()
            .gap(px(if self.band_narrow() { 18. } else { 28. }))
            .overflow_x_scroll()
            .text_color(rgb(t.second));
        for tab in links(g.site).iter().copied() {
            let label = link_label(tab, g.site, self.comment_count(&g.url), |key| self.tr(key));
            let on = self.community.pane.tab == tab;
            line = line.child(
                self.trigger(
                    format!("book-tab-{tab:?}"),
                    label.clone(),
                    cx,
                    move |s, w, c| s.open_tab(tab, w, c),
                )
                .role(Role::Tab)
                .aria_selected(on)
                .flex_none()
                .relative()
                .py(px(9.))
                .when(on, |d| d.aria_description(self.tr("Chosen")))
                // A drawn line, not the border: the border is the keyboard focus
                // ring, and its colour would box the chosen tab on every side.
                .when(on, |d| {
                    d.text_color(rgb(t.accent))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(
                            div()
                                .absolute()
                                .bottom_0()
                                .left_0()
                                .right_0()
                                .h(px(2.))
                                .bg(rgb(t.accent)),
                        )
                })
                .child(label),
            );
        }
        line
    }
    /// Subtabs strip over the detail body, matching the approved preview `.detailsNav`.
    fn book_tab_row(&self, g: &Gallery, cx: &Context<Self>) -> Div {
        row()
            .flex_none()
            .items_center()
            .gap(px(16.))
            .border_b_1()
            .border_color(rgb(self.theme().rule))
            .child(self.book_links(g, cx))
    }
    fn hero_kicker(&self, g: &Gallery) -> Div {
        let t = self.theme();
        let data = self.community.pane.data.as_ref();
        let first = g.site.name().to_uppercase();
        let second = data
            .map(|d| d.category.as_str())
            .filter(|c| !c.is_empty())
            .map(str::to_uppercase)
            .or_else(|| {
                (g.pages > 0).then(|| {
                    self.tr("{n} pages")
                        .replace("{n}", &g.pages.to_string())
                        .to_uppercase()
                })
            });
        row()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .text_size(px(11.5))
            .line_height(px(16.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(t.amber))
            .child(first)
            .children(second.map(|part| {
                row()
                    .items_center()
                    .gap(px(8.))
                    .child(svg().data(DIAMOND).size(px(5.)).text_color(rgb(t.amber)))
                    .child(part)
            }))
    }
    fn hero_cover(
        &self,
        g: &Gallery,
        width: f32,
        height: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = self.theme();
        let can_show = !self.lib.hide_covers
            && !self.lib.no_images
            && self.image_policy(g, 0) == ImageAccess::Open;
        let scale = self.media.scale;
        let whole = self.lib.whole_covers;
        let dark = t.is_dark();
        let ready = if can_show && let Some(src) = self.picture_at(g, 0, width.max(height / 1.5)) {
            match tilt::lookup(&src, width, height, scale, whole, dark) {
                tilt::Lookup::Ready(image, layout) => Some((image, layout)),
                tilt::Lookup::Spawn(key) => {
                    let task = cx.background_spawn(async move {
                        tilt::render_and_store(key, &src, width, height, scale, whole, dark)
                    });
                    cx.spawn(async move |view, cx| {
                        let _ = task.await;
                        let _ = view.update(cx, |_, cx| cx.notify());
                    })
                    .detach();
                    None
                }
                _ => None,
            }
        } else {
            None
        };
        let inner = if let Some((tilted, layout)) = ready {
            div()
                .relative()
                .w(px(width))
                .h(px(height))
                .child(
                    img(tilted)
                        .absolute()
                        .left(px(-layout.pad_left))
                        .top(px(-layout.pad_top))
                        .w(px(layout.canvas_w))
                        .h(px(layout.canvas_h)),
                )
                .into_any_element()
        } else {
            // Fallback physical book silhouette when cover art is hidden, warned, or loading.
            let (drop, blur, shade) = if t.is_dark() {
                (18., 28., 0x04070690)
            } else {
                (14., 22., 0x181c1738)
            };
            div()
                .relative()
                .w(px(width))
                .h(px(height))
                .child(
                    div()
                        .absolute()
                        .left(px(5.))
                        .top(px(2.))
                        .w(px(width))
                        .h(px(height))
                        .rounded(px(4.))
                        .bg(rgb(0x62482a)),
                )
                .child(
                    div()
                        .absolute()
                        .left(px(3.))
                        .top(px(1.))
                        .w(px(width))
                        .h(px(height))
                        .rounded(px(4.))
                        .bg(rgb(0xd5c8af)),
                )
                .child(
                    div()
                        .relative()
                        .w(px(width))
                        .h(px(height))
                        .rounded(px(4.))
                        .overflow_hidden()
                        .shadow(vec![
                            BoxShadow::new(px(6.), px(drop), rgba(shade).into())
                                .blur_radius(px(blur)),
                        ])
                        .child(self.cover(g, width, height)),
                )
                .into_any_element()
        };
        self.covers
            .watch(div().flex_none(), &g.url)
            .child(inner)
            .into_any_element()
    }
    fn hero_backdrop(&self, g: &Gallery, width: f32, opacity: f32) -> Option<AnyElement> {
        if self.lib.hide_covers
            || self.lib.no_images
            || self.image_policy(g, 0) != ImageAccess::Open
        {
            return None;
        }
        let image = self.picture_at(g, 0, (width * 0.72).max(480.))?;
        let t = self.theme();
        let solid = ground_fade(t.ground, 0xff);
        let soft = ground_fade(t.ground, 0xe6);
        let clear = ground_fade(t.ground, 0x00);
        Some(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .overflow_hidden()
                .opacity(opacity)
                .child(
                    img(image)
                        .absolute()
                        .top_0()
                        .right_0()
                        .w(relative(0.72))
                        .h_full()
                        .object_fit(ObjectFit::Cover),
                )
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .w(relative(0.28))
                        .h_full()
                        .bg(rgb(t.ground)),
                )
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left(relative(0.28))
                        .w(relative(0.11))
                        .h_full()
                        .bg(linear_gradient(
                            90.,
                            linear_color_stop(solid, 0.),
                            linear_color_stop(soft, 1.),
                        )),
                )
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left(relative(0.39))
                        .w(relative(0.32))
                        .h_full()
                        .bg(linear_gradient(
                            90.,
                            linear_color_stop(soft, 0.),
                            linear_color_stop(clear, 1.),
                        )),
                )
                .child(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .bottom_0()
                        .h(relative(0.34))
                        .bg(linear_gradient(
                            0.,
                            linear_color_stop(solid, 0.),
                            linear_color_stop(clear, 1.),
                        )),
                )
                .into_any_element(),
        )
    }
    fn book_heading(&self, g: &Gallery, cx: &Context<Self>) -> Div {
        let title_text = self.book_title(g);
        let book = g.clone();
        let short = self.band_height() < 380.;
        let long = title_text.chars().count() > 26;
        let size = if short {
            21.
        } else if self.band_narrow() {
            if long { 24. } else { 30. }
        } else if long {
            32.
        } else {
            42.
        };
        column().child(
            heading(title_text.clone(), size)
                .id("detail-title")
                .accessibility_id("detail-title")
                .role(Role::Heading)
                .aria_label(title_text.clone())
                .line_height(px(size + if short { 5. } else { 4. }))
                .when(short, |d| d.truncate())
                .when(!short, |d| d.line_clamp(2))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |s, e: &MouseDownEvent, w, c| {
                        s.book_menu(book.clone(), e.position, w, c);
                        c.stop_propagation();
                    }),
                ),
        )
    }

    fn book_summary(&self, g: &Gallery, cx: &Context<Self>) -> Div {
        let t = self.theme();
        let narrow = self.band_narrow();
        let data = self.community.pane.data.as_ref();
        let mut left = column();
        if let Some(d) = data
            && !d.pretty.is_empty()
            && d.pretty != self.book_title(g)
        {
            left = left.child(meta(d.pretty.clone(), t).truncate());
        }
        let added = data.map_or_else(String::new, |d| {
            self.lib.maintenance.provider_time(&d.published)
        });
        let size = self
            .community
            .pane
            .disk
            .or_else(|| data.and_then(|d| d.size))
            .map_or_else(String::new, size_text);
        let [about, origin] = Facts {
            site: g.site,
            category: data.map_or("", |d| d.category.as_str()),
            pages: g.pages,
            rating: data.map_or("", |d| d.rating.as_str()),
            ratings: data.and_then(|d| d.ratings),
            favorites: data.and_then(|d| d.favorites),
            added: &added,
            size: &size,
        }
        .lines(|key| self.tr(key));
        left = left.child(
            column()
                .mt(px(if narrow { 10. } else { 12. }))
                .text_color(rgb(t.second))
                .child(div().truncate().child(about))
                .child(div().truncate().child(origin)),
        );
        if data.is_some_and(|d| d.expunged) {
            left = left.child(meta("Expunged by provider", t).text_color(rgb(t.amber)));
        }
        if self.reader.refreshing {
            left = left.child(meta("Loading…", t).min_h(px(19.)).truncate());
        } else if !self.community.pane.error.is_empty() {
            left = left.child(
                row()
                    .w_full()
                    .min_h(px(40.))
                    .gap_x(px(14.))
                    .child(
                        told(self.community.pane.error.clone(), t)
                            .flex_1()
                            .min_w_0()
                            .text_color(rgb(t.amber)),
                    )
                    .child(self.button(
                        cx,
                        "detail-retry",
                        ButtonKind::Quiet,
                        "Try again",
                        |s, _, c| s.fetch_details(false, c),
                    )),
            );
        }
        if self.image_policy(g, 0) == ImageAccess::Open && self.image_failed(g, 0) {
            let book = g.clone();
            left = left.child(
                row()
                    .gap(px(14.))
                    .child(meta("Cover did not load", t))
                    .child(self.button(
                        cx,
                        "detail-cover-retry",
                        ButtonKind::Quiet,
                        "Try again",
                        move |s, _, _| s.retry_image(&book, 0),
                    )),
            );
        }
        if self.community.pane.tab != BookTab::Pages {
            left = left.children(self.reveal_button(g, cx));
        }
        left
    }
    fn tag_word(&self, g: &Gallery, tag: Tag, cx: &Context<Self>) -> AnyElement {
        let t = self.theme();
        let chip = self.query.chips.iter().find(|(c, _)| c == &tag);
        let active = matches!(chip, Some((_, false)));
        let excluded = matches!(chip, Some((_, true)));
        let watch = self.watch_color(g.site, &tag);
        let localized = self.tag_label(&tag);
        let display = if g.site == Site::Ex && tag.kind != "local" {
            localized.clone()
        } else {
            tag.name.clone()
        };
        let more = self.tr("Right-click or Shift+F10 for more");
        let hint = tag
            .hint_text()
            .map_or_else(|| more.to_owned(), |hint| format!("{hint} · {more}"));
        let follow = tag.clone();
        let behind = tag.clone();
        let pointed = tag.clone();
        let keyed = tag.clone();
        let spot = std::rc::Rc::new(std::cell::Cell::new(point(px(0.), px(0.))));
        let placed = spot.clone();
        let word = self
            .trigger(
                format!("detail-tag-{}-{}", tag.kind, tag.name),
                format!("{localized} · {hint}"),
                cx,
                move |s, w, c| s.search_tag(follow.clone(), w, c),
            )
            .aria_keyshortcuts("Shift+F10")
            .max_w_full()
            .truncate()
            .text_color(rgb(tag_color(&tag.kind, t)))
            .when(active, |d| d.font_weight(FontWeight::SEMIBOLD))
            .when(excluded, |d| d.line_through())
            .when_some(watch, |d, color| {
                d.relative().child(
                    div()
                        .absolute()
                        .bottom_0()
                        .left_0()
                        .right_0()
                        .h(px(2.))
                        .bg(rgb(color)),
                )
            })
            .hover(move |d| d.bg(rgb(t.hover)))
            .on_aux_click(cx.listener(move |s, e: &ClickEvent, w, c| {
                if e.is_middle_click() {
                    s.search_tag_behind(behind.clone(), w, c);
                    c.stop_propagation();
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |s, e: &MouseDownEvent, w, c| {
                    s.open_tag_menu(pointed.clone(), e.position, w, c);
                    c.stop_propagation();
                }),
            )
            .on_key_down(cx.listener(move |s, e: &KeyDownEvent, w, c| {
                if e.keystroke.key == "-" {
                    s.exclude_tag(keyed.clone(), w, c);
                    c.stop_propagation();
                } else if book::opens_menu(&e.keystroke.key, e.keystroke.modifiers.shift) {
                    s.open_tag_menu(keyed.clone(), spot.get(), w, c);
                    c.stop_propagation();
                }
            }))
            .child(display);
        div()
            .max_w_full()
            .min_w_0()
            .on_children_prepainted(move |bounds, _, _| {
                if let Some(word) = bounds.first() {
                    placed.set(word.bottom_left());
                }
            })
            .child(word)
            .into_any_element()
    }
    fn tag_rows(&self, g: &Gallery, cx: &Context<Self>) -> Div {
        let t = self.theme();
        let mut seen = HashSet::new();
        let mut groups: std::collections::BTreeMap<u8, (&'static str, Vec<Tag>)> =
            std::collections::BTreeMap::new();
        for tag in g.tags.iter().filter(|tag| seen.insert(*tag)).cloned() {
            if tag.kind == "uploader" {
                continue;
            }
            groups
                .entry(tag.namespace_rank())
                .or_insert_with(|| (tag.namespace_label(), Vec::new()))
                .1
                .push(tag);
        }
        let line = |label: &'static str, words: Vec<AnyElement>| {
            div()
                .flex()
                .items_start()
                .py(px(5.))
                .child(
                    div()
                        .w(px(86.))
                        .flex_shrink_0()
                        .text_color(rgb(t.third))
                        .child(self.tr(label)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_wrap()
                        .gap_x(px(16.))
                        .gap_y(px(2.))
                        .children(words),
                )
        };
        let mut rows = column();
        if !self.band_narrow() {
            rows = rows.child(meta("Click a tag to find more like it", t).mb(px(8.)));
        }
        if groups.is_empty() {
            rows = rows.child(meta("No tags.", t));
        }
        for (_, (label, tags)) in groups {
            let words = tags
                .into_iter()
                .map(|tag| self.tag_word(g, tag, cx))
                .collect();
            rows = rows.child(line(label, words));
        }
        if let Some(name) = self.uploader(g) {
            let site = g.site;
            let term = name.clone();
            let word = self
                .trigger(
                    "detail-uploader",
                    self.tr("More from this uploader"),
                    cx,
                    move |s, w, c| s.matching_books(site, &term, true, w, c),
                )
                .max_w_full()
                .truncate()
                .text_color(rgb(t.teal))
                .child(name)
                .into_any_element();
            rows = rows.child(line("Uploader", vec![word]));
        }
        rows
    }
    fn preview_columns(&self) -> usize {
        match self.lib.details.columns {
            2..=8 => usize::from(self.lib.details.columns),
            _ => 6,
        }
    }
    fn thumbnail(
        &self,
        g: &Gallery,
        p: usize,
        width: f32,
        motion: (f32, f32),
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = self.theme();
        let current = self.lib.progress.get(&g.url) == Some(&p);
        let mut picture = div()
            .w(px(width))
            .h(px(width * 1.5))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(6.))
            .overflow_hidden()
            .when(current, |d| d.border_2().border_color(rgb(t.accent)))
            .bg(rgb(t.recess));
        let mut failed = false;
        if !self.lib.hide_covers && self.image_policy(g, p) == ImageAccess::Open {
            if let Some(image) = self.picture_at(g, p, width) {
                picture = picture.child(img(image).size_full().object_fit(ObjectFit::Contain));
            } else {
                failed = self.image_failed(g, p);
                picture = picture.child(
                    meta(if failed { "Retry" } else { "Loading…" }, t)
                        .min_w_0()
                        .truncate(),
                );
            }
        }
        let book = g.clone();
        let (opacity, offset_y) = motion;
        let tile = self
            .trigger(
                format!("preview-{p}"),
                if failed {
                    format!("{} {p}", self.tr("Load page again"))
                } else {
                    format!("{} {p}", self.tr("Open page"))
                },
                cx,
                move |s, w, cx| {
                    if failed {
                        s.retry_image(&book, p);
                    } else {
                        s.open_reader(book.clone(), p, w, cx);
                    }
                },
            )
            .flex()
            .flex_col()
            .gap(px(4.))
            .rounded(px(8.))
            .p(px(2.))
            .hover(move |h| h.bg(rgb(t.hover)))
            .when(current, |d| d.aria_description(self.tr("Chosen")))
            .child(picture)
            .child(
                row()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .px(px(2.))
                    .child(
                        folio_num(p.to_string(), 12.)
                            .line_height(px(16.))
                            .text_color(rgb(if current { t.accent } else { t.second })),
                    )
                    .when(current, |d| {
                        d.child(div().size(px(6.)).rounded_full().bg(rgb(t.accent)))
                    }),
            );
        div()
            .relative()
            .top(px(offset_y))
            .opacity(opacity)
            .child(tile)
            .into_any_element()
    }
    fn turn_previews(
        &self,
        cx: &Context<Self>,
        next: bool,
        enabled: bool,
        to: usize,
    ) -> AnyElement {
        if !enabled {
            return div().size(px(32.)).flex_shrink_0().into_any_element();
        }
        self.icon_button(
            cx,
            if next { "preview-next" } else { "preview-prev" },
            if next { Icon::Right } else { Icon::Left },
            if next {
                "Next thumbnails"
            } else {
                "Previous thumbnails"
            },
            move |s, _, _| s.reader.preview = to,
        )
    }
    fn reveal_button(&self, g: &Gallery, cx: &Context<Self>) -> Option<AnyElement> {
        (self.image_policy(g, 0) == ImageAccess::Warn
            || self.image_policy(g, 1) == ImageAccess::Warn)
            .then(|| {
                self.button(
                    cx,
                    "detail-reveal",
                    ButtonKind::Quiet,
                    "Show images for this book",
                    |s, _, _| s.revealed = s.active.as_ref().map(|g| g.url.clone()),
                )
            })
    }
    fn page_previews(
        &self,
        g: &Gallery,
        width: f32,
        enter_ms: Option<f32>,
        cx: &Context<Self>,
    ) -> Div {
        let t = self.theme();
        if g.pages == 0 {
            return column().child(meta("No pages to preview.", t));
        }
        let narrow = self.band_narrow();
        let columns = if narrow {
            (((width - 80.) / 75.) as usize).clamp(2, self.preview_columns())
        } else {
            self.preview_columns()
        };
        let per = if narrow { columns } else { columns * 2 };
        let (start, end) = page_span(self.reader.preview, per, g.pages);
        let gap = 10.;
        let gaps = gap * (columns - 1) as f32;
        let room = if narrow { width - 80. } else { width };
        let max_tile = if self.band_height() < 380. {
            54.
        } else if narrow {
            104.
        } else {
            ((self.band_height() - 156.) / 3.).max(68.)
        };
        let tile = ((room - gaps) / columns as f32 - 8.)
            .floor()
            .clamp(36., max_tile);
        // Use explicit rows so fractional column widths cannot wrap the last
        // thumbnail to a third row on a scaled display.
        let tiles = column()
            .gap(px(gap))
            .children((start..=end).step_by(columns).map(|first| {
                row()
                    .gap(px(gap))
                    .children((first..=end).take(columns).map(|p| {
                        let idx = (p - start).min(6) as f32;
                        let motion = book_rise(enter_ms, 105. + idx * 16., 204., 14.);
                        self.thumbnail(g, p, tile, motion, cx)
                    }))
            }));
        let previous = self.turn_previews(cx, false, start > 1, start.saturating_sub(1));
        let next = self.turn_previews(cx, true, end < g.pages, end + 1);
        if narrow {
            return row()
                .items_start()
                .child(previous)
                .child(tiles.flex_1().min_w_0())
                .child(next);
        }
        let mut header = row()
            .w_full()
            .min_h(px(40.))
            .mb(px(10.))
            .child(
                meta(
                    self.tr("Pages {from} to {to} of {total}")
                        .replace("{from}", &start.to_string())
                        .replace("{to}", &end.to_string())
                        .replace("{total}", &g.pages.to_string()),
                    t,
                )
                .flex_1()
                .min_w_0()
                .truncate(),
            )
            .children(self.reveal_button(g, cx));
        if g.pages > per && width > 450. {
            let groups = g.pages.div_ceil(per);
            for group in page_stops(start.div_ceil(per), groups) {
                let n = (group - 1) * per + 1;
                header = header.child(self.button(
                    cx,
                    format!("preview-stop-{n}"),
                    if n >= start && n <= end {
                        ButtonKind::Selected
                    } else {
                        ButtonKind::Quiet
                    },
                    group.to_string(),
                    move |s, _, _| s.reader.preview = n,
                ));
            }
        }
        column()
            .child(header.child(previous).child(next))
            .child(tiles)
    }
    fn version_row(&self, name: &'static str, detail: String, end: AnyElement) -> Div {
        let t = self.theme();
        row()
            .min_h(px(58.))
            .border_b_1()
            .border_color(rgb(t.rule))
            .child(
                column()
                    .flex_1()
                    .child(title(name))
                    .when(!detail.is_empty(), |d| d.child(meta(detail, t))),
            )
            .child(end)
    }
    fn versions_tab(&self, g: &Gallery, width: f32, cx: &Context<Self>) -> Div {
        let t = self.theme();
        let pane = &self.community.pane;
        let mut list = column().child(heading("Versions", 18.).mb(px(6.)));
        match &pane.data {
            Some(d) => {
                let open = |id: &'static str, label: &'static str, url: String| {
                    self.button(cx, id, ButtonKind::Quiet, label, move |s, w, c| {
                        s.follow_version(url.clone(), w, c)
                    })
                };
                if let Some(url) = &d.newer {
                    list = list.child(self.version_row(
                        "Newer version",
                        String::new(),
                        open("version-newer", "Newest, open it", url.clone()),
                    ));
                }
                list = list.child(self.version_row(
                    "This version",
                    format!(
                        "{} {}",
                        self.tr("{n} pages").replace("{n}", &g.pages.to_string()),
                        self.lib.maintenance.provider_time(&d.published)
                    ),
                    meta("You are here", t).into_any_element(),
                ));
                if let Some(url) = &d.parent {
                    list = list.child(self.version_row(
                        "Earlier version",
                        String::new(),
                        open("version-parent", "Open", url.clone()),
                    ));
                }
                if d.newer.is_none() && d.parent.is_none() {
                    list = list.child(meta("This book has no other versions.", t).mt(px(14.)));
                }
                list = list.child(div().min_h(px(19.)).mt(px(14.)).when(pane.following, |d| {
                    d.child(meta("Opening version…", t).truncate())
                }));
            }
            None if self.reader.refreshing => list = list.child(meta("Loading…", t)),
            None => {
                list = list
                    .child(meta("Versions could not be loaded.", t))
                    .child(self.button(
                        cx,
                        "versions-retry",
                        ButtonKind::Quiet,
                        "Try again",
                        |s, _, c| s.fetch_details(false, c),
                    ))
            }
        }
        let book = g.clone();
        let wall = if self.band_narrow() {
            width
        } else {
            width - 444.
        };
        let mut similar = row().flex_wrap().mt(px(8.)).child(self.button(
            cx,
            "versions-similar",
            ButtonKind::Quiet,
            "Find similar titles",
            move |s, w, c| {
                let title = s.book_title(&book);
                s.matching_books(book.site, &title, false, w, c);
            },
        ));
        if g.site == Site::Nh {
            let book = g.clone();
            similar = similar.child(self.button(
                cx,
                "versions-related",
                ButtonKind::Quiet,
                "Related books",
                move |s, w, c| s.related(&book, w, c),
            ));
        } else if let Some(name) = self.uploader(g) {
            let site = g.site;
            similar = similar.child(self.button(
                cx,
                "versions-uploader",
                ButtonKind::Quiet,
                "More from this uploader",
                move |s, w, c| s.matching_books(site, &name, true, w, c),
            ));
        }
        if self.band_narrow() {
            return column()
                .gap(px(20.))
                .child(list)
                .child(self.similar_column(wall, similar, cx));
        }
        row()
            .items_start()
            .gap(px(44.))
            .child(list.w(px(400.)).flex_none())
            .child(self.similar_column(wall, similar, cx).flex_1())
    }
    fn similar_column(&self, width: f32, links: Div, cx: &Context<Self>) -> Div {
        column()
            .min_w_0()
            .child(heading("Similar books", 18.).mb(px(14.)))
            .child(self.similar_wall(width, cx))
            .child(links)
    }
    pub(in crate::ui) fn way(
        &self,
        label: impl Caption,
        detail: impl Caption,
        end: AnyElement,
    ) -> Div {
        let t = self.theme();
        row()
            .w_full()
            .min_h(px(if self.band_height() < 380. { 44. } else { 56. }))
            .flex_shrink_0()
            .gap(px(if self.band_narrow() { 8. } else { 14. }))
            .border_b_1()
            .border_color(rgb(t.rule))
            .child(
                column()
                    .flex_1()
                    .min_w_0()
                    .child(title(label).truncate())
                    .child(meta(detail, t).truncate()),
            )
            .child(
                row()
                    .min_w(px(96.))
                    .max_w(relative(0.62))
                    .flex_none()
                    .justify_end()
                    .child(end),
            )
    }
    fn download_tab(&self, g: &Gallery, cx: &Context<Self>) -> Div {
        if let Some(review) = self.source_review(g, cx) {
            return review;
        }
        let t = self.theme();
        let short = self.band_height() < 380.;
        let scroll = |body: Div| {
            div()
                .id("download-choices")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&self.reader.detail_scroll)
                .child(body)
        };
        let pane = column().h_full().min_h_0();
        if g.site == Site::Local {
            return pane.child(scroll(column().child(self.source_actions(g, cx))));
        }
        let queued = self.queued(g);
        if !queued && self.offline(g) {
            // Saved already: say so and keep the other ways, never offer a second copy.
            return pane.child(scroll(
                column()
                    .gap(px(4.))
                    .child(
                        row()
                            .gap(px(16.))
                            .items_center()
                            .child(heading("In Downloads", 18.).flex_1().min_w_0().truncate())
                            .child(self.action(
                                cx,
                                "download-saved",
                                ButtonKind::Secondary,
                                Icon::Check,
                                "Downloads",
                                |s, _, c| s.navigate(3, c),
                            )),
                    )
                    .child(heading("Other ways", 16.).mt(px(if short { 8. } else { 18. })))
                    .child(self.source_actions(g, cx)),
            ));
        }
        let mut body = column().gap(px(4.));
        if !short {
            body = body.child(
                row()
                    .w_full()
                    .mb(px(4.))
                    .child(
                        heading(
                            if queued {
                                "This download"
                            } else {
                                "How do you want this book?"
                            },
                            18.,
                        )
                        .flex_1()
                        .min_w_0()
                        .truncate(),
                    )
                    .children(self.archive_balance(&g.url)),
            );
        }
        body = body.child(self.job_actions(&g.url, cx));
        let original = self.chosen_original(g);
        let group = self.chosen_group();
        if !queued {
            if g.site == Site::Ex {
                let quality = self.choices(
                    cx,
                    "download-quality",
                    &["Original", "Smaller"],
                    usize::from(!original),
                    |s, i, _, _| s.community.pane.original = Some(i == 0),
                );
                body = body.child(setting_row(
                    "Pictures",
                    if original { "Quota applies" } else { "Free" },
                    quality,
                    t,
                ));
            }
            let names: Vec<String> = std::iter::once(String::new())
                .chain(self.ordered_groups())
                .collect();
            let options = names
                .iter()
                .enumerate()
                .map(|(index, name)| (format!("book-group-{index}"), self.group_name(name)))
                .collect();
            let chosen = names.iter().position(|n| *n == group).unwrap_or_default();
            let picker = self.pick(
                cx,
                "book-group",
                "Group",
                options,
                chosen,
                move |s, i, _, _| {
                    s.community.pane.group = names.get(i).cloned();
                },
            );
            body = body.child(setting_row("Group", "", picker, t));
        }
        body = body
            .child(heading("Other ways", 16.).mt(px(if short { 8. } else { 18. })))
            .child(self.source_actions(g, cx));
        let panel = pane.child(scroll(body));
        if queued {
            return panel;
        }
        let book = g.clone();
        let summary = format!(
            "{} · {}",
            self.tr(if original { "Original" } else { "Smaller" }),
            self.group_name(&group)
        );
        panel.child(
            row()
                .flex_shrink_0()
                .items_center()
                .gap(px(16.))
                .pt(px(if short { 5. } else { 12. }))
                .border_t_1()
                .border_color(rgb(t.rule))
                .child(self.action(
                    cx,
                    "download-start",
                    ButtonKind::Primary,
                    Icon::Download,
                    "Download",
                    move |s, _, _| s.download_as(book.clone(), original, group.clone()),
                ))
                .child(meta(summary, t).flex_1().min_w_0().truncate()),
        )
    }
    fn book_body(
        &self,
        g: &Gallery,
        width: f32,
        enter_ms: Option<f32>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let compact = self.available < koma_desktop::frame::TIGHT || self.band_height() < 380.;
        let scroller = || {
            div()
                .id("book-body")
                .h_full()
                .min_h_0()
                .min_w_0()
                .track_scroll(&self.reader.detail_scroll)
                .overflow_y_scroll()
        };
        match self.community.pane.tab {
            BookTab::Comments => self.comments_tab(g, cx).into_any_element(),
            BookTab::Versions => scroller()
                .child(self.versions_tab(g, width, cx))
                .into_any_element(),
            BookTab::Rate => scroller().child(self.rate_tab(g, cx)).into_any_element(),
            BookTab::Download => self.download_tab(g, cx).into_any_element(),
            BookTab::Overview => scroller()
                .when(compact, |d| d.child(self.book_summary(g, cx).mb(px(12.))))
                .child(self.tag_rows(g, cx))
                .into_any_element(),
            BookTab::Pages => scroller()
                .child(self.page_previews(g, width, enter_ms, cx))
                .into_any_element(),
        }
    }

    pub(in crate::ui) fn book_band(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(g) = self.shown_book(cx) else {
            return div().into_any_element();
        };
        let t = self.theme();
        let narrow = self.band_narrow();
        let height = self.band_height();
        let short = height < 380.;
        let slim = self.available < koma_desktop::frame::TIGHT;
        let pad = if slim {
            16.
        } else if narrow {
            24.
        } else {
            32.
        };
        let inner = self.available - 2. * pad;
        let enter_ms = self.book_enter(&g.url, w, cx);
        let (pano_opacity, _) = book_rise(enter_ms, 15., 325., 0.);
        let (kicker_op, kicker_y) = book_rise(enter_ms, 42., 220., 12.);
        let (title_op, title_y) = book_rise(enter_ms, 68., 220., 12.);
        let (meta_op, meta_y) = book_rise(enter_ms, 94., 220., 12.);
        let (cta_op, cta_y) = book_rise(enter_ms, 118., 220., 12.);
        let (strip_op, strip_y) = book_rise(enter_ms, 68., 205., 6.);
        let (body_op, body_y) = book_rise(enter_ms, 68., 205., 6.);

        let heading = self.book_heading(&g, cx).flex_shrink_0();
        let tabs = self.book_tab_row(&g, cx);
        let body = div()
            .min_h_0()
            .min_w_0()
            .flex_1()
            .relative()
            .top(px(body_y))
            .opacity(body_op)
            .child(self.book_body(&g, inner, enter_ms, cx));
        let band = column()
            .w_full()
            .h_full()
            .min_h_0()
            .overflow_hidden()
            .bg(rgb(t.ground));

        // Compact 640×360 or ultra-narrow mode: keep everything reachable without clipping.
        if slim || short {
            let actions = if self.reader.confirm.is_some() {
                self.confirm_removal(cx)
            } else {
                self.book_actions(&g, cx)
            }
            .flex_shrink_0();
            let cover = (!short && height >= 460.)
                .then(|| div().flex_none().child(self.hero_cover(&g, 76., 108., cx)));
            let top = row()
                .flex_none()
                .gap(px(14.))
                .items_start()
                .children(cover)
                .child(
                    column()
                        .flex_1()
                        .min_w_0()
                        .gap(px(if short { 2. } else { 6. }))
                        .when(!short, |d| d.child(self.hero_kicker(&g)))
                        .child(heading),
                );
            let band = band
                .px(px(pad))
                .pt(px(if short { 8. } else { 14. }))
                .pb(px(if short { 6. } else { 12. }));
            if short && self.community.pane.tab == BookTab::Download {
                return band
                    .gap(px(4.))
                    .child(top)
                    .child(tabs)
                    .child(body)
                    .into_any_element();
            }
            return band
                .gap(px(if short { 5. } else { 10. }))
                .child(top)
                .child(actions)
                .child(tabs)
                .child(body)
                .into_any_element();
        }

        // Approved Book hero: panoramic artwork + tilted physical cover + editorial title + CTAs.
        let cover_h = (height * 0.36).clamp(150., if narrow { 196. } else { 256. });
        let cover_w = (cover_h * 0.706).round();
        let utility = row()
            .flex_none()
            .items_center()
            .justify_between()
            .mb(px(if narrow { 8. } else { 12. }))
            .child(self.action(
                cx,
                "detail-back",
                ButtonKind::Quiet,
                Icon::Back,
                "Back",
                |s, w, c| s.back(w, c),
            ))
            .children(self.book_turns(cx));
        let primary_actions = if self.reader.confirm.is_some() {
            self.confirm_removal(cx)
        } else {
            self.hero_primary_actions(&g, cx)
        };
        let article = column()
            .id("book-facts")
            .flex_1()
            .min_w_0()
            .max_w(px(if narrow { 460. } else { 640. }))
            .gap(px(if narrow { 6. } else { 8. }))
            .child(
                div()
                    .relative()
                    .top(px(kicker_y))
                    .opacity(kicker_op)
                    .child(self.hero_kicker(&g)),
            )
            .child(
                div()
                    .relative()
                    .top(px(title_y))
                    .opacity(title_op)
                    .child(heading),
            )
            .child(
                div()
                    .relative()
                    .top(px(meta_y))
                    .opacity(meta_op)
                    .child(self.book_summary(&g, cx)),
            )
            .child(
                div()
                    .relative()
                    .top(px(cta_y))
                    .opacity(cta_op)
                    .mt(px(if narrow { 8. } else { 14. }))
                    .child(primary_actions),
            );
        let hero = div()
            .relative()
            .w_full()
            .flex_none()
            .px(px(pad))
            .pt(px(if narrow { 10. } else { 14. }))
            .pb(px(if narrow { 14. } else { 20. }))
            .overflow_hidden()
            .children(self.hero_backdrop(&g, self.available, pano_opacity))
            .child(
                column().relative().w_full().child(utility).child(
                    row()
                        .w_full()
                        .items_center()
                        .gap(px(if narrow { 24. } else { 44. }))
                        .child(self.hero_cover(&g, cover_w, cover_h, cx))
                        .child(article),
                ),
            );
        let controls_bar = column()
            .flex_none()
            .relative()
            .top(px(strip_y))
            .opacity(strip_op)
            .px(px(pad))
            .gap(px(4.))
            .child(self.book_secondary_actions(&g, cx))
            .child(tabs);
        band.child(hero)
            .child(controls_bar)
            .child(body.px(px(pad)).pt(px(14.)).pb(px(14.)))
            .into_any_element()
    }
}
