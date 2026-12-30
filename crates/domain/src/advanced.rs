use crate::{Library, Query, Site, Tag};
use serde::{Deserialize, Serialize};

pub const CATEGORIES: [(&str, u16); 10] = [
    ("Doujinshi", 2),
    ("Manga", 4),
    ("Artist CG", 8),
    ("Game CG", 16),
    ("Western", 512),
    ("Non-H", 256),
    ("Image Set", 32),
    ("Cosplay", 64),
    ("Asian Porn", 128),
    ("Misc", 1),
];

pub const CATEGORY_MASK: u16 = (1 << CATEGORIES.len()) - 1;

pub const LANGUAGES: &[(&str, &str)] = &[
    ("english", "English"),
    ("japanese", "Japanese"),
    ("chinese", "Chinese"),
    ("korean", "Korean"),
    ("spanish", "Spanish"),
    ("french", "French"),
    ("german", "German"),
    ("russian", "Russian"),
    ("italian", "Italian"),
    ("portuguese", "Portuguese"),
    ("thai", "Thai"),
    ("vietnamese", "Vietnamese"),
    ("indonesian", "Indonesian"),
    ("polish", "Polish"),
    ("turkish", "Turkish"),
    ("dutch", "Dutch"),
    ("czech", "Czech"),
    ("hungarian", "Hungarian"),
    ("arabic", "Arabic"),
    ("textless narrative", "Textless / Speechless"),
    ("text cleaned", "Text Cleaned"),
];

pub fn normalize_language(input: &str) -> String {
    let cleaned = input
        .trim()
        .to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    match cleaned.as_str() {
        "en" | "eng" => "english".into(),
        "jp" | "jpn" | "ja" => "japanese".into(),
        "zh" | "cn" => "chinese".into(),
        "kr" | "ko" => "korean".into(),
        "es" => "spanish".into(),
        "speechless" => "textless narrative".into(),
        _ => cleaned,
    }
}

pub fn language_label(slug: &str) -> &str {
    let normalized = normalize_language(slug);
    LANGUAGES
        .iter()
        .find(|&&(s, _)| s == normalized)
        .map_or(slug, |&(_, label)| label)
}

pub fn language_code(slug: &str) -> &'static str {
    match normalize_language(slug).as_str() {
        "english" => "EN",
        "japanese" => "JP",
        "chinese" => "ZH",
        "korean" => "KR",
        "spanish" => "ES",
        "french" => "FR",
        "german" => "DE",
        "russian" => "RU",
        "italian" => "IT",
        "portuguese" => "PT",
        "thai" => "TH",
        "vietnamese" => "VI",
        "indonesian" => "ID",
        "polish" => "PL",
        "turkish" => "TR",
        "dutch" => "NL",
        "czech" => "CS",
        "hungarian" => "HU",
        "arabic" => "AR",
        "textless narrative" => "N/A",
        "text cleaned" => "CLN",
        _ => "",
    }
}

const NH_NAMESPACES: &[(&str, &str)] = &[
    ("tag", "Tag"),
    ("artist", "Artist"),
    ("group", "Group"),
    ("parody", "Parody"),
    ("character", "Character"),
    ("language", "Language"),
    ("category", "Category"),
];

const EX_NAMESPACES: &[(&str, &str)] = &[
    ("artist", "Artist"),
    ("group", "Group"),
    ("parody", "Parody"),
    ("character", "Character"),
    ("female", "Female"),
    ("male", "Male"),
    ("mixed", "Mixed"),
    ("other", "Other"),
    ("cosplayer", "Cosplayer"),
    ("location", "Location"),
    ("reclass", "Reclass"),
    ("uploader", "Uploader"),
    ("language", "Language"),
    ("temp", "Temp"),
];

const ALL_NAMESPACES: &[(&str, &str)] = &[
    ("artist", "Artist"),
    ("group", "Group"),
    ("parody", "Parody"),
    ("character", "Character"),
    ("female", "Female"),
    ("male", "Male"),
    ("mixed", "Mixed"),
    ("other", "Other"),
    ("tag", "Tag"),
    ("cosplayer", "Cosplayer"),
    ("location", "Location"),
    ("reclass", "Reclass"),
    ("uploader", "Uploader"),
    ("language", "Language"),
    ("category", "Category"),
    ("temp", "Temp"),
];

pub fn namespaces_for(site: Option<Site>) -> &'static [(&'static str, &'static str)] {
    match site {
        Some(Site::Nh) => NH_NAMESPACES,
        Some(Site::Ex) => EX_NAMESPACES,
        None | Some(Site::Local) => ALL_NAMESPACES,
    }
}

pub const PAGE_PRESETS: &[(&str, Option<u32>, Option<u32>)] = &[
    ("Any", None, None),
    ("Short · ≤30p", None, Some(30)),
    ("Standard · 30–100p", Some(30), Some(100)),
    ("Long · 100–300p", Some(100), Some(300)),
    ("Anthology · 300p+", Some(300), None),
];

pub const FAVORITE_PRESETS: &[(&str, Option<u32>)] = &[
    ("Any", None),
    ("100+", Some(100)),
    ("500+", Some(500)),
    ("1,000+", Some(1000)),
    ("5,000+", Some(5000)),
    ("10,000+", Some(10000)),
];

pub const UPLOAD_AGE_PRESETS: &[(&str, &str)] = &[
    ("Any time", ""),
    ("Past 7 days", "7d"),
    ("Past 30 days", "30d"),
    ("Past 3 months", "3m"),
    ("Past 6 months", "6m"),
    ("Past 1 year", "12m"),
];

pub fn valid_eh_page_range(min: Option<u32>, max: Option<u32>) -> bool {
    match (min, max) {
        (Some(min), Some(max)) => {
            max >= min && (max - min >= 20 || f64::from(min) / f64::from(max.max(1)) <= 0.8)
        }
        _ => true,
    }
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum LanguageStatus {
    #[default]
    Any,
    Original,
    Translated,
    Rewrite,
}

impl LanguageStatus {
    pub const ALL: [Self; 4] = [Self::Any, Self::Original, Self::Translated, Self::Rewrite];

    pub fn label(self) -> &'static str {
        match self {
            Self::Any => "Any",
            Self::Original => "Original",
            Self::Translated => "Translated",
            Self::Rewrite => "Rewrite",
        }
    }
}

fn category_key(name: &str) -> impl Iterator<Item = u8> + '_ {
    name.bytes()
        .filter(|&c| !matches!(c, b' ' | b'-' | b'_'))
        .map(|c| c.to_ascii_lowercase())
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum SearchScope {
    #[default]
    Anywhere,
    Title,
    Description,
    Tags,
    Uploader,
    Notes,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum SearchOrder {
    #[default]
    Default,
    Published,
    Favorited,
    Popular,
    Today,
    Week,
    Month,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum TagPower {
    #[default]
    Active,
    Weak,
    Downvoted,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Advanced {
    pub scope: SearchScope,
    pub namespace: String,
    pub language: String,
    pub languages: Vec<String>,
    pub language_status: LanguageStatus,
    pub exact: bool,
    pub exclude: bool,
    pub power: TagPower,
    pub excluded: u16,
    pub min_pages: Option<u32>,
    pub max_pages: Option<u32>,
    pub rating: Option<u8>,
    pub torrent: bool,
    pub expunged: bool,
    pub ignore_language: bool,
    pub ignore_uploader: bool,
    pub ignore_tags: bool,
    pub favorite_category: Option<u8>,
    pub order: SearchOrder,
    pub min_favorites: Option<u32>,
    pub max_favorites: Option<u32>,
    pub newer: String,
    pub older: String,
    pub hash: String,
    pub similar: Option<crate::Site>,
}

impl Advanced {
    pub fn effective_languages(&self) -> Vec<String> {
        let mut out = Vec::new();
        for raw in self.languages.iter().chain(std::iter::once(&self.language)) {
            let norm = normalize_language(raw);
            if !norm.is_empty() && !out.contains(&norm) {
                out.push(norm);
            }
        }
        out
    }

    pub fn has_language(&self, slug: &str) -> bool {
        let norm = normalize_language(slug);
        !norm.is_empty() && self.effective_languages().iter().any(|l| l == &norm)
    }

    pub fn toggle_language(&mut self, slug: &str) {
        let norm = normalize_language(slug);
        if norm.is_empty() {
            return;
        }
        let mut langs = self.effective_languages();
        self.language.clear();
        if let Some(pos) = langs.iter().position(|l| l == &norm) {
            langs.remove(pos);
        } else {
            langs.push(norm);
        }
        self.languages = langs;
    }

    pub fn clear_languages(&mut self) {
        self.languages.clear();
        self.language.clear();
        self.language_status = LanguageStatus::Any;
    }

    pub fn has_language_filter(&self) -> bool {
        !self.effective_languages().is_empty() || self.language_status != LanguageStatus::Any
    }

    pub fn active_filter_count(&self) -> usize {
        usize::from(self.has_language_filter())
            + usize::from(self.excluded != 0)
            + usize::from(self.min_pages.is_some() || self.max_pages.is_some())
            + usize::from(self.rating.is_some())
            + usize::from(self.torrent)
            + usize::from(self.expunged)
            + usize::from(self.ignore_language)
            + usize::from(self.ignore_uploader)
            + usize::from(self.ignore_tags)
            + usize::from(self.favorite_category.is_some())
            + usize::from(self.order != SearchOrder::Default)
            + usize::from(self.min_favorites.is_some() || self.max_favorites.is_some())
            + usize::from(!self.newer.trim().is_empty() || !self.older.trim().is_empty())
            + usize::from(!self.hash.trim().is_empty() || self.similar.is_some())
            + usize::from(
                self.scope != SearchScope::Anywhere
                    || !self.namespace.trim().is_empty()
                    || self.exact
                    || self.exclude
                    || self.power != TagPower::Active,
            )
    }

    pub fn category_selected(&self, bit: u16) -> bool {
        self.excluded != 0
            && bit.is_power_of_two()
            && bit <= CATEGORY_MASK
            && self.excluded & bit == 0
    }

    pub fn toggle_category(&mut self, bit: u16) {
        if !bit.is_power_of_two() || bit > CATEGORY_MASK {
            return;
        }
        self.excluded = if self.excluded == 0 {
            CATEGORY_MASK ^ bit
        } else {
            self.excluded ^ bit
        };
        if self.excluded == CATEGORY_MASK {
            self.excluded = 0;
        }
    }

    pub fn matches_category(&self, name: &str) -> bool {
        self.excluded == 0
            || CATEGORIES.iter().any(|&(label, bit)| {
                self.category_selected(bit) && category_key(label).eq(category_key(name))
            })
    }
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum QuickFeed {
    #[default]
    Newest,
    Watched,
    Favorites,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum QuickIcon {
    #[default]
    Search,
    Star,
    Book,
    Heart,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct QuickSearch {
    pub name: String,
    pub query: Query,
    pub feed: QuickFeed,
    pub filters: Advanced,
    pub tab: bool,
    pub icon: QuickIcon,
    pub seen: Option<u64>,
}

impl QuickSearch {
    /// Keep older named searches distinct on disk, even if the only difference
    /// was an ExHentai kind that nhentai cannot use.
    pub fn effective_filters(&self) -> Advanced {
        let mut filters = self.filters.clone();
        if self.query.source == Some(Site::Nh) {
            filters.excluded = 0;
        }
        filters
    }

    pub(crate) fn same_search(&self, other: &Self) -> bool {
        self.feed == other.feed
            && self.filters == other.filters
            && self.query.source == other.query.source
            && self.query.text == other.query.text
            && self.query.chips.len() == other.query.chips.len()
            && self
                .query
                .chips
                .iter()
                .all(|chip| other.query.chips.contains(chip))
    }
}

impl Library {
    pub fn store_quick(
        &mut self,
        replace: Option<usize>,
        mut item: QuickSearch,
    ) -> Result<(), &'static str> {
        if item.filters.scope == SearchScope::Notes || !item.query.public_terms() {
            return Err("Private terms cannot be saved as an online search.");
        }
        item.name = item.name.trim().to_owned();
        if item.name.is_empty() || item.name.chars().any(char::is_control) {
            return Err("Enter a name for this search.");
        }
        item.query.text = item.query.text.trim().to_owned();
        let name = item.name.to_lowercase();
        for (i, existing) in self.quick_searches.iter().enumerate() {
            if Some(i) == replace {
                continue;
            }
            if existing.name.to_lowercase() == name {
                return Err("Choose a different name. This one is already in use.");
            }
            if existing.same_search(&item) {
                return Err("This search is already saved. Edit it to change its tab or name.");
            }
        }
        if let Some(i) = replace {
            *self
                .quick_searches
                .get_mut(i)
                .ok_or("This search was removed.")? = item;
        } else {
            self.quick_searches.push(item);
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResultCount {
    Approximate(u64),
    Exact(u64),
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum Inherit {
    #[default]
    None,
    Filters,
    All,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DiscoveryPreferences {
    pub inherit: Inherit,
    pub hide_history: bool,
    pub translate_history: bool,
    pub watched: Option<(Query, Advanced)>,
    pub ex_books: usize,
    pub nh_books: usize,
    pub ex_tabs: SiteTabs,
    pub nh_tabs: SiteTabs,
}

pub const BOOKS_PER_PAGE: [usize; 3] = [25, 50, 100];

/// What a site's result list shows in a provider tab, kept on disk without the provider type.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum TabFeed {
    #[default]
    Newest,
    Popular,
    Watched,
    Favorites,
    RankDay,
    RankMonth,
    RankYear,
    RankAll,
    Random,
    Related(u64),
    Tagged(u64),
}

/// One provider tab as it is restored after a relaunch: the search and the page,
/// never the books it showed.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct SavedTab {
    pub query: Query,
    pub feed: TabFeed,
    pub filters: Advanced,
    pub size: usize,
    pub cursor: Option<String>,
    pub skip: usize,
    pub backward: bool,
    pub stride: Option<u32>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct SiteTabs {
    pub tabs: Vec<SavedTab>,
    pub active: usize,
}

impl DiscoveryPreferences {
    pub fn tabs(&self, site: Site) -> &SiteTabs {
        if site == Site::Nh {
            &self.nh_tabs
        } else {
            &self.ex_tabs
        }
    }

    pub fn set_tabs(&mut self, site: Site, tabs: SiteTabs) {
        match site {
            Site::Ex => self.ex_tabs = tabs,
            Site::Nh => self.nh_tabs = tabs,
            Site::Local => {}
        }
    }

    pub fn books_per_page(&self, site: Site) -> usize {
        let size = if site == Site::Nh {
            self.nh_books
        } else {
            self.ex_books
        };
        if BOOKS_PER_PAGE.contains(&size) {
            size
        } else {
            BOOKS_PER_PAGE[0]
        }
    }

    pub fn set_books_per_page(&mut self, site: Site, size: usize) {
        if BOOKS_PER_PAGE.contains(&size) {
            match site {
                Site::Ex => self.ex_books = size,
                Site::Nh => self.nh_books = size,
                Site::Local => {}
            }
        }
    }
}

pub fn public_text(text: &str) -> bool {
    static PRIVATE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    !PRIVATE
        .get_or_init(|| {
            regex::Regex::new(r"(?i)\b(?:local|private|favnote|notes?)\s*:")
                .expect("fixed private namespaces")
        })
        .is_match(text)
}

impl Query {
    pub fn public_terms(&self) -> bool {
        self.source != Some(Site::Local)
            && public_text(&self.text)
            && self.chips.iter().all(|(t, _)| t.public_tag())
    }
}

impl Tag {
    pub fn public_tag(&self) -> bool {
        matches!(
            self.kind.as_str(),
            "tag"
                | "artist"
                | "group"
                | "character"
                | "parody"
                | "language"
                | "category"
                | "female"
                | "male"
                | "mixed"
                | "cosplayer"
                | "other"
                | "uploader"
                | "reclass"
                | "temp"
                | "location"
        ) && !self.name.trim().is_empty()
            && !self.name.contains(['"', '\\', '$'])
            && !self.name.chars().any(char::is_control)
            && public_text(&self.name)
    }
}

impl Inherit {
    pub fn follow(
        self,
        previous: &Query,
        filters: &Advanced,
        site: Site,
        tag: Tag,
    ) -> (Query, Advanced) {
        let permitted = previous.public_terms()
            && previous.source.is_none_or(|s| s == site)
            && filters.scope != SearchScope::Notes;
        let keep = permitted && self == Self::All;
        let mut q = if keep {
            previous.clone()
        } else {
            Query::default()
        };
        q.source = Some(site);
        q.add(tag, false);
        let mut a = if permitted && self != Self::None {
            filters.clone()
        } else {
            Advanced::default()
        };
        if site == Site::Nh {
            a.excluded = 0;
        }
        if !keep {
            a.scope = SearchScope::Anywhere;
            a.namespace.clear();
            a.exact = false;
            a.exclude = false;
            a.power = TagPower::Active;
        }
        (q, a)
    }
}

impl Library {
    pub fn clear_recent_searches(&mut self) {
        self.search_history.clear();
    }
}
