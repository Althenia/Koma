use crate::{
    FolderId, Gallery, LanguageStatus, Library, LibraryView, Query, Site, SortOrder, Tag,
    normalize_language,
};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use time::{OffsetDateTime, UtcOffset};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum CardTags {
    None,
    #[default]
    OneLine,
    All,
}

impl CardTags {
    pub const ALL: [Self; 3] = [Self::None, Self::OneLine, Self::All];

    pub fn label(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::OneLine => "One line",
            Self::All => "All",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum LocalOrder {
    #[default]
    Recent,
    Name,
    MostBooks,
}

impl LocalOrder {
    pub const ALL: [Self; 3] = [Self::MostBooks, Self::Recent, Self::Name];

    pub fn label(self) -> &'static str {
        match self {
            Self::Recent => "Newest first",
            Self::Name => "A to Z",
            Self::MostBooks => "Most books",
        }
    }
}

/// When the top bar of a list page hides. Version 0.3.0 also saved `Always`,
/// which says the same as `Off` for a bar that is there from the start.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ShelfBar {
    #[default]
    Off,
    Always,
    HideDown,
    HideUp,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShelfScroll {
    Up,
    Down,
}

impl ShelfBar {
    pub fn visible_after(self, direction: Option<ShelfScroll>) -> bool {
        match self {
            Self::Off | Self::Always => true,
            Self::HideDown => direction != Some(ShelfScroll::Down),
            Self::HideUp => direction != Some(ShelfScroll::Up),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct ShelfOptions {
    pub bar: ShelfBar,
    #[serde(alias = "split")]
    pub beside: bool,
    pub follow_aspect: bool,
    pub tall_split: bool,
    pub wide_split: bool,
    pub split_percent: u8,
    pub waterfall_columns: usize,
    pub return_top: bool,
    pub prefetch: bool,
    pub local_order: LocalOrder,
    pub site_order: SortOrder,
}

impl Default for ShelfOptions {
    fn default() -> Self {
        Self {
            bar: ShelfBar::default(),
            beside: false,
            follow_aspect: false,
            tall_split: false,
            wide_split: true,
            split_percent: 45,
            waterfall_columns: 0,
            return_top: true,
            prefetch: false,
            local_order: LocalOrder::default(),
            site_order: SortOrder::default(),
        }
    }
}

const SPLIT_FROM: f32 = 1200.;
const TALL_SPLIT_FROM: f32 = 864.;
const LEAST_PANE: f32 = 416.;

impl ShelfOptions {
    pub fn list_width(&self, window: (f32, f32)) -> Option<f32> {
        let (width, height) = window;
        let (on, from) = match (self.follow_aspect, width >= height) {
            (false, _) => (self.beside, SPLIT_FROM),
            (true, true) => (self.wide_split, SPLIT_FROM),
            (true, false) => (self.tall_split, TALL_SPLIT_FROM),
        };
        (on && width >= from).then(|| {
            let share = f32::from(self.split_percent.clamp(25, 75)) / 100.;
            (width * share)
                .floor()
                .clamp(LEAST_PANE, width - LEAST_PANE)
        })
    }

    pub fn columns(&self, fitting: usize) -> usize {
        match self.waterfall_columns {
            0 => fitting,
            wanted => wanted.min(fitting),
        }
        .max(1)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ReadState {
    #[default]
    Any,
    Unread,
    Finished,
    Downloaded,
}

impl ReadState {
    pub const ALL: [Self; 4] = [Self::Any, Self::Unread, Self::Finished, Self::Downloaded];

    pub fn label(self) -> &'static str {
        match self {
            Self::Any => "Any",
            Self::Unread => "Unread",
            Self::Finished => "Finished",
            Self::Downloaded => "Downloaded",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Narrow {
    pub languages: Vec<String>,
    pub translation: LanguageStatus,
    pub state: ReadState,
    pub folder: Option<FolderId>,
}

/// Decides membership of the chosen folder, own or imported, once per listing.
struct InFolder<'a> {
    folder: Option<&'a FolderId>,
    own: HashSet<&'a str>,
}

impl<'a> InFolder<'a> {
    fn new(lib: &'a Library, narrow: &'a Narrow) -> Self {
        let own = match &narrow.folder {
            Some(FolderId::Own(name)) => lib
                .own_folders
                .iter()
                .filter(|folder| folder.name == *name)
                .flat_map(|folder| folder.books.iter().map(String::as_str))
                .collect(),
            _ => HashSet::new(),
        };
        Self {
            folder: narrow.folder.as_ref(),
            own,
        }
    }

    fn holds(&self, book: &Gallery) -> bool {
        match self.folder {
            None => true,
            Some(FolderId::Own(_)) => self.own.contains(book.url.as_str()),
            Some(FolderId::Imported(name)) => book.local_group() == Some(name.as_str()),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Folder {
    pub name: String,
    /// Made in Koma rather than named by an import.
    pub own: bool,
    pub books: usize,
    pub unread: usize,
    pub covers: Vec<usize>,
}

#[derive(Default)]
pub struct Facets {
    pub shelves: [usize; 5],
    pub held: usize,
    pub any_source: usize,
    pub sources: Vec<(Site, usize)>,
    pub languages: Vec<(String, usize)>,
    pub translations: [usize; 4],
    pub states: [usize; 4],
    pub tags: Vec<(Tag, usize)>,
    pub folders: Vec<Folder>,
}

const FOLDER_COVERS: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Day {
    Today,
    Yesterday,
    Date {
        day: u8,
        month: u8,
        year: Option<i32>,
    },
    Earlier,
}

impl Day {
    pub fn of(at: Option<i64>, now: i64, utc: bool) -> Self {
        let date = |seconds: i64| {
            let moment = OffsetDateTime::from_unix_timestamp(seconds).ok()?;
            let offset = (!utc)
                .then(|| UtcOffset::local_offset_at(moment).ok())
                .flatten()
                .unwrap_or(UtcOffset::UTC);
            Some(moment.checked_to_offset(offset)?.date())
        };
        let (Some(then), Some(today)) = (at.and_then(date), date(now)) else {
            return Self::Earlier;
        };
        match today.to_julian_day() - then.to_julian_day() {
            ..=0 => Self::Today,
            1 => Self::Yesterday,
            _ => Self::Date {
                day: then.day(),
                month: then.month().into(),
                year: (then.year() != today.year()).then_some(then.year()),
            },
        }
    }
}

impl Gallery {
    pub fn local_group(&self) -> Option<&str> {
        (self.site == Site::Local).then(|| {
            self.tags
                .iter()
                .find(|tag| tag.kind == "group")
                .map_or("", |tag| tag.name.as_str())
        })
    }
}

impl Library {
    pub fn is_reading(&self, book: &Gallery, last: bool) -> bool {
        let page = self.progress.get(&book.url).copied().unwrap_or(0);
        page > 0 && (last || page < book.pages)
    }

    fn in_state(
        &self,
        book: &Gallery,
        state: ReadState,
        on_disk: &dyn Fn(&Gallery) -> bool,
    ) -> bool {
        let page = self.progress.get(&book.url).copied().unwrap_or(0);
        match state {
            ReadState::Any => true,
            ReadState::Unread => page == 0,
            ReadState::Finished => page > 0 && page >= book.pages,
            ReadState::Downloaded => on_disk(book),
        }
    }

    pub fn shelf(
        &self,
        view: LibraryView,
        query: &Query,
        narrow: &Narrow,
        order: SortOrder,
        on_disk: &dyn Fn(&Gallery) -> bool,
    ) -> Vec<usize> {
        let places: HashMap<_, _> = self
            .entries
            .iter()
            .enumerate()
            .map(|(index, book)| (book.url.as_str(), index))
            .collect();
        let mut seen = HashSet::new();
        let in_folder = InFolder::new(self, narrow);
        self.filtered(view, query, order)
            .into_iter()
            .filter(|book| {
                book.matches_languages(&narrow.languages, narrow.translation)
                    && in_folder.holds(book)
                    && self.in_state(book, narrow.state, on_disk)
            })
            .filter_map(|book| places.get(book.url.as_str()).copied())
            .filter(|index| seen.insert(*index))
            .collect()
    }

    pub fn missing_history(&self) -> usize {
        let held: HashSet<_> = self.entries.iter().map(|book| book.url.as_str()).collect();
        self.history
            .iter()
            .map(String::as_str)
            .collect::<HashSet<_>>()
            .difference(&held)
            .count()
    }

    pub fn facets(
        &self,
        view: LibraryView,
        query: &Query,
        narrow: &Narrow,
        on_disk: &dyn Fn(&Gallery) -> bool,
    ) -> Facets {
        let urls = |list: &[String]| -> HashSet<String> { list.iter().cloned().collect() };
        let favorites = urls(&self.favorites);
        let later = urls(&self.later);
        let history = urls(&self.history);
        let last = self.history.first();
        let wanted: Vec<_> = narrow
            .languages
            .iter()
            .map(|language| normalize_language(language))
            .collect();
        let mut facets = Facets::default();
        let mut sources = HashMap::new();
        let mut languages: HashMap<String, usize> = wanted
            .iter()
            .map(|language| (language.clone(), 0))
            .collect();
        let mut tags: HashMap<&Tag, usize> = query.chips.iter().map(|(tag, _)| (tag, 0)).collect();
        let mut folders = HashMap::new();
        let in_folder = InFolder::new(self, narrow);
        let mut own_folders: Vec<_> = self
            .own_folders
            .iter()
            .map(|folder| Folder {
                name: folder.name.clone(),
                own: true,
                books: 0,
                unread: 0,
                covers: vec![],
            })
            .collect();
        let filed: HashMap<&str, usize> = self
            .own_folders
            .iter()
            .enumerate()
            .flat_map(|(at, folder)| folder.books.iter().map(move |url| (url.as_str(), at)))
            .collect();
        let text_only = Query {
            text: query.text.clone(),
            ..Default::default()
        };
        for (index, book) in self.entries.iter().enumerate().rev() {
            if self.blocking.gallery(book) {
                continue;
            }
            let url = &book.url;
            let mut member = [false; 5];
            member[LibraryView::Reading as usize] =
                history.contains(url) && self.is_reading(book, last == Some(url));
            member[LibraryView::Library as usize] = true;
            member[LibraryView::History as usize] = history.contains(url);
            member[LibraryView::Favorites as usize] = favorites.contains(url);
            member[LibraryView::Later as usize] = later.contains(url);
            let here = member[view as usize] && in_folder.holds(book);
            facets.held += usize::from(here);
            if !book.matches_query(&text_only) {
                continue;
            }
            let mut missed = query
                .chips
                .iter()
                .filter(|(tag, exclude)| book.tags.contains(tag) == *exclude);
            let first_miss = missed.next();
            let chips = first_miss.is_none();
            let source = query.source.is_none_or(|site| site == book.site);
            let own = book.languages();
            let language = wanted.is_empty() || wanted.iter().any(|l| own.contains(l));
            let translation = book.has_status(narrow.translation);
            let state = self.in_state(book, narrow.state, on_disk);
            if chips && source && language && translation && state {
                for (count, member) in facets.shelves.iter_mut().zip(member) {
                    *count += usize::from(member);
                }
                let unread = self.in_state(book, ReadState::Unread, on_disk);
                if let Some(&at) = filed.get(url.as_str()) {
                    let folder = &mut own_folders[at];
                    folder.books += 1;
                    folder.unread += usize::from(unread);
                    if folder.covers.len() < FOLDER_COVERS {
                        folder.covers.push(index);
                    }
                }
                if let Some(name) = book.local_group() {
                    let at = *folders.entry(name).or_insert_with(|| {
                        facets.folders.push(Folder {
                            name: name.to_owned(),
                            own: false,
                            books: 0,
                            unread: 0,
                            covers: vec![],
                        });
                        facets.folders.len() - 1
                    });
                    let folder = &mut facets.folders[at];
                    folder.books += 1;
                    folder.unread += usize::from(unread);
                    if folder.covers.len() < FOLDER_COVERS {
                        folder.covers.push(index);
                    }
                }
            }
            if !here {
                continue;
            }
            if chips && language && translation && state {
                facets.any_source += 1;
                *sources.entry(book.site).or_insert(0) += 1;
            }
            if chips && source && translation && state {
                for language in own {
                    *languages.entry(language).or_default() += 1;
                }
            }
            if chips && source && language && state {
                for (count, status) in facets.translations.iter_mut().zip(LanguageStatus::ALL) {
                    *count += usize::from(book.has_status(status));
                }
            }
            if chips && source && language && translation {
                for (count, state) in facets.states.iter_mut().zip(ReadState::ALL) {
                    *count += usize::from(self.in_state(book, state, on_disk));
                }
            }
            if source && language && translation && state {
                match first_miss {
                    None => {
                        for (at, tag) in book.tags.iter().enumerate() {
                            let shown =
                                !matches!(tag.kind.as_str(), "language" | "category" | "uploader");
                            if shown && !book.tags[..at].contains(tag) {
                                *tags.entry(tag).or_default() += 1;
                            }
                        }
                    }
                    Some((tag, true)) if missed.next().is_none() => {
                        *tags.entry(tag).or_default() += 1;
                    }
                    Some(_) => (),
                }
            }
        }
        facets.sources = [Site::Ex, Site::Nh, Site::Local]
            .into_iter()
            .filter_map(|site| {
                sources
                    .get(&site)
                    .copied()
                    .or((query.source == Some(site)).then_some(0))
                    .map(|count| (site, count))
            })
            .collect();
        facets.languages = languages.into_iter().collect();
        facets
            .languages
            .sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        let mut tags: Vec<_> = tags.into_iter().collect();
        let chosen = |tag: &Tag| query.chips.iter().any(|(chip, _)| chip == tag);
        tags.sort_by(|a, b| {
            chosen(b.0)
                .cmp(&chosen(a.0))
                .then_with(|| b.1.cmp(&a.1))
                .then_with(|| a.0.name.cmp(&b.0.name))
                .then_with(|| a.0.kind.cmp(&b.0.kind))
        });
        facets.tags = tags
            .into_iter()
            .map(|(tag, count)| (tag.clone(), count))
            .collect();
        for list in [&mut own_folders, &mut facets.folders] {
            match self.shelf_options.local_order {
                LocalOrder::Recent => (),
                LocalOrder::Name => list.sort_by_cached_key(|folder| folder.name.to_lowercase()),
                LocalOrder::MostBooks => list.sort_by_key(|folder| std::cmp::Reverse(folder.books)),
            }
        }
        own_folders.append(&mut facets.folders);
        facets.folders = own_folders;
        facets
    }

    pub fn move_opened(&mut self, from: &str, to: &str) {
        if let Some(at) = self.opened.remove(from) {
            let kept = self.opened.entry(to.to_owned()).or_insert(at);
            *kept = at.max(*kept);
        }
    }

    pub fn reset_progress(&mut self, url: &str) {
        self.progress.remove(url);
        self.forget_history(url);
    }

    pub fn forget_history(&mut self, url: &str) {
        self.history.retain(|entry| entry != url);
        self.opened.remove(url);
    }

    pub fn clear_history(&mut self) {
        self.history.clear();
        self.opened.clear();
    }
}
