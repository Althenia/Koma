use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Site {
    Eh,
    Ex,
    Nh,
}

impl Site {
    pub const ALL: [Site; 3] = [Site::Eh, Site::Ex, Site::Nh];

    pub fn host(self) -> &'static str {
        match self {
            Self::Eh => "e-hentai.org",
            Self::Ex => "exhentai.org",
            Self::Nh => "nhentai.net",
        }
    }
}

fn normalize_term(s: &str) -> String {
    s.to_lowercase()
        .replace(['-', '_'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn aliases_for(canonical: &str) -> &'static [&'static str] {
    match canonical {
        "full color" => &[
            "colour",
            "full colour",
            "color",
            "colored",
            "coloured",
            "fullcolor",
            "colourized",
        ],
        "japanese" => &["jp", "jpn", "ja"],
        "english" => &["en", "eng"],
        "chinese" => &["zh", "cn"],
        "spanish" => &["es"],
        "webtoon" => &["web toon"],
        "story arc" => &["storyline"],
        "multi work series" => &["multi-work series", "multiwork"],
        "rough translation" => &["rough tl", "mtl"],
        _ => &[],
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tag {
    pub kind: String,
    pub name: String,
}

impl Tag {
    pub fn new(kind: &str, name: &str) -> Self {
        Self {
            kind: if kind == "other" { "tag" } else { kind }.into(),
            name: name.trim().to_lowercase(),
        }
    }

    pub fn rank(&self, text: &str) -> Option<u8> {
        let needle = normalize_term(text);
        if needle.is_empty() {
            return Some(2);
        }
        let canonical = normalize_term(&self.name);
        let mut best: Option<u8> = None;
        for candidate in
            std::iter::once(canonical.as_str()).chain(aliases_for(&canonical).iter().copied())
        {
            let score = if candidate == needle {
                0
            } else if candidate.starts_with(&needle) {
                1
            } else if candidate.contains(&needle) {
                2
            } else {
                continue;
            };
            best = Some(best.map_or(score, |prev| prev.min(score)));
        }
        best
    }

    pub fn matches(&self, text: &str) -> bool {
        self.rank(text).is_some()
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Query {
    pub text: String,
    pub chips: Vec<(Tag, bool)>,
    pub source: Option<Site>,
}

impl Query {
    pub fn add(&mut self, t: Tag, exclude: bool) {
        self.chips.retain(|(x, _)| x != &t);
        self.chips.push((t, exclude))
    }

    pub fn is_empty(&self) -> bool {
        self.text.trim().is_empty() && self.chips.is_empty()
    }

    pub fn label(&self) -> String {
        let mut parts = Vec::new();
        let trimmed = self.text.trim();
        if !trimmed.is_empty() {
            parts.push(trimmed.to_owned());
        }
        for (tag, exclude) in &self.chips {
            let prefix = if *exclude { "−" } else { "+" };
            parts.push(format!("{prefix}{}", tag.name));
        }
        if parts.is_empty() {
            parts.push("All".into());
        }
        parts.push(self.source.map_or("All sources", Site::host).into());
        parts.join(" · ")
    }

    pub fn compile(&self, site: Site) -> String {
        let mut parts = vec![self.text.trim().to_owned()];
        for (tag, exclude) in &self.chips {
            let sign = if *exclude { "-" } else { "" };
            let kind = if site != Site::Nh
                && tag.kind == "tag"
                && matches!(
                    tag.name.as_str(),
                    "full color"
                        | "story arc"
                        | "webtoon"
                        | "rough translation"
                        | "multi-work series"
                ) {
                "other"
            } else {
                &tag.kind
            };
            let mut name = tag.name.replace(['"', '\\'], "");
            if site != Site::Nh {
                name.push('$')
            }
            if name.contains(' ') {
                name = format!("\"{name}\"")
            }
            parts.push(format!("{sign}{kind}:{name}"));
        }
        parts.join(" ").trim().to_owned()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SortOrder {
    #[default]
    Recent,
    TitleAsc,
    PagesDesc,
}

impl SortOrder {
    pub fn next(self) -> Self {
        match self {
            Self::Recent => Self::TitleAsc,
            Self::TitleAsc => Self::PagesDesc,
            Self::PagesDesc => Self::Recent,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Recent => "Sort · Recent",
            Self::TitleAsc => "Sort · A–Z",
            Self::PagesDesc => "Sort · Most pages",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LibraryView {
    Home,
    Library,
    History,
    Favorites,
    Later,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReaderFit {
    #[default]
    Contain,
    Width,
}

impl ReaderFit {
    pub fn toggle(self) -> Self {
        match self {
            Self::Contain => Self::Width,
            Self::Width => Self::Contain,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Contain => "Fit · Page",
            Self::Width => "Fit · Width",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Gallery {
    pub site: Site,
    pub url: String,
    pub title: String,
    pub cover: String,
    pub pages: usize,
    pub tags: Vec<Tag>,
}

impl Gallery {
    pub fn artist(&self) -> Option<&str> {
        self.tags
            .iter()
            .find(|t| t.kind == "artist")
            .map(|t| t.name.as_str())
    }

    pub fn language(&self) -> Option<&str> {
        self.tags
            .iter()
            .find(|t| t.kind == "language")
            .map(|t| t.name.as_str())
    }

    pub fn matches_query(&self, query: &Query) -> bool {
        if let Some(site) = query.source
            && self.site != site
        {
            return false;
        }
        let needle = normalize_term(&query.text);
        if !needle.is_empty() {
            let title_match = normalize_term(&self.title).contains(&needle);
            let tag_match = self.tags.iter().any(|t| t.matches(&needle));
            if !title_match && !tag_match {
                return false;
            }
        }
        for (chip, exclude) in &query.chips {
            let has = self.tags.iter().any(|t| t == chip);
            if *exclude == has {
                return false;
            }
        }
        true
    }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Library {
    pub entries: Vec<Gallery>,
    pub favorites: Vec<String>,
    pub later: Vec<String>,
    pub history: Vec<String>,
    pub progress: HashMap<String, usize>,
    pub searches: Vec<Query>,
    pub dark: bool,
    pub png: bool,
    pub rtl: bool,
    pub spread: bool,
    pub list: bool,
    pub fit: ReaderFit,
    pub sort: SortOrder,
}

impl Library {
    pub fn keep(&mut self, g: &Gallery) {
        if !self.entries.iter().any(|e| e.url == g.url) {
            self.entries.push(g.clone())
        }
    }

    pub fn read(&mut self, g: &Gallery, p: usize) {
        self.keep(g);
        self.history.retain(|x| *x != g.url);
        self.history.insert(0, g.url.clone());
        self.progress.insert(g.url.clone(), p);
    }

    pub fn remove(&mut self, url: &str) {
        self.entries.retain(|e| e.url != url);
        self.favorites.retain(|x| x != url);
        self.later.retain(|x| x != url);
        self.history.retain(|x| x != url);
        self.progress.remove(url);
    }

    pub fn filtered(&self, view: LibraryView, query: &Query, sort: SortOrder) -> Vec<&Gallery> {
        let mut items: Vec<&Gallery> = match view {
            LibraryView::History => self
                .history
                .iter()
                .filter_map(|url| self.entries.iter().find(|g| g.url == *url))
                .collect(),
            LibraryView::Home => self.entries.iter().rev().collect(),
            LibraryView::Library => self.entries.iter().collect(),
            LibraryView::Favorites => self
                .entries
                .iter()
                .filter(|g| self.favorites.contains(&g.url))
                .collect(),
            LibraryView::Later => self
                .entries
                .iter()
                .filter(|g| self.later.contains(&g.url))
                .collect(),
        };
        items.retain(|g| g.matches_query(query));
        match sort {
            SortOrder::Recent => {}
            SortOrder::TitleAsc => items.sort_by_key(|g| g.title.to_lowercase()),
            SortOrder::PagesDesc => {
                items.sort_by(|a, b| b.pages.cmp(&a.pages).then_with(|| a.title.cmp(&b.title)))
            }
        }
        items
    }
}

pub fn toggle(list: &mut Vec<String>, url: String) {
    if list.contains(&url) {
        list.retain(|x| *x != url)
    } else {
        list.push(url)
    }
}

pub fn rank_suggestions(tags: &[Tag], query: &Query, limit: usize) -> Vec<Tag> {
    let mut scored: Vec<(u8, bool, &Tag)> = tags
        .iter()
        .filter(|t| !query.chips.iter().any(|(a, _)| a == *t))
        .filter_map(|t| {
            t.rank(&query.text)
                .map(|score| (score, t.name != "full color", t))
        })
        .collect();
    scored.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| a.1.cmp(&b.1))
            .then_with(|| a.2.name.cmp(&b.2.name))
    });
    scored
        .into_iter()
        .take(limit)
        .map(|(_, _, t)| t.clone())
        .collect()
}

pub fn interleave_results(by_site: &[(Site, Vec<Gallery>)]) -> Vec<Gallery> {
    let max_len = by_site.iter().map(|(_, v)| v.len()).max().unwrap_or(0);
    let mut merged = Vec::new();
    for k in 0..max_len {
        for (_, rows) in by_site {
            if let Some(g) = rows.get(k) {
                merged.push(g.clone());
            }
        }
    }
    merged
}

pub fn step_page(current: usize, total: usize, delta: isize, spread: bool, rtl: bool) -> usize {
    if total == 0 {
        return 0;
    }
    let step = if spread { 2 } else { 1 };
    let dir = if rtl { -1 } else { 1 };
    (current as isize + delta * step * dir).clamp(1, total as isize) as usize
}

pub fn spread_pages(current: usize, total: usize, spread: bool) -> Vec<usize> {
    if total == 0 || current == 0 {
        return Vec::new();
    }
    let first = current.clamp(1, total);
    if spread && first < total {
        vec![first, first + 1]
    } else {
        vec![first]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn translations() {
        let mut q = Query::default();
        let t = Tag::new("other", "Full Color");
        assert!(t.matches("full-colour"));
        q.add(t, false);
        let j = Tag::new("language", "japanese");
        q.add(j.clone(), false);
        q.add(j, true);
        assert_eq!(
            q.compile(Site::Ex),
            r#"other:"full color$" -language:japanese$"#
        );
        assert_eq!(
            q.compile(Site::Nh),
            r#"tag:"full color" -language:japanese"#
        );
        let mut mw = Query::default();
        mw.add(Tag::new("tag", "multi-work series"), false);
        assert_eq!(mw.compile(Site::Eh), r#"other:"multi-work series$""#);
        assert_eq!(mw.compile(Site::Nh), r#"tag:"multi-work series""#);
    }

    #[test]
    fn no_duplicates() {
        let mut v = vec![];
        for _ in 0..2 {
            toggle(&mut v, "id".into())
        }
        assert!(v.is_empty())
    }

    #[test]
    fn suggestion_ranking_and_aliases() {
        let tags = vec![
            Tag::new("tag", "story arc"),
            Tag::new("tag", "full color"),
            Tag::new("language", "japanese"),
            Tag::new("language", "english"),
            Tag::new("tag", "colorful"),
        ];
        let mut q = Query {
            text: "colour".into(),
            ..Default::default()
        };
        let ranked = rank_suggestions(&tags, &q, 6);
        assert_eq!(ranked[0].name, "full color");
        q.add(Tag::new("tag", "full color"), false);
        let ranked_after = rank_suggestions(&tags, &q, 6);
        assert!(!ranked_after.iter().any(|t| t.name == "full color"));
        q.text = "storyline".into();
        assert_eq!(rank_suggestions(&tags, &q, 6)[0].name, "story arc");
    }

    #[test]
    fn saved_search_labels_and_local_filtering() {
        let mut lib = Library::default();
        let g1 = Gallery {
            site: Site::Eh,
            url: "https://e-hentai.org/g/1/a/".into(),
            title: "Blue Hours".into(),
            cover: String::new(),
            pages: 24,
            tags: vec![
                Tag::new("tag", "full color"),
                Tag::new("language", "english"),
                Tag::new("artist", "mio arai"),
            ],
        };
        let g2 = Gallery {
            site: Site::Nh,
            url: "https://nhentai.net/g/2/".into(),
            title: "After Rain".into(),
            cover: String::new(),
            pages: 10,
            tags: vec![Tag::new("language", "japanese")],
        };
        lib.keep(&g1);
        lib.keep(&g2);
        lib.favorites.push(g1.url.clone());

        let mut q = Query {
            source: Some(Site::Eh),
            ..Default::default()
        };
        q.add(Tag::new("tag", "full color"), false);
        q.add(Tag::new("language", "japanese"), true);
        assert_eq!(q.label(), "+full color · −japanese · e-hentai.org");

        let found = lib.filtered(LibraryView::Library, &q, SortOrder::TitleAsc);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].title, "Blue Hours");
        assert_eq!(found[0].artist(), Some("mio arai"));
        assert_eq!(found[0].language(), Some("english"));

        let by_pages = lib.filtered(
            LibraryView::Library,
            &Query::default(),
            SortOrder::PagesDesc,
        );
        assert_eq!(by_pages[0].pages, 24);
        assert_eq!(by_pages[1].pages, 10);

        lib.remove(&g1.url);
        assert!(lib.favorites.is_empty());
        assert_eq!(lib.entries.len(), 1);
    }

    #[test]
    fn interleaving_and_reader_stepping() {
        let mk = |site, id| Gallery {
            site,
            url: format!("https://{}/g/{id}/", site.host()),
            title: format!("G{id}"),
            cover: String::new(),
            pages: 5,
            tags: vec![],
        };
        let merged = interleave_results(&[
            (Site::Eh, vec![mk(Site::Eh, 1), mk(Site::Eh, 2)]),
            (Site::Nh, vec![mk(Site::Nh, 3)]),
        ]);
        assert_eq!(
            merged.iter().map(|g| g.title.as_str()).collect::<Vec<_>>(),
            vec!["G1", "G3", "G2"]
        );
        assert_eq!(step_page(1, 5, 1, true, false), 3);
        assert_eq!(step_page(4, 5, 1, true, false), 5);
        assert_eq!(step_page(5, 5, 1, true, true), 3);
        assert_eq!(spread_pages(5, 5, true), vec![5]);
        assert_eq!(spread_pages(3, 5, true), vec![3, 4]);
    }
}
