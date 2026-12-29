use super::*;
use std::ops::Range;

const KINDS: [(&str, &str); 7] = [
    ("tag", "Tags"),
    ("artist", "Artists"),
    ("parody", "Series"),
    ("character", "Characters"),
    ("group", "Groups"),
    ("language", "Languages"),
    ("category", "Kinds"),
];
const ORDER: &str = "tag-order";

pub(super) struct Directory {
    pub(super) open: bool,
    field: Entity<input::TextInput>,
    typed: String,
    kind: &'static str,
    alphabetical: bool,
    page: u32,
    pages: u32,
    totals: HashMap<&'static str, u64>,
    rows: Vec<(Tag, Option<u64>)>,
    found: Option<Vec<(Tag, Option<u64>)>>,
    error: String,
    task: Option<gpui::Task<()>>,
    control: Option<ReadControl>,
    scroll: UniformListScrollHandle,
}

impl Directory {
    pub(super) fn new(cx: &mut App) -> Self {
        Self {
            open: false,
            field: input::inline(cx, "Find a tag"),
            typed: String::new(),
            kind: "tag",
            alphabetical: false,
            page: 1,
            pages: 1,
            totals: HashMap::new(),
            rows: vec![],
            found: None,
            error: String::new(),
            task: None,
            control: None,
            scroll: UniformListScrollHandle::new(),
        }
    }

    pub(super) fn stop(&mut self) {
        self.task = None;
        if let Some(read) = self.control.take() {
            read.cancel();
        }
    }

    fn shown(&self) -> &[(Tag, Option<u64>)] {
        self.found.as_deref().unwrap_or(&self.rows)
    }
}

impl Desk {
    pub(super) fn open_tags(&mut self, cx: &mut Context<Self>) {
        self.layer = None;
        self.sites.directory.open = true;
        if self.sites.directory.rows.is_empty() {
            self.load_tags(cx);
        }
    }

    fn load_tags(&mut self, cx: &mut Context<Self>) {
        let b = &mut self.sites.directory;
        b.stop();
        b.error.clear();
        b.found = None;
        let (kind, page, alphabetical) = (b.kind, b.page, b.alphabetical);
        let control = ReadControl::default();
        b.control = Some(control.clone());
        let read =
            cx.background_spawn(
                async move { control.run(|| net::nh_tags(kind, page, alphabetical)) },
            );
        b.task = Some(cx.spawn(async move |this, c| {
            let result = read.await;
            let _ = this.update(c, |s, c| {
                let b = &mut s.sites.directory;
                b.task = None;
                b.control = None;
                match result {
                    Ok(list) => {
                        b.pages = list.pages.max(1);
                        if let Some(total) = list.total {
                            b.totals.insert(kind, total);
                        }
                        b.rows = list
                            .tags
                            .into_iter()
                            .map(|entry| (entry.tag, entry.count))
                            .collect();
                        b.scroll = UniformListScrollHandle::new();
                        b.typed.clear();
                        s.search_tag_list(c);
                    }
                    Err(error) => {
                        b.rows.clear();
                        b.error = error.to_string();
                    }
                }
                c.notify();
            });
        }));
        cx.notify();
    }

    pub(in crate::ui) fn watch_tag_field(&self, cx: &mut Context<Self>) {
        cx.observe(&self.sites.directory.field, |s: &mut Self, _, c| {
            s.search_tag_list(c)
        })
        .detach();
    }

    fn search_tag_list(&mut self, cx: &mut Context<Self>) {
        let b = &mut self.sites.directory;
        let text = b.field.read(cx).content.trim().to_lowercase();
        if text == b.typed {
            return;
        }
        b.typed.clone_from(&text);
        b.stop();
        if text.is_empty() {
            b.found = None;
            if b.open && b.rows.is_empty() {
                self.load_tags(cx);
            }
            cx.notify();
            return;
        }
        let mut near: Vec<_> = b
            .rows
            .iter()
            .filter(|(tag, _)| tag.name.contains(&text))
            .cloned()
            .collect();
        b.found = Some(near.clone());
        b.scroll = UniformListScrollHandle::new();
        cx.notify();
        if text.chars().count() < 2 || !b.open {
            return;
        }
        let kind = b.kind;
        let control = ReadControl::default();
        b.control = Some(control.clone());
        let pause = cx.background_executor().timer(Duration::from_millis(210));
        let locale = self.lib.locale.clone();
        self.sites.directory.task = Some(cx.spawn(async move |this, c| {
            pause.await;
            let typed = format!("{kind}:{text}");
            let result =
                c.background_executor()
                    .spawn(async move {
                        control.run(|| net::suggest_localized(Site::Nh, &typed, &locale))
                    })
                    .await;
            let _ = this.update(c, |s, c| {
                let b = &mut s.sites.directory;
                b.task = None;
                b.control = None;
                if let Ok(tags) = result {
                    for tag in tags {
                        if tag.kind == kind && !near.iter().any(|(known, _)| *known == tag) {
                            near.push((tag, None));
                        }
                    }
                    b.found = Some(near);
                }
                c.notify();
            });
        }));
    }

    fn pick_tag(&mut self, tag: Tag, w: &mut Window, cx: &mut Context<Self>) {
        let mut query = self.query.clone();
        if query.chips.iter().any(|(chip, _)| *chip == tag) {
            query.chips.retain(|(chip, _)| *chip != tag);
        } else {
            query.add(tag, false);
        }
        self.sites.directory.stop();
        self.sites.directory.open = false;
        self.restore_query(query, w, cx);
        self.submit(Site::Nh);
    }

    fn tag_line(&self, index: usize, cx: &Context<Self>) -> AnyElement {
        let t = self.theme();
        let Some((tag, count)) = self.sites.directory.shown().get(index).cloned() else {
            return div().flex_1().into_any_element();
        };
        let on = self.query.chips.iter().any(|(chip, _)| *chip == tag);
        let color = if on {
            t.accent
        } else {
            tag_color(&tag.kind, t)
        };
        let name = tag.name.clone();
        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .border_b_1()
            .border_color(rgb(t.rule))
            .child(
                self.text_trigger(
                    cx,
                    format!("all-tags-{}-{name}", tag.kind),
                    name.clone(),
                    move |s, w, c| s.pick_tag(tag.clone(), w, c),
                )
                .when(on, |d| d.aria_description(self.tr("Chosen")))
                .h_full()
                .justify_between()
                .gap(px(12.))
                .hover(move |d| d.bg(rgb(t.hover)))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_color(rgb(color))
                        .when(on, |d| d.font_weight(FontWeight::SEMIBOLD))
                        .child(name),
                )
                .children(count.map(|count| {
                    div()
                        .flex_shrink_0()
                        .text_color(rgb(t.third))
                        .child(frame::grouped(count as usize))
                })),
            )
            .into_any_element()
    }

    pub(super) fn render_tags(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme();
        let b = &self.sites.directory;
        let back = self
            .text_trigger(cx, "tags-back", "Back to books", |s, _, _| {
                s.sites.directory.stop();
                s.sites.directory.open = false;
            })
            .hover(move |d| d.text_color(rgb(t.ink)))
            .child(self.tr("Back to books"))
            .into_any_element();
        let query = self.query_line(cx, vec![], b.field.clone(), vec![back]);
        let mut kinds: Vec<_> = KINDS
            .into_iter()
            .map(|(kind, label)| {
                self.word(
                    cx,
                    format!("tags-{kind}"),
                    label,
                    b.totals.get(kind).map(|total| *total as usize),
                    b.kind == kind,
                    move |s, _, c| {
                        s.sites.directory.kind = kind;
                        s.sites.directory.page = 1;
                        s.load_tags(c);
                    },
                )
            })
            .collect();
        let label = if b.alphabetical {
            "A to Z"
        } else {
            "Most used first"
        };
        let order = |id: &'static str, label: &'static str, alphabetical: bool| {
            MenuItem::new(id, label, move |s, _, c| {
                s.sites.directory.alphabetical = alphabetical;
                s.sites.directory.page = 1;
                s.load_tags(c);
            })
            .on(b.alphabetical == alphabetical)
        };
        let button = self.drop_word(cx, ORDER, label, self.layer_open(ORDER), |s, w, c| {
            s.toggle_layer(ORDER, w, c)
        });
        kinds.push(
            div()
                .ml_auto()
                .child(self.under(
                    cx,
                    button,
                    ORDER,
                    220.,
                    true,
                    vec![
                        order("tags-used", "Most used first", false),
                        order("tags-az", "A to Z", true),
                    ],
                ))
                .into_any_element(),
        );
        let columns = ((self.available - 2. * self.pad() + 40.) / 300.)
            .floor()
            .clamp(1., 4.) as usize;
        let lines = b.shown().len().div_ceil(columns);
        let waiting = b.task.is_some() && b.shown().is_empty();
        let body = if !b.error.is_empty() {
            self.message(
                cx,
                "The tags did not load",
                self.site_error(&b.error),
                None,
                vec![self.action(
                    cx,
                    "tags-retry",
                    ButtonKind::Primary,
                    Icon::Refresh,
                    "Try again",
                    |s, _, c| s.load_tags(c),
                )],
            )
        } else if lines == 0 {
            div()
                .flex_1()
                .pt(px(18.))
                .text_color(rgb(t.second))
                .child(self.tr(if waiting {
                    "Loading tags…"
                } else {
                    "No tag matches these letters."
                }))
                .into_any_element()
        } else {
            uniform_list(
                "all-tags",
                lines,
                cx.processor(move |s, range: Range<usize>, _, cx| {
                    range
                        .map(|line| {
                            div().flex().w_full().h(px(41.)).gap(px(40.)).children(
                                (0..columns).map(|lane| s.tag_line(line + lane * lines, cx)),
                            )
                        })
                        .collect::<Vec<_>>()
                }),
            )
            .track_scroll(&b.scroll)
            .flex_1()
            .min_h_0()
            .w_full()
            .into_any_element()
        };
        let (page, pages) = (b.page, b.pages);
        let paged = b.found.is_none() && b.error.is_empty();
        column()
            .size_full()
            .child(
                column()
                    .flex_1()
                    .min_h_0()
                    .px(px(self.pad()))
                    .child(query)
                    .child(word_row("Kind", kinds, t).flex_shrink_0().py(px(8.)))
                    .child(body),
            )
            .when(paged, |d| {
                d.child(
                    self.pager(
                        cx,
                        "tags-pager",
                        Pager {
                            previous: page > 1,
                            next: page < pages,
                            numbers: Some((page, pages)),
                            position: self
                                .tr("Page {n} of {total}")
                                .replace("{n}", &page.to_string())
                                .replace("{total}", &pages.to_string()),
                            ..Pager::default()
                        },
                        move |s, turn, _, c| {
                            let to = match turn {
                                Turn::First => 1,
                                Turn::Previous => page.saturating_sub(1),
                                Turn::Next => page + 1,
                                Turn::Last => pages,
                                Turn::Page(to) => to,
                                Turn::Jump => page,
                            };
                            if to != page && (1..=pages).contains(&to) {
                                s.sites.directory.page = to;
                                s.load_tags(c);
                            }
                        },
                    ),
                )
            })
            .into_any_element()
    }
}
