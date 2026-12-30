use super::*;

impl Desk {
    /// Previous and next book, with the place of this one on the shelf. They sit
    /// in the book's own tab row, so the book keeps the whole height.
    pub(in crate::ui) fn book_turns(&self, cx: &Context<Self>) -> Option<AnyElement> {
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
        let previous = book(wall::turn(at, total, false));
        let next = book(wall::turn(at, total, true));
        if self.lib.shelf_options.prefetch {
            for index in [previous, next] {
                if let Some(g) = self.book_at(index) {
                    self.picture_at(g, 0, 160.);
                }
            }
        }
        let place = self
            .tr("{n} of {total}")
            .replace("{n}", &grouped(at + 1))
            .replace("{total}", &grouped(total));
        Some(
            row()
                .id("book-turns")
                .role(Role::Navigation)
                .aria_label(self.tr("Books beside this one"))
                .flex_none()
                .items_center()
                .gap(px(4.))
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
                .child(meta(place, self.theme()).whitespace_nowrap())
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
