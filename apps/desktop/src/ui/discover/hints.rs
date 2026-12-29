use super::*;

const EX_KINDS: [(Option<&str>, &str); 9] = [
    (None, "All kinds"),
    (Some("artist"), "Artist"),
    (Some("group"), "Group"),
    (Some("parody"), "Series"),
    (Some("character"), "Character"),
    (Some("female"), "Female"),
    (Some("male"), "Male"),
    (Some("mixed"), "Mixed"),
    (Some("other"), "Other"),
];

const NH_KINDS: [(Option<&str>, &str); 8] = [
    (None, "All kinds"),
    (Some("tag"), "Tag"),
    (Some("artist"), "Artist"),
    (Some("group"), "Group"),
    (Some("parody"), "Series"),
    (Some("character"), "Character"),
    (Some("language"), "Language"),
    (Some("category"), "Kind"),
];

const STARTERS: [(&str, &str); 8] = [
    ("tag", "full color"),
    ("tag", "story arc"),
    ("tag", "webtoon"),
    ("female", "sole female"),
    ("tag", "uncensored"),
    ("language", "translated"),
    ("language", "english"),
    ("language", "japanese"),
];

const VOCABULARY: [(&str, &str); 20] = [
    ("tag", "full color"),
    ("tag", "story arc"),
    ("tag", "webtoon"),
    ("tag", "rough translation"),
    ("tag", "multi-work series"),
    ("female", "sole female"),
    ("male", "sole male"),
    ("tag", "uncensored"),
    ("tag", "anthology"),
    ("tag", "tankoubon"),
    ("tag", "oneshot"),
    ("language", "english"),
    ("language", "japanese"),
    ("language", "chinese"),
    ("language", "korean"),
    ("language", "spanish"),
    ("language", "translated"),
    ("language", "rewrite"),
    ("language", "textless narrative"),
    ("language", "text cleaned"),
];

#[derive(PartialEq)]
struct HintKey {
    tab: usize,
    query: Query,
    kind: Option<&'static str>,
    found: usize,
    serial: u64,
    books: usize,
    chinese: (bool, bool, bool),
}

pub(super) struct Hinted {
    key: HintKey,
    rows: Vec<(Tag, usize)>,
}

fn of_kind(tag: &Tag, kind: Option<&str>) -> bool {
    match kind {
        None => true,
        Some("other" | "tag") => matches!(tag.kind.as_str(), "other" | "tag"),
        Some(kind) => tag.kind == kind,
    }
}

fn split_hit(name: &str, typed: &str) -> (String, String, String) {
    let needle = typed
        .trim()
        .trim_start_matches(['+', '-'])
        .rsplit(':')
        .next()
        .unwrap_or_default()
        .trim_matches(['"', '$', ' '])
        .to_lowercase();
    match name.find(&needle).filter(|_| !needle.is_empty()) {
        Some(at) => (
            name[..at].to_owned(),
            name[at..at + needle.len()].to_owned(),
            name[at + needle.len()..].to_owned(),
        ),
        None => (name.to_owned(), String::new(), String::new()),
    }
}

impl Desk {
    pub(in crate::ui) fn init_vocabulary(&mut self) {
        self.vocabulary = VOCABULARY.map(|(kind, name)| Tag::new(kind, name)).to_vec();
    }

    fn hint_kinds(&self) -> &'static [(Option<&'static str>, &'static str)] {
        if self.place() == Place::Nhentai {
            &NH_KINDS
        } else {
            &EX_KINDS
        }
    }

    fn next_kind(&mut self, back: bool) {
        let kinds = self.hint_kinds();
        let at = kinds
            .iter()
            .position(|(kind, _)| *kind == self.hint_namespace)
            .unwrap_or(0);
        let step = if back { kinds.len() - 1 } else { 1 };
        self.hint_namespace = kinds[(at + step) % kinds.len()].0;
        self.hint = None;
    }

    pub(in crate::ui) fn request_hints(&mut self, cx: &mut Context<Self>) {
        let Some(site) = self.place().site() else {
            return;
        };
        let text = self.query.text.trim().to_owned();
        if self.private(site)
            || !self.query.public_terms()
            || self.input.read(cx).composing()
            || text.chars().count() < 2
            || text.len() > 120
            || text.contains(['/', '\\', '@'])
        {
            return;
        }
        let serial = self.search_pool.serial();
        let timer = cx.background_executor().timer(Duration::from_millis(210));
        cx.spawn(async move |this, c| {
            timer.await;
            let _ = this.update(c, |s, _| {
                if s.place().site() != Some(site)
                    || !s.hint_open
                    || s.search_pool.serial() != serial
                    || s.lock.locked()
                {
                    return;
                }
                let control = ReadControl::default();
                if let Some(old) = s.search_pool.suggestion.replace(control.clone()) {
                    old.cancel();
                }
                let _ = s.search_pool.hints.force_send(HintJob {
                    control,
                    serial,
                    site,
                    text,
                    locale: s.lib.locale.clone(),
                });
            });
        })
        .detach();
    }

    pub(in crate::ui) fn receive_hints(&mut self, serial: u64, site: Site, tags: Vec<Tag>) {
        if serial == self.search_pool.serial() && self.place().site() == Some(site) {
            self.suggestion_tags = tags.into_iter().map(|tag| (site, tag)).collect();
        }
    }

    fn suggestions(&self) -> Vec<(Tag, usize)> {
        let key = HintKey {
            tab: self.tab,
            query: self.query.clone(),
            kind: self.hint_namespace,
            found: self.suggestion_tags.len(),
            serial: self.search_pool.serial(),
            books: self.lib.entries.len(),
            chinese: (
                self.lib.chinese_tags,
                self.lib.chinese_first,
                self.translation_ready(),
            ),
        };
        if let Some(hinted) = self.sites.hinted.borrow().as_ref()
            && hinted.key == key
        {
            return hinted.rows.clone();
        }
        let tags = self.found_hints();
        let mut kept: HashMap<&Tag, usize> = tags.iter().map(|tag| (tag, 0)).collect();
        for tag in self.lib.entries.iter().flat_map(|g| &g.tags) {
            if let Some(count) = kept.get_mut(tag) {
                *count += 1;
            }
        }
        let rows: Vec<_> = tags.iter().map(|tag| (tag.clone(), kept[tag])).collect();
        self.sites.hinted.replace(Some(Hinted {
            key,
            rows: rows.clone(),
        }));
        rows
    }

    fn found_hints(&self) -> Vec<Tag> {
        let chosen = |tag: &Tag| self.query.chips.iter().any(|(chip, _)| chip == tag);
        let site = self.place().site();
        if self.query.text.trim().is_empty() {
            return STARTERS
                .iter()
                .map(|&(kind, name)| {
                    let plain = site == Some(Site::Nh) && kind == "female";
                    Tag::new(if plain { "tag" } else { kind }, name)
                })
                .filter(|tag| of_kind(tag, self.hint_namespace) && !chosen(tag))
                .collect();
        }
        let Some(site) = site else {
            let tags: Vec<_> = self
                .lib
                .entries
                .iter()
                .filter(|g| {
                    self.query.source.is_none_or(|only| only == g.site)
                        && !self.lib.blocking.gallery(g)
                })
                .flat_map(|g| g.tags.iter().cloned())
                .filter(|tag| of_kind(tag, self.hint_namespace))
                .take(16_384)
                .collect();
            return rank_suggestions(&tags, &self.query, 10);
        };
        if self.private(site) || !self.query.public_terms() {
            return vec![];
        }
        let query = Query {
            source: Some(site),
            ..self.query.clone()
        };
        let mut seen = HashSet::new();
        ranked_hints_scoped(
            &query,
            &self.suggestion_tags,
            &self.vocabulary,
            &self.translated_hints(),
            self.lib.chinese_first,
            self.hint_namespace,
        )
        .into_iter()
        .map(|(_, tag)| tag)
        .filter(|tag| seen.insert(tag.clone()))
        .collect()
    }

    fn choose_hint(&mut self, tag: Tag, exclude: bool, w: &mut Window, cx: &mut Context<Self>) {
        let exclude = exclude || self.query.text.trim_start().starts_with('-');
        let site = self.place().site();
        let mut query = self.query.clone();
        query.text.clear();
        match site {
            Some(site) if tag.kind == "language" && !exclude => {
                let filters = &mut self.catalog.list_mut(site).search.filters;
                match tag.name.as_str() {
                    "translated" => filters.language_status = LanguageStatus::Translated,
                    "rewrite" if site == Site::Ex => {
                        filters.language_status = LanguageStatus::Rewrite
                    }
                    name => filters.toggle_language(name),
                }
            }
            _ => query.add(tag, exclude),
        }
        self.restore_query(query, w, cx);
        if let Some(site) = site {
            self.submit(site);
        }
        self.input.focus_handle(cx).focus(w, cx);
    }

    pub(super) fn hint_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.input.read(cx).composing() {
            return false;
        }
        let shift = e.keystroke.modifiers.shift;
        let key = e.keystroke.key.as_str();
        match key {
            "backspace" if self.query.text.is_empty() && !self.query.chips.is_empty() => {
                self.query.chips.pop();
                self.query_changed();
                if let Some(site) = self.place().site() {
                    self.search_soon(site, cx);
                }
            }
            "tab" if self.hint_open => self.next_kind(shift),
            "up" | "down" => {
                let count = self.suggestions().len();
                if count == 0 {
                    return false;
                }
                self.hint_open = true;
                self.hint = frame::choose(self.hint, count, key);
            }
            "enter" => {
                let chosen = self
                    .hint
                    .filter(|_| self.hint_open)
                    .and_then(|index| self.suggestions().into_iter().nth(index));
                match (chosen, self.place().site()) {
                    (Some((tag, _)), _) => self.choose_hint(tag, shift, w, cx),
                    (None, Some(site)) => self.submit(site),
                    (None, None) => {
                        self.hint_open = false;
                        self.focus.focus(w, cx);
                    }
                }
            }
            _ => return false,
        }
        true
    }

    fn hint_row(&self, index: usize, tag: Tag, kept: usize, cx: &Context<Self>) -> AnyElement {
        let t = self.theme();
        let on = self.hint == Some(index);
        let narrow = self.narrow();
        let color = tag_color(&tag.kind, t);
        let name = self.tag_label(&tag);
        let (before, hit, after) = split_hit(&name, &self.query.text);
        let hint = match tag.hint_text() {
            Some(text) => self.tr(text).to_owned(),
            None if kept > 0 => self
                .tr("{n} in your library")
                .replace("{n}", &frame::grouped(kept)),
            None => String::new(),
        };
        let key = format!("{}-{}", tag.kind, tag.name);
        let act = |exclude: bool| {
            let (icon, verb, keys, ink, id) = if exclude {
                (Icon::Minus, "Exclude", "⇧↵", t.coral, "exclude")
            } else {
                (Icon::Plus, "Include", "↵", t.accent, "include")
            };
            let tag = tag.clone();
            let full = on && !narrow;
            self.text_trigger(
                cx,
                format!("{id}-{key}"),
                format!("{} {name}", self.tr(verb)),
                move |s, w, c| s.choose_hint(tag.clone(), exclude, w, c),
            )
            .tab_stop(false)
            .h(px(32.))
            .gap(px(7.))
            .text_color(rgb(if on { ink } else { t.third }))
            .hover(move |d| d.text_color(rgb(ink)))
            .child(icon.draw(16., if on { ink } else { t.third }))
            .when(full, |d| {
                d.child(self.tr(verb)).child(
                    div()
                        .text_size(px(12.))
                        .text_color(rgb(t.third))
                        .child(keys),
                )
            })
        };
        let picked = tag.clone();
        div()
            .id(format!("hint-{key}"))
            .role(Role::ListBoxOption)
            .aria_label(format!("{}, {name}", self.tr(tag.namespace_label())))
            .aria_selected(on)
            .flex()
            .items_center()
            .h(px(42.))
            .px(px(20.))
            .gap(px(12.))
            .cursor_pointer()
            .when(on, |d| d.bg(rgb(t.selected)).aria_active_descendant())
            .hover(move |d| d.bg(rgb(t.selected)))
            .on_click(cx.listener(move |s, e: &ClickEvent, w, c| {
                c.stop_propagation();
                s.choose_hint(picked.clone(), e.modifiers().shift, w, c);
                c.notify();
            }))
            .child(
                div()
                    .w(px(98.))
                    .flex_shrink_0()
                    .truncate()
                    .text_color(rgb(color))
                    .child(self.tr(tag.namespace_label())),
            )
            .child(
                div()
                    .flex()
                    .min_w_0()
                    .when(!narrow, |d| d.w(px(238.)).flex_shrink_0())
                    .when(narrow, |d| d.flex_1())
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_size(px(16.))
                    .child(before)
                    .child(div().font_weight(FontWeight::BOLD).child(hit))
                    .child(div().min_w_0().truncate().child(after)),
            )
            .when(!narrow, |d| {
                d.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(rgb(t.second))
                        .child(hint),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_shrink_0()
                    .justify_end()
                    .gap(px(20.))
                    .child(act(false))
                    .child(act(true)),
            )
            .into_any_element()
    }

    pub(in crate::ui) fn hint_panel(&self, top: f32, cx: &Context<Self>) -> Option<AnyElement> {
        let typing = self.focused.as_ref() == Some(&self.input.focus_handle(cx));
        if !self.hint_open || !typing || self.active.is_some() {
            return None;
        }
        let t = self.theme();
        let text = self.query.text.trim().to_owned();
        let site = self.place().site();
        let mut panel = column().pt(px(8.));
        if text.is_empty() && site.is_some() && !self.lib.discovery.hide_history {
            for (index, query) in self.recent_searches(site).into_iter().take(4).enumerate() {
                panel = panel.child(self.recent_row(format!("hint-recent-{index}"), query, cx));
            }
        }
        let tags = self.suggestions();
        let room = ((self.viewport.1 - 330.) / 42.).floor().clamp(3., 10.) as usize;
        let skip = self.hint.unwrap_or_default().saturating_sub(room - 1);
        if tags.is_empty() {
            panel = panel.child(
                div()
                    .h(px(42.))
                    .px(px(20.))
                    .flex()
                    .items_center()
                    .text_color(rgb(t.second))
                    .child(self.tr("No tag matches these letters.")),
            );
        }
        panel = panel.children(
            tags.into_iter()
                .enumerate()
                .skip(skip)
                .take(room)
                .map(|(index, (tag, kept))| self.hint_row(index, tag, kept, cx)),
        );
        let kind = self
            .hint_kinds()
            .iter()
            .find(|(kind, _)| *kind == self.hint_namespace)
            .map_or("All kinds", |(_, label)| *label);
        let included = self.query.chips.iter().filter(|(_, out)| !out).count()
            + text
                .split_whitespace()
                .filter(|word| !word.starts_with('-'))
                .count()
            + site.map_or(0, |site| {
                self.search_of(site).filters.effective_languages().len()
            });
        let footer = div()
            .flex()
            .items_center()
            .h(px(46.))
            .mt(px(6.))
            .px(px(20.))
            .gap(px(28.))
            .border_t_1()
            .border_color(rgb(t.rule))
            .text_color(rgb(t.second))
            .when_some(site.filter(|_| !text.is_empty()), |d, site| {
                let label = self
                    .tr("Search titles for “{text}”")
                    .replace("{text}", &text);
                d.child(
                    self.text_trigger(cx, "hint-search", label.clone(), move |s, _, _| {
                        s.submit(site)
                    })
                    .tab_stop(false)
                    .min_w_0()
                    .hover(move |d| d.text_color(rgb(t.ink)))
                    .child(div().min_w_0().truncate().child(label)),
                )
            })
            .child(
                self.text_trigger(cx, "hint-kind", "Kind of tag", |s, _, _| s.next_kind(false))
                    .tab_stop(false)
                    .gap(px(6.))
                    .hover(move |d| d.text_color(rgb(t.ink)))
                    .child(self.tr(kind))
                    .child(key_hint("Tab", t)),
            )
            .when(site == Some(Site::Ex) && included > 5, |d| {
                d.child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_color(rgb(t.amber))
                        .child(self.tr("ExHentai looks for at most 5 words at once.")),
                )
            })
            .child(
                div()
                    .ml_auto()
                    .flex_shrink_0()
                    .text_color(rgb(t.third))
                    .child(self.tr("↑ ↓ choose, Esc closes")),
            );
        let pad = self.pad();
        let panel = self
            .popover(Some(self.available - 2. * pad), panel.child(footer))
            .id("hints")
            .role(Role::ListBox)
            .aria_label(self.tr("Suggestions"))
            .absolute()
            .top(px(top))
            .left(px(pad));
        Some(deferred(panel).into_any_element())
    }
}
