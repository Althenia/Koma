use super::*;

const FOLDER_FORM: &str = "folder-form";
const FOLDER_PICK: &str = "folder-pick";
const TRAY_TILE: f32 = 216.;

/// A book on its way to a folder.
pub(in crate::ui) struct DraggedBook {
    url: String,
    title: String,
    cover: Option<Arc<Image>>,
    theme: Theme,
}

struct DragPreview(Option<Arc<Image>>, String, Theme);

impl Render for DragPreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let t = self.2;
        column()
            .w(px(112.))
            .p(px(6.))
            .gap(px(6.))
            .bg(rgb(t.raised))
            .shadow(vec![
                BoxShadow::new(px(0.), px(12.), rgba(0x04060b80).into()).blur_radius(px(28.)),
            ])
            .child(
                div()
                    .w(px(100.))
                    .h(px(140.))
                    .overflow_hidden()
                    .bg(rgb(t.ground))
                    .children(
                        self.0
                            .clone()
                            .map(|image| img(image).size_full().object_fit(ObjectFit::Cover)),
                    ),
            )
            .child(
                div()
                    .text_size(px(12.))
                    .line_height(px(16.))
                    .truncate()
                    .child(self.1.clone()),
            )
    }
}

impl Desk {
    /// Lets a cover on a Library shelf be dragged onto a folder.
    pub(in crate::ui) fn book_drag(
        &self,
        g: &Gallery,
        card: Stateful<Div>,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        if self.place() != Place::Library || self.page != 0 || self.lock.locked() {
            return card;
        }
        let value = DraggedBook {
            url: g.url.clone(),
            title: self.card_title(g),
            cover: self.picture_at(g, 0, 100.),
            theme: self.theme(),
        };
        let desk = cx.weak_entity();
        card.on_drag(value, move |book, _, w, cx| {
            let _ = desk.update(cx, |s, c| {
                s.collections.hold = None;
                s.swipe_start = None;
                s.shelving.dragging = Some(book.url.clone());
                c.notify();
            });
            w.refresh();
            let preview = DragPreview(book.cover.clone(), book.title.clone(), book.theme);
            cx.new(|_| preview)
        })
    }

    pub(in crate::ui) fn folder_saved(&mut self, text: String) {
        self.status = text;
        self.invalidate();
        self.save();
    }

    fn file_into(&mut self, url: &str, folder: &str) {
        let title = self
            .lib
            .entries
            .iter()
            .find(|g| g.url == url)
            .map(|g| self.card_title(g))
            .unwrap_or_default();
        match self.lib.file_book(url, folder) {
            Ok(true) => self.folder_saved(
                self.tr("{title} is now in {folder}.")
                    .replace("{title}", &title)
                    .replace("{folder}", folder),
            ),
            Ok(false) => {
                self.status = self
                    .tr("{title} is already in {folder}.")
                    .replace("{title}", &title)
                    .replace("{folder}", folder)
            }
            Err(error) => self.status = self.tr(error).to_owned(),
        }
    }

    fn take_out(&mut self, url: &str) {
        if let Some(folder) = self.lib.unfile_book(url) {
            let title = self
                .lib
                .entries
                .iter()
                .find(|g| g.url == url)
                .map(|g| self.card_title(g))
                .unwrap_or_default();
            self.folder_saved(
                self.tr("{title} left {folder}. It stays in your library.")
                    .replace("{title}", &title)
                    .replace("{folder}", &folder),
            );
        }
    }

    pub(in crate::ui) fn open_folder_form(
        &mut self,
        form: FolderForm,
        file: Option<String>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = match &form {
            FolderForm::Rename(name) => name.clone(),
            _ => String::new(),
        };
        let typing = !matches!(form, FolderForm::Remove(_));
        let s = &mut self.shelving;
        s.form = form;
        s.error = "";
        s.file = file;
        s.name.update(cx, |field, c| field.set(&name, w, c));
        if !self.layer_open(FOLDER_FORM) {
            self.toggle_layer(FOLDER_FORM, w, cx);
        }
        if typing {
            self.shelving.name.focus_handle(cx).focus(w, cx);
        }
        cx.notify();
    }

    fn submit_folder(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let typed = self.shelving.name.read(cx).content.to_string();
        let done = match self.shelving.form.clone() {
            FolderForm::New => self.lib.create_folder(&typed).map(|name| {
                let text = self
                    .tr("Made the folder {folder}.")
                    .replace("{folder}", &name);
                (name, text)
            }),
            FolderForm::Rename(old) => self.lib.rename_folder(&old, &typed).map(|name| {
                if let Some(FolderId::Own(open)) = &mut self.collections.narrow.folder
                    && *open == old
                {
                    open.clone_from(&name);
                }
                let text = self
                    .tr("Renamed {from} to {folder}.")
                    .replace("{from}", &old)
                    .replace("{folder}", &name);
                (name, text)
            }),
            FolderForm::Remove(name) => {
                self.lib.remove_folder(&name);
                if self.collections.narrow.folder == Some(FolderId::Own(name.clone())) {
                    self.collections.narrow.folder = None;
                }
                let text = self
                    .tr("Removed the folder {folder}. Its books stay in your library.")
                    .replace("{folder}", &name);
                Ok((name, text))
            }
        };
        match done {
            Ok((name, text)) => {
                self.folder_saved(text);
                if let Some(url) = self.shelving.file.take() {
                    self.file_into(&url, &name);
                }
                self.close_layer(w, cx);
            }
            Err(error) => self.shelving.error = error,
        }
        cx.notify();
    }

    pub(in crate::ui) fn folder_form_layer(&self, cx: &Context<Self>) -> Option<AnyElement> {
        if !self.layer_open(FOLDER_FORM) {
            return None;
        }
        let t = self.theme();
        let s = &self.shelving;
        let (title, text, save, kind) = match &s.form {
            FolderForm::New => (
                self.tr("New folder").to_owned(),
                self.tr("Books you put in it stay in your library and on their shelves."),
                "Make folder",
                Primary,
            ),
            FolderForm::Rename(name) => (
                self.tr("Rename {folder}").replace("{folder}", name),
                self.tr("The books in it stay where they are."),
                "Rename",
                Primary,
            ),
            FolderForm::Remove(name) => (
                self.tr("Remove {folder}?").replace("{folder}", name),
                self.tr("Only the folder goes. Its books stay in your library."),
                "Remove folder",
                Danger,
            ),
        };
        let typing = !matches!(s.form, FolderForm::Remove(_));
        let content = column()
            .id("folder-form-panel")
            .h_full()
            .w_full()
            .p(px(24.))
            .gap(px(16.))
            .on_key_down(cx.listener(|s, e: &KeyDownEvent, w, c| {
                if e.keystroke.key == "enter"
                    && s.shelving.name.focus_handle(c).is_focused(w)
                    && !s.shelving.name.read(c).composing()
                {
                    s.submit_folder(w, c);
                    c.stop_propagation();
                }
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .child(heading(title, 22.).min_w_0().truncate())
                    .child(self.icon_button(
                        cx,
                        "folder-close",
                        Icon::Close,
                        "Cancel",
                        |s, w, c| {
                            s.shelving.file = None;
                            s.close_layer(w, c);
                        },
                    )),
            )
            .child(div().text_color(rgb(t.second)).child(text))
            .when(typing, |d| {
                d.child(
                    div()
                        .h(px(44.))
                        .px(px(12.))
                        .flex()
                        .items_center()
                        .rounded(px(10.))
                        .bg(rgb(t.ground))
                        .border_1()
                        .border_color(rgb(t.edge))
                        .text_size(px(15.))
                        .child(s.name.clone()),
                )
            })
            .when(!s.error.is_empty(), |d| {
                d.child(div().text_color(rgb(t.coral)).child(self.tr(s.error)))
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .mt_auto()
                    .pt(px(16.))
                    .gap(px(12.))
                    .border_t_1()
                    .border_color(rgb(t.rule))
                    .child(self.button(cx, "folder-save", kind, save, |s, w, c| {
                        s.submit_folder(w, c)
                    }))
                    .child(
                        self.button(cx, "folder-cancel", Secondary, "Cancel", |s, w, c| {
                            s.shelving.file = None;
                            s.close_layer(w, c);
                        }),
                    ),
            );
        let sheet_w = (self.viewport.0 * 0.96).min(392.);
        let shadow = if t.is_dark() { 0x04060bb8 } else { 0x1e203c33 };
        Some(
            deferred(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .flex()
                    .justify_end()
                    .bg(rgba(0x05060a38))
                    .occlude()
                    .child(
                        div()
                            .w(px(sheet_w))
                            .h_full()
                            .bg(rgb(t.raised))
                            .border_l_1()
                            .border_color(rgb(t.rule))
                            .shadow(vec![
                                BoxShadow::new(px(-12.), px(0.), rgba(shadow).into())
                                    .blur_radius(px(40.)),
                            ])
                            .child(content),
                    ),
            )
            .with_priority(3)
            .into_any_element(),
        )
    }

    /// Opens the list of your folders for one book, where its menu was.
    pub(in crate::ui) fn pick_folder(
        &mut self,
        g: Gallery,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let place = self
            .community
            .menu
            .as_ref()
            .map_or_else(|| w.mouse_position(), |(_, place)| *place);
        self.shelving.picking = Some((g.url, place));
        if !self.layer_open(FOLDER_PICK) {
            self.toggle_layer(FOLDER_PICK, w, cx);
        }
    }

    pub(in crate::ui) fn folder_pick_layer(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let (url, place) = self
            .shelving
            .picking
            .as_ref()
            .filter(|_| self.layer_open(FOLDER_PICK))?;
        let now = self.lib.folder_of(url);
        let mut items: Vec<MenuItem> = self
            .lib
            .own_folders
            .iter()
            .map(|folder| {
                let (book, name) = (url.clone(), folder.name.clone());
                MenuItem::new(
                    format!("move-to-{}", folder.name),
                    folder.name.clone(),
                    move |s, _, _| s.file_into(&book, &name),
                )
                .on(now == Some(folder.name.as_str()))
            })
            .collect();
        if !items.is_empty() {
            items.push(MenuItem::rule());
        }
        let book = url.clone();
        items.push(MenuItem::new(
            "move-to-new",
            "New folder…",
            move |s, w, c| s.open_folder_form(FolderForm::New, Some(book.clone()), w, c),
        ));
        if let Some(folder) = now {
            let book = url.clone();
            items.push(MenuItem::new(
                "move-out",
                self.tr("Take out of {folder}").replace("{folder}", folder),
                move |s, _, _| s.take_out(&book),
            ));
        }
        Some(
            deferred(
                anchored()
                    .position(*place)
                    .snap_to_window_with_margin(px(8.))
                    .child(self.popover(Some(290.), self.menu(cx, "folder-pick-items", items))),
            )
            .with_priority(2)
            .into_any_element(),
        )
    }

    /// While a book is dragged, the folders it can go into wait at the bottom of the window.
    pub(in crate::ui) fn folder_tray(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !cx.has_active_drag() {
            self.shelving.dragging = None;
        }
        let url = self.shelving.dragging.clone()?;
        let t = self.theme();
        let now = self.lib.folder_of(&url).map(str::to_owned);
        let target = |id: String, label: String| {
            div()
                .id(SharedString::from(id))
                .flex()
                .items_center()
                .flex_shrink_0()
                .w(px(TRAY_TILE))
                .h(px(76.))
                .p(px(8.))
                .gap(px(10.))
                .rounded(px(10.))
                .bg(rgb(t.ground))
                .border_1()
                .border_color(rgb(t.rule))
                .aria_label(label)
                .drag_over::<DraggedBook>(move |style, _, _, _| {
                    style.border_color(rgb(t.accent)).bg(rgb(t.hover))
                })
        };
        let mut tiles: Vec<AnyElement> = self
            .lib
            .own_folders
            .iter()
            .map(|folder| {
                let name = folder.name.clone();
                let cover = folder
                    .books
                    .iter()
                    .find_map(|book| self.lib.entries.iter().find(|g| g.url == *book));
                let count = self.count_text(folder.books.len(), "1 book", "{n} books");
                let here = now.as_deref() == Some(folder.name.as_str());
                target(format!("drop-{name}"), format!("{name}, {count}"))
                    .on_drop(cx.listener(move |s, book: &DraggedBook, _, c| {
                        s.shelving.dragging = None;
                        s.file_into(&book.url, &name);
                        c.notify();
                    }))
                    .child(
                        div()
                            .w(px(40.))
                            .h(px(56.))
                            .flex_shrink_0()
                            .overflow_hidden()
                            .bg(rgb(t.raised))
                            .children(cover.map(|g| self.cover(g, 40., 56.))),
                    )
                    .child(
                        column()
                            .min_w_0()
                            .child(
                                div()
                                    .truncate()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(folder.name.clone()),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_color(rgb(if here { t.accent } else { t.second }))
                                    .child(if here {
                                        self.tr("It is here").to_owned()
                                    } else {
                                        count
                                    }),
                            ),
                    )
                    .into_any_element()
            })
            .collect();
        tiles.push(
            target("drop-new".into(), self.tr("New folder").to_owned())
                .on_drop(cx.listener(|s, book: &DraggedBook, w, c| {
                    s.shelving.dragging = None;
                    s.open_folder_form(FolderForm::New, Some(book.url.clone()), w, c);
                }))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(px(40.))
                        .flex_shrink_0()
                        .child(Icon::Plus.draw(20., t.accent)),
                )
                .child(
                    div()
                        .truncate()
                        .text_color(rgb(t.accent))
                        .child(self.tr("New folder")),
                )
                .into_any_element(),
        );
        Some(
            column()
                .id("folder-tray")
                .absolute()
                .left_0()
                .bottom_0()
                .w_full()
                .px(px(self.pad()))
                .pt(px(12.))
                .pb(px(16.))
                .gap(px(10.))
                .bg(rgb(t.raised))
                .border_t_1()
                .border_color(rgb(t.rule))
                .child(
                    div()
                        .text_color(rgb(t.second))
                        .child(self.tr("Drop the book on a folder. Esc stops.")),
                )
                .child(
                    div()
                        .id("folder-tray-row")
                        .flex()
                        .gap(px(12.))
                        .overflow_x_scroll()
                        .children(tiles),
                )
                .into_any_element(),
        )
    }
}
