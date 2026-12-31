use super::*;
use std::ops::Range;

const CELL: f32 = 98.;
const GAP: f32 = 8.;

impl Desk {
    pub(super) fn page_picture(&self, g: &Gallery, page: usize, width: f32) -> Option<Arc<Image>> {
        (!self.lib.hide_covers)
            .then(|| self.picture_at(g, page, width))
            .flatten()
    }
    fn page_columns(&self) -> usize {
        let inner = self.viewport.0 - 2. * self.pad();
        (((inner + GAP) / (CELL + GAP)).floor() as usize).max(3)
    }
    pub(super) fn reveal_page(&mut self) {
        let columns = self.page_columns();
        self.reader
            .pages_scroll
            .scroll_to_item((self.page - 1) / columns, ScrollStrategy::Center);
    }
    fn browse_page(&mut self, page: usize) {
        self.jump_to(page);
        self.reveal_page();
    }
    fn page_tile(&self, g: &Gallery, page: usize, width: f32, cx: &Context<Self>) -> AnyElement {
        let t = self.theme();
        let current = self.screen(g, self.page).contains(&page);
        let ink = if current {
            t.accent
        } else if page > self.page {
            t.third
        } else {
            t.edge
        };
        let mut picture = div()
            .w_full()
            .h(px(width * 1.5))
            .overflow_hidden()
            .bg(rgb(t.raised))
            .border(px(3.))
            .border_color(rgb(if current { t.accent } else { t.reader }));
        if let Some(image) = self.page_picture(g, page, width) {
            picture = picture.child(img(image).size_full().object_fit(ObjectFit::Contain));
        }
        self.labeled_trigger(
            format!("page-{page}"),
            format!("{} {page}", self.tr("Open page")),
            false,
            cx,
            move |s, w, cx| {
                s.close_reader_panel(w, cx);
                s.jump_to(page);
            },
        )
        .when(current, |d| d.aria_description(self.tr("Chosen")))
        .w(px(width))
        .flex_shrink_0()
        .flex()
        .flex_col()
        .child(picture)
        .child(folio_num(page.to_string(), 13.).text_color(rgb(ink)))
        .into_any_element()
    }
    fn jump_items(&self, total: usize) -> Vec<MenuItem> {
        [
            ("reader-first", "First page", 1),
            (
                "reader-minus-ten",
                "10 pages back",
                self.page.saturating_sub(10).max(1),
            ),
            (
                "reader-plus-ten",
                "10 pages on",
                self.page.saturating_add(10).min(total),
            ),
            ("jump-pct-25", "25%", (total / 4).max(1)),
            ("jump-pct-50", "50%", (total / 2).max(1)),
            ("jump-pct-75", "75%", (total * 3 / 4).max(1)),
            ("reader-last", "Last page", total),
        ]
        .into_iter()
        .map(|(id, label, page)| MenuItem::new(id, label, move |s, _, _| s.browse_page(page)))
        .collect()
    }
    pub(super) fn all_pages(&self, g: &Gallery, cx: &Context<Self>) -> AnyElement {
        let t = self.theme();
        let total = g.pages;
        let page = self.page;
        let pad = self.pad();
        let columns = self.page_columns();
        let width = (self.viewport.0 - 2. * pad - GAP * (columns - 1) as f32) / columns as f32;
        let height = width * 1.5 + 22. + 14.;
        let rtl = self.mode().rtl();
        let left = total.saturating_sub(page);
        let header = row()
            .flex_none()
            .w_full()
            .min_h(px(76.))
            .px(px(pad))
            .gap(px(if self.narrow() { 12. } else { 26. }))
            .child(row().w(px(170.)).flex_none().child(self.action(
                cx,
                "reader-pages-back",
                ButtonKind::Quiet,
                Icon::Back,
                format!("{} {page}", self.tr("Back to page")),
                |s, w, cx| {
                    s.close_reader_panel(w, cx);
                },
            )))
            .child(
                column()
                    .flex_1()
                    .child(heading(g.title.clone(), 18.).truncate())
                    .child(
                        meta(
                            format!("{total} {}, {left} {}", self.tr("pages"), self.tr("left")),
                            t,
                        )
                        .truncate(),
                    ),
            )
            .child(self.reader_choice(cx, "reader-jump", "Go to page", self.jump_items(total)))
            .child(self.stepper(
                cx,
                "reader-page",
                page.to_string(),
                move |s, delta, _, _| {
                    s.browse_page(s.page.saturating_add_signed(delta as isize).clamp(1, total))
                },
            ));
        let grid = uniform_list(
            "reader-all-pages-grid",
            total.div_ceil(columns),
            cx.processor(move |s, rows: Range<usize>, _, cx| {
                s.in_reader_colors(|s| {
                    let Some(g) = s.active.clone() else {
                        return vec![];
                    };
                    rows.map(|line| {
                        let first = line * columns + 1;
                        let mut cells = div()
                            .flex()
                            .h(px(height))
                            .px(px(pad))
                            .gap(px(GAP))
                            .when(rtl, |el| el.flex_row_reverse());
                        for p in first..=(first + columns - 1).min(g.pages) {
                            cells = cells.child(s.page_tile(&g, p, width, cx));
                        }
                        cells
                    })
                    .collect()
                })
            }),
        )
        .track_scroll(&self.reader.pages_scroll)
        .flex_1()
        .min_h_0()
        .w_full();
        column()
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgb(t.reader))
            .child(header)
            .child(grid)
            .into_any_element()
    }
}
