use crate::{Advanced, Query, SearchScope, Site};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct DetailOptions {
    pub columns: u8,
    pub japanese: bool,
    pub favorite_category: Option<usize>,
    pub tag_set: Option<u32>,
    pub published_first: Option<bool>,
}

impl DetailOptions {
    pub fn preview(&self, pages: usize, index: &str) -> Option<usize> {
        let n = index.trim().parse().ok()?;
        (1..=pages).contains(&n).then_some(n)
    }
    pub fn columns(&self) -> usize {
        match self.columns {
            2..=8 => usize::from(self.columns),
            _ => 4,
        }
    }
}

pub fn detail_search(site: Site, term: &str, uploader: bool) -> Option<(Query, Advanced)> {
    if site == Site::Local || site == Site::Nh && uploader {
        return None;
    }
    let mut text = term.trim().replace(['"', '\\', '$'], "");
    if !uploader {
        let mut title = text.as_str();
        for (start, end) in [('[', ']'), ('(', ')'), ('[', ']')] {
            if title.starts_with(start)
                && let Some((_, rest)) = title.split_once(end)
                && !rest.trim().is_empty()
            {
                title = rest.trim();
            }
        }
        let shortened = title.split(" [").next().unwrap_or(title).trim();
        if !shortened.is_empty() {
            text = shortened.to_owned();
        }
    }

    if !crate::public_text(&text) || text.trim().is_empty() {
        return None;
    }
    let scope = if site == Site::Nh {
        SearchScope::Anywhere
    } else if uploader {
        SearchScope::Uploader
    } else {
        SearchScope::Title
    };
    Some((
        Query {
            text,
            source: Some(site),
            ..Default::default()
        },
        Advanced {
            scope,
            ..Default::default()
        },
    ))
}
