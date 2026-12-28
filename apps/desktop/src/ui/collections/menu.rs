use super::*;

#[derive(Clone, Copy, PartialEq)]
enum Action {
    Details,
    Keep,
    Favorite,
    Later,
    Forget,
    Cancel,
    Clear,
}

pub(super) struct Overlay {
    book: Option<Gallery>,
    actions: Vec<(Action, &'static str)>,
    selected: usize,
    previous: Option<FocusHandle>,
}

impl Desk {
    pub(super) fn card_menu(
        &self,
        card: Stateful<Div>,
        book: &Gallery,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let right = Rc::new(book.clone());
        let key = right.clone();
        let hold = right.clone();
        card.aria_keyshortcuts("Shift+F10")
            .on_key_down(cx.listener(move |s, event: &KeyDownEvent, w, c| {
                if event.keystroke.key == "f10" && event.keystroke.modifiers.shift {
                    s.show_shelf_overlay(Some((*key).clone()), w, c);
                    c.stop_propagation();
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |s, _, w, c| {
                    s.show_shelf_overlay(Some((*right).clone()), w, c);
                    c.stop_propagation();
                }),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |s, event: &MouseDownEvent, w, c| {
                    let book = (*hold).clone();
                    let tab = s.tab;
                    let start = event.position;
                    let timer = c.background_executor().timer(Duration::from_millis(550));
                    s.shelves[tab].press = Some(c.spawn_in(w, async move |view, cx| {
                        timer.await;
                        let _ = view.update_in(cx, |s, w, c| {
                            if s.tab == tab
                                && s.page == 0
                                && !s.palette
                                && !s.lock.locked()
                                && w.is_window_active()
                                && (w.mouse_position() - start).magnitude() <= 6.
                            {
                                s.show_shelf_overlay(Some(book), w, c);
                            }
                        });
                    }));
                }),
            )
    }

    pub(super) fn show_shelf_overlay(
        &mut self,
        book: Option<Gallery>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let actions = if let Some(g) = &book {
            let mut choices = vec![(Action::Details, "Details")];
            if !self.lib.entries.iter().any(|entry| entry.url == g.url) {
                choices.push((Action::Keep, "Add to Library"));
            }
            choices.push((
                Action::Favorite,
                if self.lib.favorites.contains(&g.url) {
                    "Remove from Favorites"
                } else {
                    "Add to Favorites"
                },
            ));
            choices.push((
                Action::Later,
                if self.lib.later.contains(&g.url) {
                    "Remove from Read later"
                } else {
                    "Add to Read later"
                },
            ));
            if self.lib.history.contains(&g.url) {
                choices.push((Action::Forget, "Remove from History"));
            }
            choices
        } else {
            vec![(Action::Cancel, "Cancel"), (Action::Clear, "Clear history")]
        };
        self.hint_open = false;
        self.search_tools = discover::Tools::Closed;
        self.shelves[self.tab].overlay = Some(Overlay {
            book,
            actions,
            selected: 0,
            previous: w.focused(cx),
        });
        self.focus.focus(w, cx);
        cx.notify();
    }

    pub(in crate::ui) fn close_shelf_overlay(&mut self) {
        let shelf = &mut self.shelves[self.tab];
        shelf.overlay = None;
        shelf.press = None;
        shelf.from_home = false;
    }

    fn choose_shelf_action(&mut self, action: Action, w: &mut Window, cx: &mut Context<Self>) {
        let Some(overlay) = self.shelves[self.tab].overlay.take() else {
            return;
        };
        overlay
            .previous
            .as_ref()
            .unwrap_or(&self.focus)
            .focus(w, cx);
        match (action, overlay.book) {
            (Action::Details, Some(g)) => {
                self.remember_card(&g.url);
                return self.details(g, w, cx);
            }
            (Action::Keep, Some(g)) => self.lib.keep(&g),
            (Action::Favorite | Action::Later, Some(g)) => {
                self.lib.keep(&g);
                toggle(
                    if action == Action::Favorite {
                        &mut self.lib.favorites
                    } else {
                        &mut self.lib.later
                    },
                    g.url,
                );
            }
            (Action::Forget, Some(g)) => self.lib.forget_history(&g.url),
            (Action::Clear, None) => self.lib.clear_history(),
            _ => return,
        }
        self.invalidate();
        self.save();
        self.focus.focus(w, cx);
    }

    pub(in crate::ui) fn shelf_overlay_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.palette || self.page != 0 || matches!(self.tab, 3 | 7) {
            return false;
        }
        let key = e.keystroke.key.as_str();
        let mods = e.keystroke.modifiers;
        if let Some(overlay) = &mut self.shelves[self.tab].overlay {
            let count = overlay.actions.len();
            match key {
                "escape" => self.choose_shelf_action(Action::Cancel, w, cx),
                "enter" | "space" => {
                    let action = overlay.actions[overlay.selected].0;
                    self.choose_shelf_action(action, w, cx);
                }
                "up" | "down" | "tab" => {
                    let backwards = key == "up" || key == "tab" && mods.shift;
                    overlay.selected =
                        (overlay.selected + if backwards { count - 1 } else { 1 }) % count;
                }
                _ => (),
            }
            return true;
        }
        if self.active.is_some() || self.hint_open || self.search_tools != discover::Tools::Closed {
            return false;
        }
        if key == "f10"
            && mods.shift
            && self.focus.is_focused(w)
            && !self.dashboard()
            && !self.shelves[self.tab].browsing_groups()
            && let Some(g) = self.book_at(self.shelves[self.tab].selected).cloned()
        {
            self.show_shelf_overlay(Some(g), w, cx);
            return true;
        }
        if !e.is_held
            && ((key == "escape" && !self.input.focus_handle(cx).is_focused(w))
                || (key == "left" && mods.alt))
        {
            return self.shelf_back(w, cx);
        }
        false
    }

    pub(super) fn shelf_overlay(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let overlay = self.shelves[self.tab].overlay.as_ref()?;
        let t = self.theme();
        let caption = overlay.book.as_ref().map_or_else(
            || "Clear all reading history? Books, files and saved positions stay.".to_owned(),
            |g| self.book_title(g),
        );
        let mut panel = column()
            .id("shelf-menu")
            .role(Role::Dialog)
            .aria_label(caption.clone())
            .w(px(304.))
            .max_h_full()
            .overflow_y_scroll()
            .p_3()
            .gap_1()
            .bg(rgb(t.surface_1))
            .rounded(px(10.))
            .border_1()
            .border_color(rgb(t.rule))
            .occlude()
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(title(caption).line_clamp(2).pb(px(4.)));
        for (index, &(action, label)) in overlay.actions.iter().enumerate() {
            let selected = index == overlay.selected;
            panel = panel.child(
                self.trigger(
                    format!("shelf-action-{index}"),
                    label,
                    cx,
                    move |s, w, c| s.choose_shelf_action(action, w, c),
                )
                .tab_stop(false)
                .aria_selected(selected)
                .px(px(10.))
                .flex()
                .items_center()
                .rounded(px(6.))
                .h(px(34.))
                .flex_shrink_0()
                .when(selected, |d| {
                    d.bg(rgb(t.selection))
                        .border_1()
                        .border_color(rgb(t.focus))
                        .font_weight(FontWeight::SEMIBOLD)
                })
                .when(action == Action::Clear, |d| {
                    d.text_color(rgb(t.danger)).bg(rgb(t.danger_subtle))
                })
                .hover(move |d| d.bg(rgb(t.surface_2)))
                .child(self.tr(label)),
            );
        }
        Some(
            div()
                .id("shelf-overlay")
                .absolute()
                .inset_0()
                .bg(rgba(0x110f0d88))
                .occlude()
                .flex()
                .items_center()
                .justify_center()
                .on_click(cx.listener(|s, _, w, c| {
                    s.choose_shelf_action(Action::Cancel, w, c);
                    c.stop_propagation();
                    c.notify();
                }))
                .child(panel)
                .into_any_element(),
        )
    }
}
