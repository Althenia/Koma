use crate::{Gallery, Library, Query, Site, SortOrder};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum LocalOrder {
    #[default]
    Recent,
    Name,
    MostBooks,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ShelfBar {
    #[default]
    Off,
    Always,
    HideDown,
    HideUp,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ShelfScroll {
    Up,
    Down,
}

impl ShelfBar {
    pub fn visible_after(self, direction: Option<ShelfScroll>) -> bool {
        match self {
            Self::Off => false,
            Self::Always => true,
            Self::HideDown => direction != Some(ShelfScroll::Down),
            Self::HideUp => direction != Some(ShelfScroll::Up),
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ShelfOptions {
    pub bar: ShelfBar,
    pub waterfall_columns: usize,
    pub return_top: bool,
    pub prefetch: bool,
    pub split: bool,
    pub follow_aspect: bool,
    pub tall_split: bool,
    pub wide_split: bool,
    pub split_percent: u8,
    pub local_order: LocalOrder,
}

impl Default for ShelfOptions {
    fn default() -> Self {
        Self {
            bar: ShelfBar::default(),
            waterfall_columns: 0,
            return_top: true,
            prefetch: false,
            split: false,
            follow_aspect: false,
            tall_split: false,
            wide_split: true,
            split_percent: 50,
            local_order: LocalOrder::Recent,
        }
    }
}

impl ShelfOptions {
    pub fn columns(&self, fitting: usize) -> usize {
        match self.waterfall_columns {
            0 => fitting,
            n => n.min(fitting),
        }
        .max(1)
    }

    pub fn split_width(&self, available: f32, wide: bool) -> Option<f32> {
        let enabled = if !self.follow_aspect {
            self.split
        } else if wide {
            self.wide_split
        } else {
            self.tall_split
        };
        let usable = available - 32.;
        if !enabled || usable < 832. {
            return None;
        }
        let ratio = f32::from(self.split_percent.clamp(25, 75)) / 100.;
        Some((usable * ratio).round().clamp(416., usable - 416.))
    }
}

pub struct LocalGroup {
    pub name: String,
    pub count: usize,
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

#[derive(Default)]
pub struct HistoryPage {
    pub page: usize,
    pub pages: usize,
    pub unavailable: usize,
    pub items: Vec<usize>,
}

impl Library {
    pub fn local_groups(&self, query: &Query) -> Vec<LocalGroup> {
        let mut groups: Vec<LocalGroup> = Vec::new();
        let mut positions = HashMap::new();
        for book in self.entries.iter().rev() {
            let Some(name) = book.local_group() else {
                continue;
            };
            if self.blocking.gallery(book) || !book.matches_query(query) {
                continue;
            }
            let pos = *positions.entry(name).or_insert_with(|| {
                groups.push(LocalGroup {
                    name: name.to_owned(),
                    count: 0,
                });
                groups.len() - 1
            });
            groups[pos].count += 1;
        }
        match self.shelf_options.local_order {
            LocalOrder::Recent => (),
            LocalOrder::Name => groups.sort_by_cached_key(|group| group.name.to_lowercase()),
            LocalOrder::MostBooks => groups.sort_by_key(|group| std::cmp::Reverse(group.count)),
        }
        groups
    }

    pub fn history_page(&self, query: &Query, page: usize) -> HistoryPage {
        const SIZE: usize = 50;
        let by_url: HashMap<_, _> = self
            .entries
            .iter()
            .enumerate()
            .map(|(i, g)| (g.url.as_str(), i))
            .collect();
        let mut seen = HashSet::new();
        let mut matches: Vec<_> = self
            .history
            .iter()
            .filter(|url| seen.insert(url.as_str()))
            .map(|url| by_url.get(url.as_str()).copied())
            .filter(|i| match i {
                Some(i) => {
                    !self.blocking.gallery(&self.entries[*i])
                        && self.entries[*i].matches_query(query)
                }
                None => query.is_empty() && query.source.is_none(),
            })
            .collect();
        match self.sort {
            SortOrder::Recent => (),
            SortOrder::TitleAsc => {
                matches.sort_by_cached_key(|idx| idx.map(|i| self.entries[i].title.to_lowercase()))
            }
            SortOrder::PagesDesc => matches.sort_by_key(|idx| {
                idx.map(|i| {
                    (
                        std::cmp::Reverse(self.entries[i].pages),
                        &self.entries[i].title,
                    )
                })
            }),
        }
        let pages = matches.len().div_ceil(SIZE);
        let page = page.min(pages.saturating_sub(1));
        let mut result = HistoryPage {
            page,
            pages,
            ..Default::default()
        };
        for index in matches.into_iter().skip(page * SIZE).take(SIZE) {
            match index {
                Some(index) => result.items.push(index),
                None => result.unavailable += 1,
            }
        }
        result
    }

    pub fn forget_history(&mut self, url: &str) {
        self.history.retain(|entry| entry != url);
    }

    pub fn clear_history(&mut self) {
        self.history.clear();
    }
}
