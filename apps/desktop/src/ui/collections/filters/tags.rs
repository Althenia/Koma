use super::*;
use std::ops::Range;

const KINDS: [(&str, &str); 9] = [
    ("tag", "Tags"),
    ("artist", "Artists"),
    ("group", "Groups"),
    ("parody", "Series"),
    ("character", "Characters"),
    ("female", "Female"),
    ("male", "Male"),
    ("mixed", "Mixed"),
    ("other", "Other"),
];
const TAG_LINE: f32 = 44.;

impl Desk {
    pub(in crate::ui) fn library_tags_open(&self) -> bool {
        self.shelving.tags == Some(self.tab) && self.active.is_none()
    }

    pub(in crate::ui) fn toggle_library_tags(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.layer = None;
        if self.library_tags_open() {
            self.shelving.tags = None;
            self.focus.focus(w, cx);
        } else {
            self.shelving.tags = Some(self.tab);
            self.shelving
                .find
                .update(cx, |field, c| field.set("", w, c));
            self.shelving.find.focus_handle(cx).focus(w, cx);
        }
        cx.notify();
    }

    /// The tags on this shelf that fit the chosen kind and the letters typed, most used first.
    fn library_tag_rows(&self, cx: &App) -> Vec<(Tag, usize)> {
        let typed = self.shelving.find.read(cx).content.trim().to_lowercase();
        let kind = self.shelving.tag_kind.as_deref();
        self.shelves[self.tab]
            .facets
            .tags
            .iter()
            .filter(|(tag, _)| kind.is_none_or(|kind| tag.kind == kind))
            .filter(|(tag, _)| {
                typed.is_empty() || self.tag_label(tag).to_lowercase().contains(&typed)
            })
            .cloned()
            .collect()
    }

    fn pick_library_tag(&mut self, tag: &Tag, exclude: bool) {
        let on = self
            .query
            .chips
            .iter()
            .any(|(chip, without)| chip == tag && *without == exclude);
        self.query.chips.retain(|(chip, _)| chip != tag);
        if !on {
            self.query.add(tag.clone(), exclude);
        }
        self.shelves[self.tab].reset();
    }

    fn library_tag_line(&self, tag: &Tag, count: usize, cx: &Context<Self>) -> AnyElement {
        let t = self.theme();
        let state = self
            .query
            .chips
            .iter()
            .find(|(chip, _)| chip == tag)
            .map(|(_, without)| *without);
        let choose = |exclude: bool| {
            let picked = tag.clone();
            self.word(
                cx,
                format!(
                    "{}-{}:{}",
                    if exclude { "without" } else { "with" },
                    tag.kind,
                    tag.name
                ),
                if exclude { "Exclude" } else { "Include" },
                None,
                state == Some(exclude),
                move |s, _, _| s.pick_library_tag(&picked, exclude),
            )
        };
        let color = match state {
            Some(false) => t.accent,
            Some(true) => t.coral,
            None => koma_desktop::theme::tag_color(&tag.kind, t),
        };
        div()
            .flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .items_center()
            .gap(px(16.))
            .border_b_1()
            .border_color(rgb(t.rule))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(rgb(color))
                    .when(state.is_some(), |d| d.font_weight(FontWeight::SEMIBOLD))
                    .when(state == Some(true), |d| d.line_through())
                    .child(self.tag_label(tag)),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .text_color(rgb(t.third))
                    .child(grouped(count)),
            )
            .child(choose(false))
            .child(choose(true))
            .into_any_element()
    }

    pub(in crate::ui) fn library_tag_list(&self, cx: &Context<Self>) -> AnyElement {
        let t = self.theme();
        let facets = &self.shelves[self.tab].facets;
        let mut present: Vec<&str> = vec![];
        for (tag, _) in &facets.tags {
            if !present.contains(&tag.kind.as_str()) {
                present.push(&tag.kind);
            }
        }
        present.sort_by_key(|kind| {
            KINDS
                .iter()
                .position(|(known, _)| known == kind)
                .unwrap_or(KINDS.len())
        });
        let chosen = self.shelving.tag_kind.clone();
        let mut kinds = vec![self.word(
            cx,
            "library-tags-all",
            "All kinds",
            Some(facets.tags.len()),
            chosen.is_none(),
            |s, _, _| s.shelving.tag_kind = None,
        )];
        kinds.extend(present.into_iter().map(|kind| {
            let label = KINDS
                .iter()
                .find(|(known, _)| *known == kind)
                .map_or_else(|| Tag::new(kind, "").namespace_label(), |(_, label)| *label);
            let count = facets
                .tags
                .iter()
                .filter(|(tag, _)| tag.kind == kind)
                .count();
            let picked = kind.to_owned();
            self.word(
                cx,
                format!("library-tags-{kind}"),
                label,
                Some(count),
                chosen.as_deref() == Some(kind),
                move |s, _, _| s.shelving.tag_kind = Some(picked.clone()),
            )
        }));
        let back = self
            .text_trigger(cx, "library-tags-back", "Back to books", |s, w, c| {
                s.toggle_library_tags(w, c)
            })
            .h(px(32.))
            .hover(move |d| d.text_color(rgb(t.ink)))
            .child(self.tr("Back to books"))
            .into_any_element();
        let find = div()
            .flex()
            .items_center()
            .gap(px(24.))
            .h(px(48.))
            .flex_shrink_0()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h(px(40.))
                    .flex()
                    .items_center()
                    .text_size(px(16.))
                    .border_b_2()
                    .border_color(rgb(t.accent))
                    .child(self.shelving.find.clone()),
            )
            .child(back);
        let rows = self.library_tag_rows(cx);
        let columns = ((self.available - 2. * self.pad() + 40.) / 560.)
            .floor()
            .clamp(1., 2.) as usize;
        let lines = rows.len().div_ceil(columns);
        let body = if lines == 0 {
            div()
                .flex_1()
                .pt(px(18.))
                .text_color(rgb(t.second))
                .child(self.tr(if facets.tags.is_empty() {
                    "No book on this shelf has tags."
                } else {
                    "No tag matches these letters."
                }))
                .into_any_element()
        } else {
            let rows = Rc::new(rows);
            uniform_list(
                "library-tag-lines",
                lines,
                cx.processor(move |s, range: Range<usize>, _, cx| {
                    range
                        .map(|line| {
                            div().flex().w_full().h(px(TAG_LINE)).gap(px(40.)).children(
                                (0..columns).map(|lane| match rows.get(line + lane * lines) {
                                    Some((tag, count)) => s.library_tag_line(tag, *count, cx),
                                    None => div().flex_1().into_any_element(),
                                }),
                            )
                        })
                        .collect::<Vec<_>>()
                }),
            )
            .flex_1()
            .min_h_0()
            .w_full()
            .into_any_element()
        };
        column()
            .size_full()
            .px(px(self.pad()))
            .child(find)
            .child(word_row("Kind", kinds, t).flex_shrink_0().py(px(8.)))
            .child(
                div()
                    .flex_shrink_0()
                    .pb(px(6.))
                    .text_color(rgb(t.second))
                    .child(self.count_text(
                        self.shelves[self.tab].items.len(),
                        "1 book fits",
                        "{n} books fit",
                    )),
            )
            .child(body)
            .into_any_element()
    }
}
