use crate::{BlockRule, Gallery, Library, Query, QuickSearch, Site};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    mem,
};

pub const LIBRARY_SCHEMA: u32 = 2;

const OLD: &str = "https://e-hentai.org/g/";
const NEW: &str = "https://exhentai.org/g/";

pub(crate) fn exhentai_link(link: &str) -> Option<String> {
    link.strip_prefix(OLD).map(|rest| format!("{NEW}{rest}"))
}

pub fn move_to_exhentai(saved: &mut Value) -> bool {
    change("", saved)
}

fn change(key: &str, value: &mut Value) -> bool {
    match value {
        Value::String(text) => {
            let next = match key {
                "site" | "source" | "similar" => (text == "Eh").then(|| "Ex".to_owned()),
                "title" | "text" | "name" | "cover" => None,
                _ => exhentai_link(text),
            };
            let changed = next.is_some();
            if let Some(next) = next {
                *text = next;
            }
            changed
        }
        Value::Array(items) => {
            let mut changed = false;
            for item in items {
                changed |= change(key, item);
            }
            changed
        }
        Value::Object(fields) => {
            let mut changed = fields
                .iter_mut()
                .fold(false, |changed, (key, item)| change(key, item) || changed);
            let links: Vec<_> = fields
                .keys()
                .filter_map(|key| Some((key.clone(), exhentai_link(key)?)))
                .collect();
            for (old, new) in links {
                changed = true;
                if let Some(value) = fields.remove(&old)
                    && fields
                        .get(&new)
                        .is_none_or(|kept| kept.as_u64() < value.as_u64())
                {
                    fields.insert(new, value);
                }
            }
            changed
        }
        _ => false,
    }
}

fn keep_further_transfers(saved: &mut Value) {
    let Some(jobs) = saved.get_mut("transfers").and_then(Value::as_array_mut) else {
        return;
    };
    let mut best = HashMap::new();
    for (at, job) in jobs.iter().enumerate() {
        let Some(url) = job["gallery"]["url"].as_str() else {
            continue;
        };
        let link = exhentai_link(url);
        let rank = (
            job["state"] == "Completed",
            job["done"].as_u64(),
            link.is_none(),
        );
        let kept = best
            .entry(link.unwrap_or_else(|| url.to_owned()))
            .or_insert((rank, at));
        if rank > kept.0 {
            *kept = (rank, at);
        }
    }
    let kept: HashSet<_> = best.into_values().map(|(_, at)| at).collect();
    let mut at = 0;
    jobs.retain(|job| {
        let stays = kept.contains(&at) || !job["gallery"]["url"].is_string();
        at += 1;
        stays
    });
}

pub(crate) fn join_book(kept: &mut Gallery, other: Gallery) {
    kept.pages = kept.pages.max(other.pages);
    if kept.cover.is_empty() {
        kept.cover = other.cover;
    }
    for tag in other.tags {
        if !kept.tags.contains(&tag) {
            kept.tags.push(tag);
        }
    }
}

pub(crate) fn join_books(books: &mut Vec<Gallery>) {
    let mut places = HashMap::new();
    let mut joined: Vec<Gallery> = Vec::with_capacity(books.len());
    for book in mem::take(books) {
        let at = *places.entry(book.url.clone()).or_insert(joined.len());
        match joined.get_mut(at) {
            Some(kept) => join_book(kept, book),
            None => joined.push(book),
        }
    }
    *books = joined;
}

fn join_links(links: &mut Vec<String>) {
    let mut seen = HashSet::new();
    links.retain(|link| seen.insert(link.clone()));
}

pub(crate) fn join_queries(queries: &mut Vec<Query>) {
    let mut joined = Vec::with_capacity(queries.len());
    for query in mem::take(queries) {
        if !joined.contains(&query) {
            joined.push(query);
        }
    }
    *queries = joined;
}

pub(crate) fn join_quick_searches(searches: &mut Vec<QuickSearch>) {
    let mut joined: Vec<QuickSearch> = Vec::with_capacity(searches.len());
    for search in mem::take(searches) {
        match joined.iter_mut().find(|kept| kept.same_search(&search)) {
            Some(kept) => kept.tab |= search.tab,
            None => joined.push(search),
        }
    }
    *searches = joined;
}

pub(crate) fn join_rules(rules: &mut Vec<BlockRule>) {
    let mut joined: Vec<BlockRule> = Vec::with_capacity(rules.len());
    for rule in mem::take(rules) {
        match joined.iter_mut().find(|kept| kept.same_as(&rule)) {
            Some(kept) => kept.enabled |= rule.enabled,
            None => joined.push(rule),
        }
    }
    *rules = joined;
}

impl Library {
    pub fn from_saved(mut saved: Value) -> serde_json::Result<Self> {
        let current = saved["schema"]
            .as_u64()
            .is_some_and(|schema| schema >= u64::from(LIBRARY_SCHEMA));
        if current {
            return serde_json::from_value(saved);
        }
        keep_further_transfers(&mut saved);
        move_to_exhentai(&mut saved);
        let mut library: Self = serde_json::from_value(saved)?;
        library.join_duplicates();
        library.transfer_options.newest_group_first = false;
        library.schema = LIBRARY_SCHEMA;
        Ok(library)
    }

    fn join_duplicates(&mut self) {
        join_books(&mut self.entries);
        for links in [
            &mut self.favorites,
            &mut self.later,
            &mut self.history,
            &mut self.transfer_options.local_order,
        ] {
            join_links(links);
        }
        let mut filed = HashSet::new();
        for books in self.own_folder_links() {
            books.retain(|url| filed.insert(url.clone()));
        }
        join_queries(&mut self.searches);
        join_queries(&mut self.search_history);
        join_quick_searches(&mut self.quick_searches);
        join_rules(&mut self.blocking.rules);
        let mut seen = HashSet::new();
        self.transfer_options
            .archives
            .retain(|archive| seen.insert(archive.book.url.clone()));
    }

    pub fn rename_files(&mut self, moved: &HashMap<String, String>) {
        let rename = |path: &mut String| {
            if let Some(next) = moved.get(path) {
                path.clone_from(next);
            }
        };
        for book in self
            .entries
            .iter_mut()
            .chain(
                self.transfer_options
                    .archives
                    .iter_mut()
                    .map(|archive| &mut archive.book),
            )
            .filter(|book| book.site == Site::Local)
        {
            rename(&mut book.url);
            rename(&mut book.cover);
        }
        for links in [
            &mut self.favorites,
            &mut self.later,
            &mut self.history,
            &mut self.transfer_options.local_order,
        ] {
            links.iter_mut().for_each(rename);
        }
        for links in self.own_folder_links() {
            links.iter_mut().for_each(rename);
        }
        for (old, new) in moved {
            self.move_opened(old, new);
            self.move_marks(old, new, usize::MAX);
            if let Some(page) = self.progress.remove(old) {
                let kept = self.progress.entry(new.clone()).or_insert(page);
                *kept = page.max(*kept);
            }
            if let Some(cover) = self.covers.remove(old) {
                self.covers.entry(new.clone()).or_insert(cover);
            }
            if let Some(local) = self.local_books.remove(old) {
                self.local_books.entry(new.clone()).or_insert(local);
            }
            if self.transfer_options.hidden_local.remove(old) {
                self.transfer_options.hidden_local.insert(new.clone());
            }
        }
        self.join_duplicates();
    }
}
