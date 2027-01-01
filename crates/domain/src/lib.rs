use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

pub mod advanced;
mod connection;
mod covers;
mod details;
mod exhentai;
mod folders;
mod imports;
mod shelves;
pub use covers::*;
pub use details::*;
pub use exhentai::*;
pub use folders::*;
pub use imports::*;
pub use shelves::*;
pub mod maintenance;
mod reader;
mod records;
mod transfers;
pub use advanced::*;
pub use connection::*;
pub use reader::*;
pub use records::*;
pub use transfers::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Site {
    Ex,
    Nh,
    Local,
}

impl Site {
    pub const ALL: [Site; 2] = [Site::Ex, Site::Nh];

    pub fn name(self) -> &'static str {
        match self {
            Self::Ex => "ExHentai",
            Self::Nh => "nhentai",
            Self::Local => "Local",
        }
    }

    pub fn host(self) -> &'static str {
        match self {
            Self::Ex => "exhentai.org",
            Self::Nh => "nhentai.net",
            Self::Local => "Local",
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
        "korean" => &["kr", "ko"],
        "spanish" => &["es"],
        "textless narrative" => &["speechless", "textless", "no text"],
        "webtoon" => &["web toon"],
        "story arc" => &["storyline"],
        "multi work series" => &["multi-work series", "multiwork"],
        "rough translation" => &["rough tl", "mtl"],
        _ => &[],
    }
}

#[derive(Clone, Debug, Hash, PartialEq, Eq, Serialize, Deserialize)]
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

    pub fn namespace_rank(&self) -> u8 {
        match self.kind.as_str() {
            "language" => 0,
            "category" => 1,
            "parody" => 2,
            "character" => 3,
            "group" => 4,
            "artist" => 5,
            "female" => 6,
            "male" => 7,
            "mixed" => 8,
            "cosplayer" => 9,
            "location" => 10,
            "reclass" => 11,
            "uploader" => 12,
            "tag" | "other" => 13,
            "temp" => 14,
            _ => 15,
        }
    }

    pub fn namespace_label(&self) -> &'static str {
        match self.kind.as_str() {
            "language" => "Language",
            "category" => "Category",
            "parody" => "Parody",
            "character" => "Character",
            "group" => "Group",
            "artist" => "Artist",
            "female" => "Female",
            "male" => "Male",
            "mixed" => "Mixed",
            "cosplayer" => "Cosplayer",
            "location" => "Location",
            "reclass" => "Reclass",
            "uploader" => "Uploader",
            "other" => "Other",
            "temp" => "Temp",
            _ => "Tag",
        }
    }

    pub fn hint_text(&self) -> Option<&'static str> {
        match self.name.as_str() {
            "full color" => Some("Every page is colored rather than black-and-white."),
            "story arc" => Some("Multi-chapter narrative told across a single release."),
            "webtoon" => Some("Vertical long-strip comic formatted for scrolling."),
            "rough translation" => Some("Unpolished or machine-assisted translation."),
            "multi-work series" => Some("Part of a numbered or ongoing series of releases."),
            "sole female" => Some("Features a single female character in the main focus."),
            "sole male" => Some("Features a single male character in the main focus."),
            "uncensored" => Some("Published without mosaic or bar censorship."),
            "translated" => Some("Third-party translation from another original language."),
            "rewrite" => Some("Dialogue was replaced or invented rather than translated."),
            "textless narrative" => {
                Some("Story comic with no dialogue text (formerly speechless).")
            }
            "speechless" => Some("Story comic with no dialogue text."),
            "text cleaned" => Some("Original text has been erased from the artwork."),
            "english" => Some("Dialogue and text are in English."),
            "japanese" => Some("Dialogue and text are in Japanese."),
            "chinese" => Some("Dialogue and text are in Chinese."),
            "korean" => Some("Dialogue and text are in Korean."),
            "spanish" => Some("Dialogue and text are in Spanish."),
            "anthology" => Some("Collection of works by multiple artists in one volume."),
            "tankoubon" => Some("Commercial standalone paperback volume."),
            "oneshot" => Some("Single standalone chapter not part of an ongoing series."),
            "mosaic censorship" => Some("Areas are obscured with pixel mosaic censorship."),
            "full censorship" => Some("Areas are fully obscured with solid bars or whiteout."),
            _ => None,
        }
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
    Opened,
    TitleAsc,
    PagesDesc,
}

impl SortOrder {
    pub const ALL: [Self; 4] = [Self::Opened, Self::Recent, Self::TitleAsc, Self::PagesDesc];

    pub fn label(self) -> &'static str {
        match self {
            Self::Recent => "Newest first",
            Self::Opened => "Last opened",
            Self::TitleAsc => "A to Z",
            Self::PagesDesc => "Most pages",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LibraryView {
    Reading,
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

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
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

    pub fn effective_language(&self) -> Option<&str> {
        let mut textless = false;
        let mut text_cleaned = false;
        for tag in self.tags.iter().filter(|t| t.kind == "language") {
            match tag.name.as_str() {
                "translated" | "rewrite" => continue,
                "speechless" | "textless narrative" => textless = true,
                "text cleaned" => text_cleaned = true,
                other if !other.is_empty() => return Some(other),
                _ => {}
            }
        }
        if textless {
            Some("textless narrative")
        } else if text_cleaned {
            Some("text cleaned")
        } else if self.site == Site::Ex {
            Some("japanese")
        } else {
            None
        }
    }

    pub fn language_code(&self) -> &'static str {
        self.effective_language().map_or("", language_code)
    }

    pub fn is_translated(&self) -> bool {
        self.tags
            .iter()
            .any(|t| t.kind == "language" && t.name == "translated")
    }

    pub fn has_status(&self, status: LanguageStatus) -> bool {
        let is_rewrite = self
            .tags
            .iter()
            .any(|t| t.kind == "language" && t.name == "rewrite");
        match status {
            LanguageStatus::Any => true,
            LanguageStatus::Translated => self.is_translated(),
            LanguageStatus::Rewrite => is_rewrite,
            LanguageStatus::Original => !self.is_translated() && !is_rewrite,
        }
    }

    pub fn languages(&self) -> Vec<String> {
        let mut languages: Vec<String> = Vec::new();
        for language in self
            .tags
            .iter()
            .filter(|t| {
                t.kind == "language" && !matches!(t.name.as_str(), "translated" | "rewrite")
            })
            .map(|t| t.name.as_str())
            .chain(self.effective_language())
            .map(normalize_language)
        {
            if !language.is_empty() && !languages.contains(&language) {
                languages.push(language);
            }
        }
        languages
    }

    pub fn matches_languages(&self, languages: &[String], status: LanguageStatus) -> bool {
        if !self.has_status(status) {
            return false;
        }
        let requested: Vec<String> = languages
            .iter()
            .map(|l| normalize_language(l))
            .filter(|l| !l.is_empty())
            .collect();
        if requested.is_empty() {
            return true;
        }
        let own = self.languages();
        requested.iter().any(|language| own.contains(language))
    }

    pub fn curated_tags(&self, limit: usize) -> (Vec<&Tag>, usize) {
        let mut eligible: Vec<&Tag> = self
            .tags
            .iter()
            .filter(|t| {
                !matches!(t.kind.as_str(), "language" | "category" | "uploader")
                    && !(t.kind == "parody" && t.name == "original")
            })
            .collect();
        eligible.sort_by_key(|t| match t.kind.as_str() {
            "parody" => 0u8,
            "artist" | "group" => 1,
            "female" | "male" | "mixed" => 2,
            "other" | "tag" => 3,
            "character" => 4,
            _ => 5,
        });
        let total = eligible.len();
        eligible.truncate(limit);
        let hidden = total.saturating_sub(eligible.len());
        (eligible, hidden)
    }

    fn matches_text(&self, text: &str) -> bool {
        let needle = normalize_term(text);
        if needle.is_empty() {
            return true;
        }
        let title = normalize_term(&self.title);
        needle
            .split_whitespace()
            .all(|word| title.contains(word) || self.tags.iter().any(|tag| tag.matches(word)))
    }

    pub fn matches_query(&self, query: &Query) -> bool {
        if let Some(site) = query.source
            && self.site != site
        {
            return false;
        }
        if !self.matches_text(&query.text) {
            return false;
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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Layout {
    #[default]
    #[serde(rename = "Grid")]
    Gallery,
    #[serde(rename = "Gallery")]
    Covers,
    Waterfall,
    #[serde(rename = "Flat")]
    List,
    #[serde(rename = "List")]
    Detailed,
}

impl Layout {
    pub const ALL: [Self; 5] = [
        Self::Gallery,
        Self::Covers,
        Self::Waterfall,
        Self::List,
        Self::Detailed,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Gallery => "Gallery",
            Self::Covers => "Covers only",
            Self::Waterfall => "Waterfall",
            Self::List => "List",
            Self::Detailed => "Detailed list",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Self::Gallery => "Covers with title and tags",
            Self::Covers => "As many covers as fit",
            Self::Waterfall => "Covers in their own shape",
            Self::List => "One line per book",
            Self::Detailed => "Cover, all tags and progress",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Density {
    Small,
    #[default]
    Medium,
    Large,
}

impl Density {
    pub fn next(self) -> Self {
        match self {
            Self::Small => Self::Medium,
            Self::Medium => Self::Large,
            Self::Large => Self::Small,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Small => "Small",
            Self::Medium => "Medium",
            Self::Large => "Large",
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Library {
    pub show_dawn: bool,
    pub show_encounters: bool,
    pub reminder_minutes: Option<u16>,
    pub last_dawn: u64,
    pub last_notice_check: u64,
    pub last_encounter: u64,
    pub locale: String,
    pub maintenance: maintenance::Preferences,
    pub shelf_options: ShelfOptions,
    pub display_uuid: String,
    pub window_position: Option<(i32, i32)>,
    pub fullscreen: bool,
    pub confirm_exit: bool,
    pub edge_swipe: bool,
    pub manual_theme: bool,
    pub dark_accent: Option<u32>,
    pub light_accent: Option<u32>,
    pub whole_covers: bool,
    pub no_images: bool,
    pub show_sensitive: bool,
    pub details: DetailOptions,
    pub discovery: DiscoveryPreferences,
    pub connection: ConnectionOptions,
    pub blocking: Blocking,
    pub sync_folder: String,
    pub quick_searches: Vec<QuickSearch>,
    pub chinese_tags: bool,
    pub chinese_first: bool,
    pub schema: u32,
    pub collapsed: bool,
    pub directory: String,
    pub scan_roots: Vec<String>,
    pub looked: HashMap<String, Looked>,
    pub covers: HashMap<String, CoverChoice>,
    pub local_books: HashMap<String, LocalBook>,
    pub imports: Vec<ImportJob>,
    pub picture_limit: u64,
    pub nh_server: Option<String>,
    pub announced_update: Option<String>,
    pub image_directory: String,
    pub reader: ReaderOptions,
    pub transfers: Vec<TransferRecord>,
    pub transfer_options: TransferOptions,
    pub search_history: Vec<Query>,
    pub layout: Layout,
    pub layouts: HashMap<usize, Layout>,
    pub density: Density,
    pub card_tags: CardTags,
    pub right_cover: bool,
    pub hide_titles: bool,
    pub hide_covers: bool,
    pub simple_home: bool,
    pub startup: usize,
    pub tab_order: Vec<usize>,
    pub window_size: Option<(u32, u32)>,
    pub maximized: bool,
    pub reduced_motion: bool,
    pub privacy: bool,
    pub clipboard: bool,
    pub entries: Vec<Gallery>,
    pub favorites: Vec<String>,
    pub later: Vec<String>,
    pub own_folders: Vec<OwnFolder>,
    pub history: Vec<String>,
    pub progress: HashMap<String, usize>,
    /// Explicit page marks are independent of the last page read.
    pub bookmarks: HashMap<String, Vec<usize>>,
    pub opened: HashMap<String, i64>,
    pub searches: Vec<Query>,
    pub dark: bool,
    pub png: bool,
    pub rtl: bool,
    pub spread: SpreadChoice,
    pub fit: ReaderFit,
    pub sort: SortOrder,
}

impl Default for Library {
    fn default() -> Self {
        Self {
            show_dawn: false,
            show_encounters: false,
            reminder_minutes: None,
            last_dawn: 0,
            last_notice_check: 0,
            last_encounter: 0,
            locale: String::new(),
            maintenance: maintenance::Preferences::default(),
            shelf_options: ShelfOptions::default(),
            display_uuid: String::new(),
            window_position: None,
            fullscreen: false,
            confirm_exit: false,
            edge_swipe: false,
            manual_theme: false,
            dark_accent: None,
            light_accent: None,
            whole_covers: false,
            no_images: false,
            show_sensitive: false,
            details: DetailOptions::default(),
            discovery: DiscoveryPreferences::default(),
            connection: ConnectionOptions::default(),
            blocking: Blocking::default(),
            sync_folder: String::new(),
            quick_searches: Vec::new(),
            chinese_tags: false,
            chinese_first: false,
            schema: LIBRARY_SCHEMA,
            collapsed: false,
            directory: String::new(),
            scan_roots: Vec::new(),
            looked: HashMap::new(),
            covers: HashMap::new(),
            local_books: HashMap::new(),
            imports: Vec::new(),
            picture_limit: 2_000_000_000,
            nh_server: None,
            announced_update: None,
            image_directory: String::new(),
            reader: ReaderOptions::default(),
            transfers: Vec::new(),
            transfer_options: TransferOptions::default(),
            search_history: Vec::new(),
            layout: Layout::default(),
            layouts: HashMap::new(),
            density: Density::default(),
            card_tags: CardTags::default(),
            right_cover: false,
            hide_titles: false,
            hide_covers: false,
            simple_home: false,
            startup: 0,
            tab_order: Vec::new(),
            window_size: None,
            maximized: false,
            reduced_motion: false,
            privacy: false,
            clipboard: false,
            entries: Vec::new(),
            favorites: Vec::new(),
            later: Vec::new(),
            own_folders: Vec::new(),
            history: Vec::new(),
            progress: HashMap::new(),
            bookmarks: HashMap::new(),
            opened: HashMap::new(),
            searches: Vec::new(),
            dark: false,
            png: false,
            rtl: false,
            spread: SpreadChoice::Auto,
            fit: ReaderFit::default(),
            sort: SortOrder::Opened,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ImageAccess {
    Hidden,
    Warn,
    Open,
}

impl Library {
    pub fn image_access(&self, book: &Gallery, page: usize, revealed: bool) -> ImageAccess {
        if self.no_images || (page == 0 && self.hide_covers) {
            return ImageAccess::Hidden;
        }
        if !revealed
            && !self.show_sensitive
            && book.tags.iter().any(|t| {
                matches!(
                    t.kind.as_str(),
                    "other" | "misc" | "tag" | "female" | "male" | "mixed" | "grouped" | ""
                ) && matches!(
                    t.name.as_str(),
                    "gore"
                        | "guro"
                        | "r18g"
                        | "r-18g"
                        | "snuff"
                        | "dissection"
                        | "dismemberment"
                        | "torture"
                        | "graphic violence"
                )
            })
        {
            return ImageAccess::Warn;
        }
        ImageAccess::Open
    }
    pub fn keep(&mut self, g: &Gallery) {
        if !self.entries.iter().any(|e| e.url == g.url) {
            self.entries.push(g.clone())
        }
    }

    pub fn read(&mut self, g: &Gallery, p: usize) {
        if g.pages == 0 {
            return;
        }
        let p = p.clamp(1, g.pages);
        self.keep(g);
        self.history.retain(|x| *x != g.url);
        self.history.insert(0, g.url.clone());
        self.progress.insert(g.url.clone(), p);
        self.opened.insert(g.url.clone(), now());
    }

    pub fn toggle_bookmark(&mut self, g: &Gallery, page: usize) {
        if !(1..=g.pages).contains(&page) {
            return;
        }
        self.keep(g);
        let pages = self.bookmarks.entry(g.url.clone()).or_default();
        if pages.contains(&page) {
            pages.retain(|&n| n != page);
            if pages.is_empty() {
                self.bookmarks.remove(&g.url);
            }
        } else {
            pages.push(page);
            pages.sort_unstable();
        }
    }

    fn move_marks(&mut self, old: &str, new: &str, limit: usize) {
        if let Some(marks) = self.bookmarks.remove(old) {
            let pages = self.bookmarks.entry(new.to_owned()).or_default();
            pages.extend(marks);
            pages.retain(|n| (1..=limit).contains(n));
            pages.sort_unstable();
            pages.dedup();
            if pages.is_empty() {
                self.bookmarks.remove(new);
            }
        }
    }

    pub fn record_query(&mut self, query: &Query) {
        if query.is_empty() {
            return;
        }
        self.search_history.retain(|q| q != query);
        self.search_history.insert(0, query.clone());
        self.search_history.truncate(50);
    }

    pub fn view_mode(&self, tab: usize) -> Layout {
        self.layouts.get(&tab).copied().unwrap_or(self.layout)
    }

    pub fn remove(&mut self, url: &str) {
        self.entries.retain(|e| e.url != url);
        self.favorites.retain(|x| x != url);
        self.later.retain(|x| x != url);
        self.unfile_book(url);
        self.history.retain(|x| x != url);
        self.progress.remove(url);
        self.bookmarks.remove(url);
        self.opened.remove(url);
        self.covers.remove(url);
        self.local_books.remove(url);
    }

    pub fn filtered(&self, view: LibraryView, query: &Query, sort: SortOrder) -> Vec<&Gallery> {
        let mut items: Vec<&Gallery> = match view {
            LibraryView::Library => self.entries.iter().rev().collect(),
            other => {
                let by_url: HashMap<_, _> =
                    self.entries.iter().map(|g| (g.url.as_str(), g)).collect();
                let resolve = |url: &String| by_url.get(url.as_str()).copied();
                match other {
                    LibraryView::Favorites => {
                        self.favorites.iter().rev().filter_map(resolve).collect()
                    }
                    LibraryView::Later => self.later.iter().rev().filter_map(resolve).collect(),
                    LibraryView::Reading => {
                        let mut seen = HashSet::new();
                        self.history
                            .iter()
                            .filter(|url| seen.insert(url.as_str()))
                            .enumerate()
                            .filter_map(|(at, url)| resolve(url).map(|g| (at, g)))
                            .filter(|(at, g)| self.is_reading(g, *at == 0))
                            .map(|(_, g)| g)
                            .collect()
                    }
                    _ => self.history.iter().filter_map(resolve).collect(),
                }
            }
        };
        items.retain(|g| !self.blocking.gallery(g) && g.matches_query(query));
        match sort {
            SortOrder::Recent => {}
            SortOrder::Opened => {
                let ranks: HashMap<_, _> = self
                    .history
                    .iter()
                    .enumerate()
                    .rev()
                    .map(|(rank, url)| (url.as_str(), rank))
                    .collect();
                items.sort_by_key(|g| ranks.get(g.url.as_str()).copied().unwrap_or(usize::MAX));
            }
            SortOrder::TitleAsc => items.sort_by_cached_key(|g| g.title.to_lowercase()),
            SortOrder::PagesDesc => {
                items.sort_by(|a, b| b.pages.cmp(&a.pages).then_with(|| a.title.cmp(&b.title)))
            }
        }
        items
    }
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs() as i64)
}

pub fn toggle(list: &mut Vec<String>, url: String) {
    if list.contains(&url) {
        list.retain(|x| *x != url)
    } else {
        list.push(url)
    }
}

pub fn rank_suggestions(tags: &[Tag], query: &Query, limit: usize) -> Vec<Tag> {
    let mut seen = HashSet::new();
    let mut scored: Vec<(u8, bool, &Tag)> = tags
        .iter()
        .filter(|t| seen.insert(*t) && !query.chips.iter().any(|(a, _)| a == *t))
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
    let mut seen = HashSet::new();
    for k in 0..max_len {
        for (_, rows) in by_site {
            if let Some(g) = rows.get(k)
                && seen.insert(&g.url)
            {
                merged.push(g.clone());
            }
        }
    }
    merged
}

/// Whether `first` shares the screen with the page after it. A page that is already two pages
/// wide stands alone, and so does the cover when `solo` is set.
fn pairs(
    first: usize,
    total: usize,
    spread: bool,
    solo: bool,
    wide: &impl Fn(usize) -> bool,
) -> bool {
    spread && first < total && !(solo && first == 1) && !wide(first) && !wide(first + 1)
}

/// The first page of the screen `delta` screens away in reading order. The first and last
/// screens stay where they are. Turning back retraces the screens paged from the start.
pub fn step_page(
    current: usize,
    total: usize,
    delta: isize,
    spread: bool,
    solo: bool,
    wide: impl Fn(usize) -> bool,
) -> usize {
    if total == 0 {
        return 0;
    }
    let mut page = current.clamp(1, total);
    for _ in 0..delta.unsigned_abs() {
        let next = if delta > 0 {
            let after = page
                + if pairs(page, total, spread, solo, &wide) {
                    2
                } else {
                    1
                };
            if after > total {
                break;
            }
            after
        } else if page == 1 {
            break;
        } else {
            align_page(page - 1, total, spread, solo, &wide)
        };
        page = next;
    }
    page
}

/// The pages on the screen that starts at `current`, in reading order.
pub fn spread_pages(
    current: usize,
    total: usize,
    spread: bool,
    solo: bool,
    wide: impl Fn(usize) -> bool,
) -> Vec<usize> {
    if total == 0 || current == 0 {
        return Vec::new();
    }
    let first = current.min(total);
    if pairs(first, total, spread, solo, &wide) {
        vec![first, first + 1]
    } else {
        vec![first]
    }
}

/// The first page of the screen that holds `page` when the book is paged from its start.
pub fn align_page(
    page: usize,
    total: usize,
    spread: bool,
    solo: bool,
    wide: impl Fn(usize) -> bool,
) -> usize {
    if total == 0 {
        return 0;
    }
    let page = page.clamp(1, total);
    let mut first = 1;
    loop {
        let after = first
            + if pairs(first, total, spread, solo, &wide) {
                2
            } else {
                1
            };
        if page < after {
            return first;
        }
        first = after;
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
        assert_eq!(mw.compile(Site::Ex), r#"other:"multi-work series$""#);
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
            site: Site::Ex,
            url: "https://exhentai.org/g/1/a/".into(),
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
            source: Some(Site::Ex),
            ..Default::default()
        };
        q.add(Tag::new("tag", "full color"), false);
        q.add(Tag::new("language", "japanese"), true);
        assert_eq!(q.label(), "+full color · −japanese · exhentai.org");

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
            (Site::Ex, vec![mk(Site::Ex, 1), mk(Site::Ex, 2)]),
            (Site::Nh, vec![mk(Site::Nh, 3)]),
        ]);
        assert_eq!(
            merged.iter().map(|g| g.title.as_str()).collect::<Vec<_>>(),
            vec!["G1", "G3", "G2"]
        );
        let portrait = |_| false;
        assert_eq!(step_page(1, 5, 1, true, false, portrait), 3);
        assert_eq!(step_page(4, 5, 1, true, false, portrait), 4);
        assert_eq!(step_page(5, 5, -1, true, false, portrait), 3);
        assert_eq!(spread_pages(5, 5, true, false, portrait), vec![5]);
        assert_eq!(spread_pages(3, 5, true, false, portrait), vec![3, 4]);
    }
}
