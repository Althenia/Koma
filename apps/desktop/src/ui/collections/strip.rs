use super::*;

const AHEAD: usize = 4;

impl Desk {
    pub(in crate::ui) fn strip_height(&self) -> f32 {
        if self.shelves[self.tab].items.len() < 2 {
            0.
        } else {
            wall::strip_height(self.viewport.1)
        }
    }

    pub(super) fn book_strip(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let t = self.theme();
        let shelf = &self.shelves[self.tab];
        let index = shelf.opened.as_ref()?.index?;
        if shelf.items.len() < 2 {
            return None;
        }
        let order = self.home_rows().then(|| shelf.plan.order());
        let total = order.as_ref().map_or(shelf.items.len(), Vec::len);
        let at = match &order {
            Some(order) => order.iter().position(|shown| *shown == index)?,
            None => index,
        };
        let book = |at: usize| order.as_ref().map_or(at, |order| order[at]);
        let pad = self.pad();
        let strip = wall::strip(self.available - 2. * pad, self.viewport.1, at, total);
        let previous = book(wall::turn(at, total, false));
        let next = book(wall::turn(at, total, true));
        let end = strip.first + strip.count;
        let mut covers = div()
            .flex()
            .flex_1()
            .min_w_0()
            .justify_center()
            .gap(px(koma_desktop::theme::GUTTER));
        for place in strip.first..end {
            let index = book(place);
            let Some(g) = self.book_at(index) else {
                continue;
            };
            let on = place == at;
            let name = self.card_title(g);
            let menu = g.clone();
            covers = covers.child(
                self.trigger(
                    format!("strip-{index}-{}", g.url),
                    name.clone(),
                    cx,
                    move |s, w, c| s.turn_book(index, false, w, c),
                )
                .when(on, |d| d.aria_description(self.tr("Chosen")))
                .aria_keyshortcuts("Shift+F10")
                .flex_shrink_0()
                .w(px(strip.cover + 4.))
                .when(on, |d| d.border_color(rgb(t.accent)))
                .on_key_down(cx.listener(move |s, e: &KeyDownEvent, w, c| {
                    if s.card_key(index, e, w, c) {
                        c.stop_propagation();
                        c.notify();
                    }
                }))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |s, e: &MouseDownEvent, w, c| {
                        s.book_menu(menu.clone(), e.position, w, c);
                        c.stop_propagation();
                    }),
                )
                .child(self.cover(g, strip.cover, strip.cover * 1.5))
                .when(strip.titles, |d| {
                    d.child(meta(name, t).mt(px(4.)).truncate())
                }),
            );
        }
        if self.lib.shelf_options.prefetch {
            for place in end..(end + AHEAD).min(total) {
                if let Some(g) = self.book_at(book(place)) {
                    self.picture_at(g, 0, strip.cover);
                }
            }
        }
        Some(
            div()
                .id("book-strip")
                .role(Role::Navigation)
                .aria_label(self.tr("Books beside this one"))
                .flex()
                .items_center()
                .flex_shrink_0()
                .w_full()
                .h(px(self.strip_height()))
                .px(px(pad))
                .bg(rgb(t.raised))
                .on_key_down(cx.listener(move |s, e: &KeyDownEvent, w, c| {
                    let to = match e.keystroke.key.as_str() {
                        "left" => previous,
                        "right" => next,
                        _ => return,
                    };
                    if e.keystroke.modifiers == Modifiers::default() {
                        s.turn_book(to, true, w, c);
                        c.stop_propagation();
                        c.notify();
                    }
                }))
                .child(self.icon_button(
                    cx,
                    "strip-previous",
                    Icon::Left,
                    "Previous book",
                    move |s, w, c| s.turn_book(previous, true, w, c),
                ))
                .child(covers)
                .child(self.icon_button(
                    cx,
                    "strip-next",
                    Icon::Right,
                    "Next book",
                    move |s, w, c| s.turn_book(next, true, w, c),
                ))
                .into_any_element(),
        )
    }

    fn turn_book(
        &mut self,
        index: usize,
        keep_focus: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let shelf = &mut self.shelves[self.tab];
        if shelf.opened.as_ref().and_then(|opened| opened.index) == Some(index) {
            return;
        }
        let y = shelf.y();
        shelf.kept = shelf.plan.band.map(|band| band.top + band.height - y);
        self.collections.held = false;
        let focus = w.focused(cx).filter(|_| keep_focus);
        self.open_card(index, w, cx);
        if let Some(focus) = focus {
            focus.focus(w, cx);
        }
    }
}
