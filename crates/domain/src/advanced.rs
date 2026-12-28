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
            if existing.feed == item.feed
                && existing.filters == item.filters
                && existing.query.source == item.query.source
                && existing.query.text == item.query.text
                && existing.query.chips.len() == item.query.chips.len()
                && existing
                    .query
                    .chips
                    .iter()
                    .all(|chip| item.query.chips.contains(chip))
            {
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
