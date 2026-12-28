mod sync;
use crate::{Gallery, Library, Query, QuickSearch, Site};
use regex::{Regex, RegexBuilder};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::LazyLock,
    time::SystemTime,
};
pub use sync::{FolderReport, SnapshotFile, SnapshotState, SyncHealth};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum BlockField {
    Gallery,
    Title,
    Uploader,
    Tag,
    User,
    UserId,
    Comment,
    Score,
}

impl BlockField {
    pub const ALL: [Self; 8] = [
        Self::Title,
        Self::Uploader,
        Self::Tag,
        Self::Gallery,
        Self::User,
        Self::UserId,
        Self::Comment,
        Self::Score,
    ];

    pub fn patterns(self) -> &'static [BlockPattern] {
        use BlockPattern::*;
        match self {
            Self::Score => &[AtMost, Less, Equal, Greater, AtLeast],
            Self::Gallery | Self::UserId => &[Equal],
            _ => &[Contains, Excludes, Equal, Regex],
        }
    }

    fn is_comment(self) -> bool {
        matches!(
            self,
            Self::User | Self::UserId | Self::Comment | Self::Score
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum BlockPattern {
    Contains,
    Excludes,
    Equal,
    Regex,
    Less,
    AtMost,
    Greater,
    AtLeast,
}

impl BlockPattern {
    pub fn label(self) -> &'static str {
        match self {
            Self::Contains => "contains",
            Self::Excludes => "does not contain",
            Self::Equal => "=",
            Self::Regex => "regex",
            Self::Less => "<",
            Self::AtMost => "≤",
            Self::Greater => ">",
            Self::AtLeast => "≥",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BlockCondition {
    pub field: BlockField,
    pub pattern: BlockPattern,
    pub value: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct BlockRule {
    pub enabled: bool,
    conditions: Vec<BlockCondition>,
    #[serde(skip)]
    expressions: Vec<Option<Regex>>,
}

impl<'de> Deserialize<'de> for BlockRule {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged, deny_unknown_fields)]
        enum SavedRule {
            Group {
                enabled: bool,
                conditions: Vec<BlockCondition>,
            },
            Conditions(Vec<BlockCondition>),
        }
        let (enabled, conditions) = match SavedRule::deserialize(deserializer)? {
            SavedRule::Group {
                enabled,
                conditions,
            } => (enabled, conditions),
            SavedRule::Conditions(conditions) => (true, conditions),
        };
        let mut rule = Self::try_from(conditions).map_err(serde::de::Error::custom)?;
        rule.enabled = enabled;
        Ok(rule)
    }
}

impl PartialEq for BlockRule {
    fn eq(&self, other: &Self) -> bool {
        self.enabled == other.enabled && self.conditions == other.conditions
    }
}

impl TryFrom<Vec<BlockCondition>> for BlockRule {
    type Error = &'static str;

    fn try_from(mut conditions: Vec<BlockCondition>) -> Result<Self, Self::Error> {
        let comment = conditions
            .first()
            .ok_or("Add a condition first.")?
            .field
            .is_comment();
        let mut expressions = Vec::new();
        for c in &mut conditions {
            if c.field.is_comment() != comment {
                return Err("Keep gallery and comment conditions in separate rules.");
            }
            c.value = c.value.trim().to_owned();
            let text = &c.value;
            if text.is_empty() || text.len() > 1024 {
                return Err("Enter an expression of 1 to 1,024 bytes.");
            }
            if !c.field.patterns().contains(&c.pattern) {
                return Err("Choose a comparison for this field.");
            }
            match c.field {
                BlockField::Tag
                    if c.pattern == BlockPattern::Equal
                        && !text
                            .split_once(':')
                            .is_some_and(|(k, v)| !k.trim().is_empty() && !v.trim().is_empty()) =>
                {
                    return Err("Use namespace:name for exact tag matches.");
                }
                BlockField::Score if text.parse::<i32>().is_err() => {
                    return Err("Enter a whole number for the score.");
                }
                BlockField::Gallery
                    if Site::ALL
                        .iter()
                        .any(|site| gallery_id(*site, text).is_some()) => {}
                BlockField::Gallery | BlockField::UserId if !positive_id(text) => {
                    return Err("Enter a positive ID or a full gallery link for a gallery.");
                }
                _ => (),
            }
            let expr = if c.pattern == BlockPattern::Regex {
                Some(
                    RegexBuilder::new(text)
                        .size_limit(256 * 1024)
                        .build()
                        .map_err(|_| "Check the regular expression or simplify it.")?,
                )
            } else {
                None
            };
            expressions.push(expr);
        }
        Ok(Self {
            enabled: true,
            conditions,
            expressions,
        })
    }
}

impl BlockRule {
    pub fn conditions(&self) -> &[BlockCondition] {
        &self.conditions
    }

    fn matches(&self, target: Target<'_>) -> bool {
        if !self.enabled
            || self.conditions[0].field.is_comment() != matches!(target, Target::Comment { .. })
        {
            return false;
        }
        self.conditions
            .iter()
            .zip(&self.expressions)
            .all(|(c, expr)| {
                let hit = |text: &str| match c.pattern {
                    BlockPattern::Equal => text.to_lowercase() == c.value.to_lowercase(),
                    BlockPattern::Regex => expr.as_ref().is_some_and(|r| r.is_match(text)),
                    _ => text.to_lowercase().contains(&c.value.to_lowercase()),
                };
                let matched = match (&target, c.field) {
                    (Target::Book(g), BlockField::Title) => hit(&g.title),
                    (Target::Book(g), BlockField::Gallery) => {
                        g.url == c.value || gallery_id(g.site, &g.url) == Some(c.value.as_str())
                    }
                    (Target::Book(g), BlockField::Uploader) => {
                        let mut uploaders =
                            g.tags.iter().filter(|t| t.kind == "uploader").peekable();
                        if uploaders.peek().is_none() {
                            return false;
                        }
                        uploaders.any(|t| hit(&t.name))
                    }
                    (Target::Book(g), BlockField::Tag) => g
                        .tags
                        .iter()
                        .any(|t| t.kind != "uploader" && hit(&format!("{}:{}", t.kind, t.name))),
                    (Target::Comment { user, .. }, BlockField::User) => hit(user),
                    (Target::Comment { id, .. }, BlockField::UserId) => *id == c.value.parse().ok(),
                    (Target::Comment { body, .. }, BlockField::Comment) => hit(body),
                    (Target::Comment { score, .. }, BlockField::Score) => {
                        let Some(score) = score else { return false };
                        let Ok(n) = c.value.parse::<i32>() else {
                            return false;
                        };
                        match c.pattern {
                            BlockPattern::Less => *score < n,
                            BlockPattern::AtMost => *score <= n,
                            BlockPattern::Equal => *score == n,
                            BlockPattern::Greater => *score > n,
                            BlockPattern::AtLeast => *score >= n,
                            _ => false,
                        }
                    }
                    _ => return false,
                };
                matched != (c.pattern == BlockPattern::Excludes)
            })
    }
}

enum Target<'a> {
    Book(&'a Gallery),
    Comment {
        id: Option<u64>,
        user: &'a str,
        body: &'a str,
        score: Option<i32>,
    },
}

#[derive(Clone, Default, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Blocking {
    pub built_in: bool,
    pub rules: Vec<BlockRule>,
}

impl Blocking {
    pub fn gallery(&self, g: &Gallery) -> bool {
        self.rules.iter().any(|rule| rule.matches(Target::Book(g)))
    }

    pub fn comment(&self, user: &str, body: &str, score: i32) -> bool {
        self.comment_by(None, user, body, score)
    }

    pub fn comment_by(&self, id: Option<u64>, user: &str, body: &str, score: i32) -> bool {
        self.comment_on(Site::Eh, id, user, body, Some(score))
    }

    pub fn comment_on(
        &self,
        site: Site,
        id: Option<u64>,
        user: &str,
        body: &str,
        score: Option<i32>,
    ) -> bool {
        (self.built_in
            && matches!(site, Site::Eh | Site::Ex)
            && (id == Some(6249738) || (id.is_none() && user == "峡谷轮椅人")))
            || self.rules.iter().any(|rule| {
                rule.matches(Target::Comment {
                    id,
                    user,
                    body,
                    score,
                })
            })
    }
}

fn positive_id(s: &str) -> bool {
    s.bytes().all(|b| b.is_ascii_digit()) && s.parse::<u64>().is_ok_and(|n| n > 0)
}

fn gallery_id(site: Site, url: &str) -> Option<&str> {
    let rest = url
        .strip_prefix("https://")?
        .strip_prefix(site.host())?
        .strip_prefix("/g/")?;
    let path = rest.strip_suffix('/').unwrap_or(rest);
    let id = match site {
        Site::Nh => path,
        Site::Eh | Site::Ex => {
            let (id, key) = path.split_once('/')?;
            if key.is_empty()
                || key.len() > 64
                || !key
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
            {
                return None;
            }
            id
        }
        Site::Local => return None,
    };
    positive_id(id).then_some(id)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecordType {
    Positions,
    Searches,
    Rules,
    SearchHistory,
    GalleryHistory,
}

impl RecordType {
    pub const ALL: [Self; 5] = [
        Self::Positions,
        Self::Searches,
        Self::Rules,
        Self::SearchHistory,
        Self::GalleryHistory,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Positions => "Reading positions",
            Self::Searches => "Quick searches",
            Self::Rules => "Block rules",
            Self::SearchHistory => "Search history",
            Self::GalleryHistory => "Gallery history",
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Snapshot {
    version: u32,
    #[serde(skip)]
    origin: Option<(PathBuf, Vec<u8>)>,
    #[serde(skip)]
    share_code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    positions: Option<Vec<(Gallery, usize)>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    searches: Option<Vec<Query>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    quick_searches: Option<Vec<QuickSearch>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    rules: Option<Blocking>,
    #[serde(skip_serializing_if = "Option::is_none")]
    search_history: Option<Vec<Query>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    gallery_history: Option<Vec<Gallery>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PositionConflict {
    pub url: String,
    pub title: String,
    pub local: usize,
    pub incoming: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordReview {
    pub positions: Vec<PositionConflict>,
    pub built_in: Option<bool>,
    pub rule_changes: Vec<(Vec<BlockCondition>, bool)>,
    pub search_changes: Vec<QuickSearch>,
    pub history_overflow: usize,
    types: Vec<RecordType>,
    history_at_risk: Vec<Query>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Resolution {
    KeepLocal,
    UseIncoming,
}

impl RecordReview {
    pub fn conflicts(&self) -> bool {
        !self.positions.is_empty()
            || self.built_in.is_some()
            || !self.rule_changes.is_empty()
            || !self.search_changes.is_empty()
            || self.history_overflow > 0
    }
}

pub const SNAPSHOT_LIMIT: usize = 16 * 1024 * 1024;

fn portable_tag(tag: &crate::Tag) -> bool {
    !matches!(
        tag.kind.as_str(),
        "local" | "private" | "note" | "notes" | "favnote"
    )
}

fn safe_cover(g: &Gallery) -> bool {
    static COVER: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^https://(?:[a-zA-Z0-9-]+\.)+(nhentai\.net|ehgt\.org|e-hentai\.org|exhentai\.org|hath\.network)/[A-Za-z0-9_./-]+$").expect("fixed cover pattern")
    });
    g.cover.is_empty()
        || COVER
            .captures(&g.cover)
            .is_some_and(|m| (&m[1] == "nhentai.net") == (g.site == Site::Nh))
            && !g.cover.contains("..")
}

fn check_content(bytes: &[u8]) -> Result<(), &'static str> {
    static PRIVATE: LazyLock<regex::bytes::Regex> = LazyLock::new(|| {
        regex::bytes::Regex::new(r#"(?i)(?:\b(?:authorization|cookie|set-cookie|password|passwd|secret|api[_-]?key|access[_-]?token|refresh[_-]?token|token|ipb_pass_hash|ipb_member_id|igneous|cf_clearance|session[_-]?id|csrftoken|auth[_-]?token)(?:\\?\x22)?\s*[:=]|\bbearer\s+\S+|https?://[^\s/\x22]+@)"#).expect("fixed credential pattern")
    });
    if bytes.len() > SNAPSHOT_LIMIT {
        return Err("Snapshot exceeds 16 MiB. Select fewer types.");
    }
    if PRIVATE.is_match(bytes) {
        return Err("Remove possible sign-in data before exchanging records.");
    }
    Ok(())
}

impl Snapshot {
    pub fn export(lib: &Library, types: &[RecordType]) -> Result<Vec<u8>, &'static str> {
        use RecordType::*;
        let books: HashMap<_, _> = lib
            .entries
            .iter()
            .filter(|g| g.site != Site::Local)
            .map(|g| (g.url.as_str(), g))
            .collect();
        let portable = |g: &Gallery| {
            let mut g = g.clone();
            g.tags.retain(portable_tag);
            if !safe_cover(&g) {
                g.cover.clear();
            }
            g
        };
        let snapshot = Self {
            version: 1,
            origin: None,
            share_code: None,
            quick_searches: (types.contains(&Searches) && !lib.quick_searches.is_empty())
                .then(|| lib.quick_searches.clone()),
            positions: types.contains(&Positions).then(|| {
                let mut items = lib
                    .progress
                    .iter()
                    .filter_map(|(url, p)| Some((portable(books.get(url.as_str())?), *p)))
                    .collect::<Vec<_>>();
                items.sort_unstable_by(|a, b| a.0.url.cmp(&b.0.url));
                items
            }),
            searches: types.contains(&Searches).then(|| lib.searches.clone()),
            rules: types.contains(&Rules).then(|| lib.blocking.clone()),
            search_history: types
                .contains(&SearchHistory)
                .then(|| lib.search_history.clone()),
            gallery_history: types.contains(&GalleryHistory).then(|| {
                lib.history
                    .iter()
                    .filter_map(|url| books.get(url.as_str()).map(|g| portable(g)))
                    .collect()
            }),
        };
        snapshot.encode()
    }

    fn encode(&self) -> Result<Vec<u8>, &'static str> {
        self.validate()?;
        let bytes = serde_json::to_vec(self).map_err(|_| "Could not encode records.")?;
        check_content(&bytes)?;
        Ok(bytes)
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, &'static str> {
        check_content(bytes)?;
        let snapshot: Self = serde_json::from_slice(bytes)
            .map_err(|_| "Invalid Koma snapshot. Choose another backup.")?;
        snapshot.validate()?;
        check_content(&serde_json::to_vec(&snapshot).map_err(|_| "Invalid snapshot.")?)?;
        Ok(snapshot)
    }

    fn validate(&self) -> Result<(), &'static str> {
        if self.version != 1 {
            return Err("Unsupported snapshot version.");
        }
        if RecordType::ALL.iter().all(|t| self.count(*t).is_none()) {
            return Err("Select at least one record type.");
        }
        if self
            .searches
            .iter()
            .flatten()
            .chain(self.search_history.iter().flatten())
            .any(|q| !q.public_terms())
        {
            return Err("Private terms cannot be exchanged. Omit the affected search records.");
        }
        if let Some(searches) = &self.quick_searches {
            if searches.len() > 1024 || self.searches.is_none() {
                return Err("Invalid quick search list.");
            }
            let mut saved = Library::default();
            for q in searches {
                if q.filters.scope == crate::SearchScope::Notes
                    || !crate::public_text(&format!("{}:", q.filters.namespace))
                    || !crate::public_text(&q.name)
                {
                    return Err("Private searches cannot be exchanged.");
                }
                saved.store_quick(None, q.clone())?;
            }
            if &saved.quick_searches != searches {
                return Err("Invalid quick search.");
            }
        }
        if let Some(blocking) = &self.rules {
            let mut groups = HashSet::new();
            for rule in &blocking.rules {
                if !groups.insert(rule.conditions()) {
                    return Err("Duplicate block rule.");
                }
            }
        }
        let mut seen = HashMap::new();
        let valid = |g: &Gallery| {
            !g.title.trim().is_empty()
                && (1..=1_000_000).contains(&g.pages)
                && gallery_id(g.site, &g.url).is_some()
                && g.tags.iter().all(portable_tag)
                && safe_cover(g)
        };
        for (g, n) in self.positions.iter().flatten() {
            if !valid(g) || !(1..=g.pages).contains(n) || seen.insert(&g.url, g.pages).is_some() {
                return Err("Invalid or repeated reading position.");
            }
        }
        let mut history = HashSet::new();
        for g in self.gallery_history.iter().flatten() {
            if !valid(g)
                || !history.insert(&g.url)
                || seen.get(&g.url).is_some_and(|pages| *pages != g.pages)
            {
                return Err("Invalid or repeated gallery history entry.");
            }
        }
        if self
            .search_history
            .as_ref()
            .is_some_and(|items| items.len() > 50 || items.iter().any(Query::is_empty))
        {
            return Err("Invalid search history.");
        }
        Ok(())
    }

    pub fn count(&self, t: RecordType) -> Option<usize> {
        match t {
            RecordType::Positions => self.positions.as_ref().map(Vec::len),
            RecordType::Searches => self
                .searches
                .as_ref()
                .map(|simple| simple.len() + self.quick_searches.as_ref().map_or(0, Vec::len)),
            RecordType::Rules => self.rules.as_ref().map(|r| r.rules.len()),
            RecordType::SearchHistory => self.search_history.as_ref().map(Vec::len),
            RecordType::GalleryHistory => self.gallery_history.as_ref().map(Vec::len),
        }
    }

    pub fn review(
        &self,
        lib: &Library,
        types: &[RecordType],
    ) -> Result<RecordReview, &'static str> {
        if !types.iter().any(|t| self.count(*t).is_some()) {
            return Err("Select a type present in this snapshot.");
        }
        let mut review = RecordReview {
            positions: Vec::new(),
            built_in: None,
            rule_changes: Vec::new(),
            search_changes: Vec::new(),
            history_overflow: 0,
            types: types.to_vec(),
            history_at_risk: Vec::new(),
        };
        if types.contains(&RecordType::Positions) {
            let pages: HashMap<_, _> = lib.entries.iter().map(|g| (&g.url, g.pages)).collect();
            for (g, n) in self.positions.iter().flatten() {
                if pages.get(&g.url).is_some_and(|pages| pages < n) {
                    return Err(
                        "A book has fewer pages here. Refresh it or omit reading positions.",
                    );
                }
                if let Some(&local) = lib.progress.get(&g.url)
                    && local != *n
                {
                    review.positions.push(PositionConflict {
                        url: g.url.clone(),
                        title: g.title.clone(),
                        local,
                        incoming: *n,
                    });
                }
            }
        }
        if types.contains(&RecordType::Rules)
            && let Some(rules) = &self.rules
        {
            if rules.built_in != lib.blocking.built_in {
                review.built_in = Some(rules.built_in);
            }
            for rule in &rules.rules {
                if lib.blocking.rules.iter().any(|existing| {
                    existing.conditions == rule.conditions && existing.enabled != rule.enabled
                }) {
                    review
                        .rule_changes
                        .push((rule.conditions.clone(), rule.enabled));
                }
            }
        }
        if types.contains(&RecordType::Searches)
            && let Some(incoming) = &self.quick_searches
        {
            let mut combined = Library {
                quick_searches: incoming.clone(),
                ..Default::default()
            };
            for q in &lib.quick_searches {
                if !incoming.contains(q) && combined.store_quick(None, q.clone()).is_err() {
                    review.search_changes.push(q.clone());
                }
            }
        }
        if types.contains(&RecordType::SearchHistory)
            && let Some(items) = &self.search_history
        {
            let mut distinct = lib.search_history.clone();
            for q in items {
                if !distinct.contains(q) {
                    distinct.push(q.clone());
                }
            }
            review.history_overflow = distinct.len().saturating_sub(50);
            if review.history_overflow > 0 {
                review.history_at_risk.clone_from(&lib.search_history);
            }
        }
        Ok(review)
    }

    pub fn merge(
        &self,
        lib: &mut Library,
        types: &[RecordType],
        review: &RecordReview,
        resolution: Resolution,
    ) -> Result<(), &'static str> {
        if &self.review(lib, types)? != review {
            return Err("Local records changed. Review this snapshot again.");
        }
        let incoming = resolution == Resolution::UseIncoming;
        if types.contains(&RecordType::Searches)
            && let Some(quick) = &self.quick_searches
        {
            let mut merged = Library {
                quick_searches: lib.quick_searches.clone(),
                ..Default::default()
            };
            if incoming {
                merged
                    .quick_searches
                    .retain(|q| !review.search_changes.contains(q));
            }
            for q in quick {
                if !merged.quick_searches.contains(q)
                    && let Err(message) = merged.store_quick(None, q.clone())
                    && (incoming || review.search_changes.is_empty())
                {
                    return Err(message);
                }
            }
            lib.quick_searches = merged.quick_searches;
        }
        let mut known: HashSet<String> = lib.entries.iter().map(|g| g.url.clone()).collect();
        if types.contains(&RecordType::Positions) {
            for (g, n) in self.positions.iter().flatten() {
                if known.insert(g.url.clone()) {
                    lib.entries.push(g.clone());
                }
                if incoming || !lib.progress.contains_key(&g.url) {
                    lib.progress.insert(g.url.clone(), *n);
                }
            }
        }
        if types.contains(&RecordType::GalleryHistory) {
            let mut history: HashSet<_> = lib.history.iter().cloned().collect();
            for g in self.gallery_history.iter().flatten() {
                if known.insert(g.url.clone()) {
                    lib.entries.push(g.clone());
                }
                if history.insert(g.url.clone()) {
                    lib.history.push(g.url.clone());
                }
            }
        }
        if types.contains(&RecordType::Searches) {
            for q in self.searches.iter().flatten() {
                if !lib.searches.contains(q) {
                    lib.searches.push(q.clone());
                }
            }
        }
        if types.contains(&RecordType::SearchHistory)
            && let Some(history) = &self.search_history
        {
            if incoming && review.history_overflow > 0 {
                for q in history.iter().rev() {
                    lib.record_query(q);
                }
            } else {
                for q in history {
                    if lib.search_history.len() >= 50 {
                        break;
                    }
                    if !lib.search_history.contains(q) {
                        lib.search_history.push(q.clone());
                    }
                }
            }
        }
        if types.contains(&RecordType::Rules)
            && let Some(blocking) = &self.rules
        {
            if incoming {
                lib.blocking.built_in = blocking.built_in;
            }
            for r in &blocking.rules {
                if let Some(existing) = lib
                    .blocking
                    .rules
                    .iter_mut()
                    .find(|other| other.conditions == r.conditions)
                {
                    if incoming {
                        existing.enabled = r.enabled;
                    }
                } else {
                    lib.blocking.rules.push(r.clone());
                }
            }
        }
        Ok(())
    }
}

pub struct SnapshotFolder(PathBuf);

const SUFFIX: &str = ".koma.json";

fn valid_code(code: &str) -> bool {
    code.len() == 33
        && code.is_ascii()
        && code.starts_with('K')
        && code[1..17].bytes().all(|c| c.is_ascii_hexdigit())
        && code[17..].bytes().all(|c| c.is_ascii_alphanumeric())
}

impl SnapshotFolder {
    pub fn open(path: &Path) -> Result<Self, &'static str> {
        fn local(path: &Path) -> bool {
            #[cfg(windows)]
            {
                use std::path::{Component, Prefix};
                path.is_absolute()
                    && matches!(path.components().next(),Some(Component::Prefix(p)) if matches!(p.kind(),Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
            }
            #[cfg(not(windows))]
            {
                path.is_absolute() && !path.to_string_lossy().starts_with("//")
            }
        }
        let choose = "Choose an existing folder on a local drive.";
        if !local(path) || !fs::symlink_metadata(path).is_ok_and(|m| m.is_dir()) {
            return Err(choose);
        }
        let path = fs::canonicalize(path).map_err(|_| choose)?;
        if !local(&path) {
            return Err(choose);
        }
        fs::read_dir(&path).map_err(|_| "Cannot open folder. Check access and retry.")?;
        Ok(Self(path))
    }

    pub fn publish(&self, lib: &Library, types: &[RecordType]) -> Result<String, &'static str> {
        self.write(&Snapshot::export(lib, types)?)
    }

    pub fn save_selected(
        &self,
        snapshot: &Snapshot,
        types: &[RecordType],
    ) -> Result<String, &'static str> {
        use RecordType::*;
        snapshot.verify_source()?;
        let selected = Snapshot {
            version: snapshot.version,
            origin: None,
            share_code: None,
            positions: snapshot
                .positions
                .as_ref()
                .filter(|_| types.contains(&Positions))
                .cloned(),
            searches: snapshot
                .searches
                .as_ref()
                .filter(|_| types.contains(&Searches))
                .cloned(),
            quick_searches: snapshot
                .quick_searches
                .as_ref()
                .filter(|_| types.contains(&Searches))
                .cloned(),
            rules: snapshot
                .rules
                .as_ref()
                .filter(|_| types.contains(&Rules))
                .cloned(),
            search_history: snapshot
                .search_history
                .as_ref()
                .filter(|_| types.contains(&SearchHistory))
                .cloned(),
            gallery_history: snapshot
                .gallery_history
                .as_ref()
                .filter(|_| types.contains(&GalleryHistory))
                .cloned(),
        };
        self.write(&selected.encode()?)
    }

    pub fn preserve_conflicts(
        &self,
        lib: &Library,
        review: &RecordReview,
    ) -> Result<String, &'static str> {
        let mut types = Vec::new();
        if !review.positions.is_empty() {
            types.push(RecordType::Positions);
        }
        if !review.rule_changes.is_empty() || review.built_in.is_some() {
            types.push(RecordType::Rules);
        }
        if !review.search_changes.is_empty() {
            types.push(RecordType::Searches);
        }
        if review.history_overflow > 0 {
            types.push(RecordType::SearchHistory);
        }
        self.publish(lib, &types)
    }

    fn write(&self, bytes: &[u8]) -> Result<String, &'static str> {
        let mut temp = tempfile::Builder::new()
            .prefix("")
            .rand_bytes(16)
            .tempfile_in(&self.0)
            .map_err(|_| "Cannot write here. Check folder access.")?;
        let salt = temp
            .path()
            .file_name()
            .and_then(|f| f.to_str())
            .ok_or("Cannot create share code.")?;
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_err(|_| "Check the device clock.")?
            .as_millis();
        let code = format!("K{now:016x}{salt}");
        let path = self.path(&code)?;
        temp.write_all(bytes)
            .and_then(|()| temp.as_file().sync_all())
            .map_err(|_| "Cannot save snapshot. Check available space.")?;
        temp.persist_noclobber(path)
            .map_err(|_| "Cannot finish snapshot. Refresh and try again.")?;
        Ok(code)
    }

    fn path(&self, code: &str) -> Result<PathBuf, &'static str> {
        if !valid_code(code) {
            return Err("Paste a Koma share code from this folder.");
        }
        Ok(self.0.join(format!("{code}{SUFFIX}")))
    }
}
