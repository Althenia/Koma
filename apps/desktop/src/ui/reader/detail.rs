use super::*;

impl Desk {
    pub(in crate::ui) fn reset_detail(&mut self) {
        self.reader.detail.clear();
        self.reader.refreshing = false;
        self.reader.confirm = None;
        let generation = self.community.pane.generation.wrapping_add(1);
        self.community.pane = Default::default();
        self.community.pane.generation = generation;
    }
    pub(in crate::ui) fn detail_back(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let state = &mut self.community.pane;
        if state.thread {
            self.community.close_thread();
        } else if state.menu {
            state.menu = false;
        } else if self.reader.confirm.is_some() {
            self.reader.confirm = None;
        } else if let Some((book, scroll, preview, data)) = state.versions.pop() {
            state.generation = state.generation.wrapping_add(1);
            state.history = false;
            state.error.clear();
            state.following = false;
            state.data = data;
            self.reader.refreshing = false;
            self.reader.detail.clone_from(&book.url);
            self.reader.detail_scroll = scroll;
            self.reader.preview = preview;
            self.revealed = None;
            self.active = Some(book);
        } else {
            self.reset_detail();
            return false;
        }
        self.focus.focus(w, cx);
        cx.notify();
        true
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
        let job = cx.background_spawn(async move {
            if refresh {
                net::gallery::refresh(&g).map(|(data, book)| (data, Some(book)))
            } else {
                net::gallery::details(&g).map(|data| (data, None))
            }
        });
        cx.spawn(async move |view, cx| {
            let result = job.await;
            let _ = view.update(cx, |s, cx| {
                if generation != s.community.pane.generation {
                    return;
                }
                s.reader.refreshing = false;
                cx.notify();
                if s.active.as_ref().is_none_or(|item| item.url != url) {
                    return;
                }
                match result {
                    Ok((data, book)) => {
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
                    Err(e) => s.community.pane.error = format!("{e} Showing previous details."),
                }
            });
        })
        .detach();
    }
    fn gallery_menu(&self, g: &Gallery, title: &str, cx: &Context<Self>) -> Div {
        let mut menu = row().flex_wrap();
        for (link, label, value) in [
            (false, "Copy title", title.to_owned()),
            (true, "Copy link", g.url.clone()),
        ] {
            if link && g.site == Site::Local {
                continue;
            }
            menu = menu.child(self.button(
                cx,
                format!("gallery-copy-{link}"),
                ButtonKind::Secondary,
                label,
                move |s, _, cx| {
                    s.status = if !copy_text(&value, cx) {
                        CLIPBOARD_BUSY
                    } else if link {
                        "Gallery link copied."
                    } else {
                        "Title copied."
                    }
                    .into();
                    s.community.pane.menu = false;
                },
            ));
        }
        if g.site != Site::Local
            && let Ok(link) = koma_desktop::instance::share_address(&g.url)
        {
            menu = menu.child(self.button(
                cx,
                "gallery-copy-koma",
                ButtonKind::Secondary,
                "Copy Koma link",
                move |s, _, cx| {
                    s.status = if copy_text(&link, cx) {
                        "Koma link copied. Open with the installed app or paste into Commands."
                    } else {
                        CLIPBOARD_BUSY
                    }
                    .into();
                    s.community.pane.menu = false;
                },
            ));
        }
        menu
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
        self.navigate(1);
        self.reset_advanced(w, cx);
        self.feed = net::Feed::Newest;
        self.advanced.filters = filters.clone();
        self.advanced.set_draft(filters, w, cx);
        self.restore_query(query, w, cx);
        self.search();
    }
    pub(in crate::ui) fn can_resume_detail(&self) -> bool {
        let pane = &self.community.pane;
        !pane.thread && !pane.menu && !pane.following && self.reader.confirm.is_none()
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
    fn book_actions(&self, g: &Gallery, cx: &Context<Self>) -> Div {
        let mut actions = row().flex_wrap();
        let t = self.theme();
        if g.pages > 0 {
            let progress = self
                .lib
                .progress
                .get(&g.url)
                .map(|p| (*p).clamp(1, g.pages));
            let read = progress.map_or_else(|| "Read".to_owned(), |p| format!("Resume · {p}"));
            actions = actions.child(self.button(
                cx,
                "detail-read",
                ButtonKind::Primary,
                read,
                move |s, w, cx| {
                    if let Some(g) = s.active.clone() {
                        s.resume_detail(g, w, cx);
                    }
                },
            ));
        }
        let saved = self.lib.entries.iter().any(|item| item.url == g.url);
        actions = actions.child(self.button(
            cx,
            "detail-save",
            if saved {
                ButtonKind::Selected
            } else {
                ButtonKind::Secondary
            },
            if saved {
                "Remove from Library"
            } else {
                "Save to Library"
            },
            move |s, _, _| {
                if saved {
                    s.reader.confirm = Some("remove");
                } else if let Some(g) = &s.active {
                    s.lib.keep(g);
                    s.invalidate();
                    s.save();
                }
            },
        ));
        if g.pages == 0 {
            actions = actions.child(meta("Page count unavailable", t));
        } else if g.site == Site::Local {
            actions = actions.child(self.button(
                cx,
                "detail-copy",
                ButtonKind::Secondary,
                "Copy to Downloads",
                |s, _, cx| {
                    if let Some(g) = s.active.clone() {
                        s.copy_local(g, cx);
                    }
                },
            ));
        } else if self.offline(g) {
            actions = actions.child(meta("Available offline", t).text_color(rgb(t.primary)));
        } else if self
            .lib
            .transfers
            .iter()
            .any(|item| item.gallery.url == g.url)
        {
            actions = actions.child(self.button(
                cx,
                "detail-transfers",
                ButtonKind::Secondary,
                "View in Downloads",
                |s, _, _| s.navigate(3),
            ));
        } else {
            actions = actions.child(self.button(
                cx,
                "detail-download",
                ButtonKind::Secondary,
                "Download",
                |s, _, _| {
                    if let Some(g) = s.active.clone() {
                        s.download(g);
                    }
                },
            ));
        }
        actions
    }
    fn shelves(&self, g: &Gallery, cx: &Context<Self>) -> Div {
        let mut shelves = row().flex_wrap();
        for (favorite, label, selected) in [
            (true, "Favorites", self.lib.favorites.contains(&g.url)),
            (false, "Read later", self.lib.later.contains(&g.url)),
        ] {
            let verb = if selected { "Remove from" } else { "Add to" };
            shelves = shelves.child(self.button(
                cx,
                if favorite {
                    "detail-favorite"
                } else {
                    "detail-later"
                },
                if selected {
                    ButtonKind::Selected
                } else {
                    ButtonKind::Quiet
                },
                format!("{verb} {label}"),
                move |s, _, _| {
                    if let Some(g) = &s.active {
                        s.lib.keep(g);
                        toggle(
                            if favorite {
                                &mut s.lib.favorites
                            } else {
                                &mut s.lib.later
                            },
                            g.url.clone(),
                        );
                        s.invalidate();
                        s.save();
                    }
                },
            ));
        }
        if let Some(p) = self.lib.progress.get(&g.url) {
            let label = if self.community.pane.history {
                "Hide record"
            } else {
                "Reading record"
            };
            shelves = shelves.child(self.button(
                cx,
                "detail-record",
                ButtonKind::Quiet,
                label,
                |s, _, _| s.community.pane.history = !s.community.pane.history,
            ));
            if self.community.pane.history {
                let mut line = format!("Page {p} of {}", g.pages);
                if let Some(i) = self.lib.history.iter().position(|url| url == &g.url) {
                    line.push_str(&format!(" · #{} in History", i + 1));
                }
                shelves = shelves.child(meta(line, self.theme()));
            }
            shelves = shelves.child(self.button(
                cx,
                "detail-reset",
                ButtonKind::Quiet,
                "Reset progress",
                |s, _, _| s.reader.confirm = Some("reset"),
            ));
        }
        shelves
    }
    fn confirm_removal(&self, cx: &Context<Self>) -> Div {
        let remove = self.reader.confirm == Some("remove");
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(if remove {
                "Remove from your library, shelves and history? Files stay on disk."
            } else {
                "Clear your reading position and history for this book?"
            })
            .child(
                row()
                    .flex_wrap()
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
                                    s.lib.history.retain(|url| url != &g.url);
                                    s.lib.progress.remove(&g.url);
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
                        ButtonKind::Secondary,
                        "Cancel",
                        |s, _, _| s.reader.confirm = None,
                    )),
            )
    }
    fn thumbnail(
        &self,
        g: &Gallery,
        p: usize,
        width: f32,
        reading: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let t = self.theme();
        let selected = if reading {
            p == self.page
        } else {
            self.lib.progress.get(&g.url) == Some(&p)
        };
        let mut picture = div()
            .w(px(width))
            .h(px(width * 1.5))
            .flex()
            .items_center()
            .justify_center()
            .bg(rgb(t.surface_1));
        let mut failed = false;
        if !self.lib.hide_covers && self.image_policy(g, p) == ImageAccess::Open {
            if let Some(image) = self.image(g, p) {
                picture = picture.child(img(image).size_full().object_fit(ObjectFit::Contain));
            } else {
                failed = self.image_failed(g, p);
                picture = picture.child(meta(if failed { "Unavailable" } else { "Loading…" }, t));
            }
        } else {
            picture = picture.child(heading(p.to_string(), 18.));
        }
        let mut tile = div().flex().flex_col().gap(px(4.)).child(
            self.trigger(
                format!("preview-{p}"),
                format!("Open page {p}"),
                cx,
                move |s, w, cx| {
                    if reading {
                        s.close_reader_panel(w, cx);
                        s.goto_page(p);
                    } else if let Some(g) = s.active.clone() {
                        s.open_reader(g, p, w, cx);
                    }
                },
            )
            .flex()
            .flex_col()
            .gap(px(4.))
            .items_center()
            .aria_selected(selected)
            .when(selected, |el| {
                el.bg(rgb(t.selection)).text_color(rgb(t.info))
            })
            .hover(move |el| el.bg(rgb(t.selection)))
            .child(picture)
            .child(heading(p.to_string(), 14.)),
        );
        if failed {
            tile = tile.child(self.button(
                cx,
                format!("preview-retry-{p}"),
                ButtonKind::Secondary,
                "Retry",
                move |s, _, _| {
                    if let Some(g) = s.active.clone() {
                        s.retry_image(&g, p);
                    }
                },
            ));
        }
        tile.into_any_element()
    }
    pub(super) fn filmstrip(&self, g: &Gallery, cx: &Context<Self>) -> AnyElement {
        let reading = self.page > 0;
        let start = (if reading {
            self.reader.strip
        } else {
            self.reader.preview
        })
        .clamp(1, g.pages.max(1));
        let columns = if reading {
            4
        } else {
            self.lib.details.columns()
        };
        let count = if reading {
            4
        } else {
            columns.min(((self.available + 8.) / 80.).floor().max(2.) as usize)
        };
        let end = start.saturating_add(count - 1).min(g.pages);
        let t = self.theme();
        let mut nav = row().flex_wrap();
        if !reading {
            nav = nav.child(heading("Previews", 18.));
        }
        nav = nav.child(meta(format!("{start}–{end} of {}", g.pages), t));
        if start > 1 {
            nav = nav.child(self.icon_button(
                cx,
                "preview-prev",
                Icon::Left,
                "Previous thumbnails",
                move |s, _, _| {
                    let p = start.saturating_sub(count).max(1);
                    if reading {
                        s.reader.strip = p;
                    } else {
                        s.reader.preview = p;
                    }
                },
            ));
        }
        if end < g.pages {
            nav = nav.child(self.icon_button(
                cx,
                "preview-next",
                Icon::Right,
                "Next thumbnails",
                move |s, _, _| {
                    if reading {
                        s.reader.strip = end + 1;
                    } else {
                        s.reader.preview = end + 1;
                    }
                },
            ));
        }
        let width = if reading {
            112.
        } else {
            nav = nav
                .child(div().w(px(88.)).child(self.community.preview.clone()))
                .child(self.button(
                    cx,
                    "preview-jump",
                    ButtonKind::Secondary,
                    "Go to preview",
                    |s, w, c| {
                        if let Some(g) = &s.active {
                            if let Some(n) = s
                                .lib
                                .details
                                .preview(g.pages, &s.community.preview.read(c).content)
                            {
                                s.reader.preview = n;
                                s.focus.focus(w, c);
                                s.status.clear();
                            } else {
                                s.status = format!("Choose a preview from 1 to {}.", g.pages);
                            }
                        }
                    },
                ))
                .child(meta(format!("Columns · {columns}"), t));
            for (more, icon, label) in [
                (false, Icon::Minus, "Fewer preview columns"),
                (true, Icon::Plus, "More preview columns"),
            ] {
                if more && columns < 8 || !more && columns > 2 {
                    nav = nav.child(self.icon_button(
                        cx,
                        format!("preview-columns-{more}"),
                        icon,
                        label,
                        move |s, _, _| {
                            s.lib.details.columns =
                                if more { columns + 1 } else { columns - 1 } as u8;
                            s.save();
                        },
                    ));
                }
            }
            ((self.available - 20. - 8. * (count - 1) as f32) / count as f32).clamp(64., 200.)
        };
        let mut tiles = row().items_start().flex_wrap();
        for p in start..=end {
            tiles = tiles.child(self.thumbnail(g, p, width, reading, cx));
        }
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(nav)
            .child(tiles)
            .into_any_element()
    }
    pub(in crate::ui) fn render_detail(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(mut g) = self.active.clone() else {
            return div().into_any_element();
        };
        if let Some(saved) = self.lib.entries.iter().find(|entry| entry.url == g.url) {
            g.restore_local_tags(saved);
        } else if g.site != Site::Local {
            g.tags.retain(|tag| tag.kind != "local");
        }
        if g.url != self.reader.detail {
            self.reader.detail.clone_from(&g.url);
            self.reader.detail_scroll = ScrollHandle::new();
            self.reader.preview = 1;
            self.reader.confirm = None;
            self.reader.refreshing = false;
            let pane = &mut self.community.pane;
            pane.generation = pane.generation.wrapping_add(1);
            pane.error.clear();
            pane.data = None;
            pane.thread = false;
            pane.history = false;
            pane.menu = false;
            pane.following = false;
            self.community.preview.update(cx, |v, c| v.set("", w, c));
            self.fetch_details(false, cx);
            if matches!(g.site, Site::Eh | Site::Ex) {
                self.load_watch_colors(cx);
            }
        }
        if self.community.pane.thread {
            return self.comment_thread(&g, cx);
        }
        let t = self.theme();
        let width = (self.available * 0.27).clamp(128., 240.);
        let mut nav = row()
            .h(px(48.))
            .flex_none()
            .child(self.icon_button(cx, "detail-back", Icon::Back, "Back · Esc", Self::back))
            .child(meta(g.site.host(), t));
        if g.site != Site::Local {
            if self.reader.refreshing {
                nav = nav.child(meta("Refreshing…", t));
            } else {
                nav = nav.child(self.icon_button(
                    cx,
                    "detail-refresh",
                    Icon::Refresh,
                    "Refresh gallery",
                    |s, _, cx| s.fetch_details(true, cx),
                ));
            }
            nav = nav.child(self.icon_button(
                cx,
                "detail-link",
                Icon::Link,
                "Copy gallery link",
                |s, _, cx| {
                    if let Some(item) = &s.active {
                        s.status = if copy_text(&item.url, cx) {
                            "Gallery link copied."
                        } else {
                            CLIPBOARD_BUSY
                        }
                        .into();
                    }
                },
            ));
        }
        if g.site == Site::Nh {
            nav = nav.child(self.button(
                cx,
                "detail-related",
                ButtonKind::Quiet,
                "Related",
                |s, w, cx| {
                    if let Some(g) = s.active.clone() {
                        s.related(&g, w, cx);
                    }
                },
            ));
        }
        let mut cover = div()
            .flex()
            .flex_col()
            .flex_none()
            .gap(px(8.))
            .w(px(width))
            .child(self.cover(&g, width, width * 1.5));
        if self.image_policy(&g, 0) == ImageAccess::Warn
            || self.image_policy(&g, 1) == ImageAccess::Warn
        {
            cover = cover.child(self.button(
                cx,
                "detail-reveal",
                ButtonKind::Secondary,
                "Show images for this book",
                |s, _, _| {
                    s.revealed = s.active.as_ref().map(|g| g.url.clone());
                },
            ));
        } else if self.image_failed(&g, 0) && self.image_policy(&g, 0) == ImageAccess::Open {
            cover = cover.child(self.button(
                cx,
                "detail-cover-retry",
                ButtonKind::Secondary,
                "Retry cover",
                |s, _, _| {
                    if let Some(g) = s.active.clone() {
                        s.retry_image(&g, 0);
                    }
                },
            ));
        }
        let pane = &self.community.pane;
        let data = pane.data.as_ref();
        let japanese = data.map(|v| v.japanese.as_str()).unwrap_or_default();
        let original = data
            .map(|v| v.title.as_str())
            .filter(|v| !v.is_empty())
            .unwrap_or(&g.title);
        let title = if self.lib.details.japanese && !japanese.is_empty() {
            japanese
        } else {
            original
        };
        let mut info = column().flex_1().gap(px(12.)).child(
            heading(
                title.to_owned(),
                if self.available >= 760. { 32. } else { 24. },
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|s, _, _, c| {
                    s.community.pane.menu = true;
                    c.notify();
                }),
            ),
        );
        if pane.menu {
            info = info.child(self.gallery_menu(&g, title, cx));
        }
        if !pane.error.is_empty() {
            info = info.child(meta(pane.error.clone(), t).text_color(rgb(t.attention)));
        }
        let mut tools = row().flex_wrap().child(self.icon_button(
            cx,
            "detail-menu",
            Icon::More,
            "Copy title or link",
            |s, _, _| s.community.pane.menu = !s.community.pane.menu,
        ));
        if !japanese.is_empty() && japanese != original {
            tools = tools.child(self.button(
                cx,
                "detail-title-alternate",
                ButtonKind::Quiet,
                if self.lib.details.japanese {
                    "Use original title"
                } else {
                    "Use Japanese title"
                },
                |s, _, _| {
                    s.lib.details.japanese = !s.lib.details.japanese;
                    s.save();
                },
            ));
        }
        if g.site != Site::Local {
            let site = g.site;
            let query = title.to_owned();
            tools = tools.child(self.button(
                cx,
                "detail-similar",
                ButtonKind::Quiet,
                "Similar titles",
                move |s, w, c| s.matching_books(site, &query, false, w, c),
            ));
            if let Some(uploader) = data
                .map(|d| d.uploader.as_str())
                .filter(|s| !s.is_empty())
                .or_else(|| {
                    g.tags
                        .iter()
                        .find(|t| t.kind == "uploader")
                        .map(|t| t.name.as_str())
                })
            {
                let name = uploader.to_owned();
                tools = tools.child(self.button(
                    cx,
                    "detail-uploader",
                    ButtonKind::Quiet,
                    format!("By {name}"),
                    move |s, w, c| s.matching_books(site, &name, true, w, c),
                ));
            }
        }
        if let Some(d) = data {
            if !d.pretty.is_empty() && d.pretty != title {
                info = info.child(meta(d.pretty.clone(), t));
            }
            if d.expunged {
                info = info.child(meta("Expunged by provider", t).text_color(rgb(t.attention)));
            }
            if pane.following {
                tools = tools.child(meta("Opening version…", t));
            } else {
                for (label, link) in [("Parent gallery", &d.parent), ("Newer version", &d.newer)] {
                    if let Some(url) = link.clone() {
                        tools = tools.child(self.button(
                            cx,
                            format!("detail-version-{}", d.parent.as_ref() == Some(&url)),
                            ButtonKind::Secondary,
                            label,
                            move |s, w, c| s.follow_version(url.clone(), w, c),
                        ));
                    }
                }
            }
        }
        let mut summary = Vec::new();
        if let Some(artist) = g.artist() {
            summary.push(artist.to_owned());
        }
        if let Some(language) = g.language() {
            summary.push(language.to_owned());
        }
        if g.pages > 0 {
            summary.push(format!("{} pages", g.pages));
        }
        if let Some(d) = data {
            let published = self.lib.maintenance.provider_time(&d.published);
            for item in [&d.category, &published, &d.rating] {
                if !item.is_empty() {
                    summary.push(item.clone());
                }
            }
            if let Some(n) = d.favorites {
                summary.push(format!("{n} favorites"));
            }
            if let Some(n) = d.ratings {
                summary.push(format!("{n} ratings"));
            }
        }
        if !summary.is_empty() {
            info = info.child(div().text_color(rgb(t.muted)).child(summary.join("  ·  ")));
        }
        info = info
            .child(self.book_actions(&g, cx))
            .child(self.shelves(&g, cx))
            .child(tools);
        if self.reader.confirm.is_some() {
            info = info.child(self.confirm_removal(cx));
        }
        let mut body = div()
            .flex()
            .flex_col()
            .gap(px(24.))
            .pb(px(24.))
            .child(row().items_start().gap(px(20.)).child(cover).child(info));
        if !g.tags.is_empty() {
            let mut tags = row().flex_wrap();
            let mut seen = HashSet::new();
            for tag in g.tags.iter().filter(|t| seen.insert(*t)).cloned() {
                let color = self.watch_color(g.site, &tag);
                let label = if matches!(g.site, Site::Eh | Site::Ex) && tag.kind != "local" {
                    self.tag_label(&tag)
                } else {
                    tag.name.clone()
                };
                let button = self.button(
                    cx,
                    format!("detail-tag-{}-{}", tag.kind, tag.name),
                    ButtonKind::Secondary,
                    format!("{} · {label}", tag.kind),
                    move |s, w, c| s.search_tag(tag.clone(), w, c),
                );
                tags = tags.child(
                    div()
                        .when_some(color, |el, color| el.border_l_4().border_color(rgb(color)))
                        .child(button),
                );
            }
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(heading("Tags", 18.))
                    .child(tags),
            );
        }
        if g.pages > 0 {
            body = body.child(self.filmstrip(&g, cx));
        }
        body = body.child(self.community_bar(&g, cx));
        body = body
            .child(self.source_actions(&g, cx))
            .child(self.block_actions(&g, cx));
        div()
            .id("book-detail")
            .size_full()
            .min_h_0()
            .track_scroll(&self.reader.detail_scroll)
            .overflow_y_scroll()
            .child(nav)
            .child(body)
            .into_any_element()
    }
}
