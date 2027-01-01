use crate::{CoverChoice, Gallery, Library};
use serde::{Deserialize, Serialize};

const FACES: usize = 4;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LocalBook {
    pub folders: Vec<String>,
    pub left_out: Vec<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Looked {
    pub at: i64,
    pub unread: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ImportBook {
    pub gallery: Gallery,
    pub local: LocalBook,
    pub cover: CoverChoice,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ImportJob {
    pub name: String,
    pub waiting: Vec<ImportBook>,
    pub failed: Vec<ImportBook>,
    pub faces: Vec<Gallery>,
    pub total: usize,
    pub skipped: usize,
    pub copy: bool,
    pub paused: bool,
    pub problem: String,
}

impl ImportJob {
    pub fn new(name: String, waiting: Vec<ImportBook>, skipped: usize, copy: bool) -> Self {
        Self {
            name,
            faces: waiting
                .iter()
                .take(FACES)
                .map(|book| book.gallery.clone())
                .collect(),
            total: waiting.len(),
            waiting,
            skipped,
            copy,
            ..Self::default()
        }
    }

    pub fn done(&self) -> usize {
        self.total - self.waiting.len() - self.failed.len()
    }

    pub fn try_again(&mut self) {
        self.waiting.append(&mut self.failed);
        self.paused = false;
        self.problem.clear();
    }
}

impl Library {
    pub fn next_import(&self) -> Option<(&ImportBook, bool)> {
        self.imports
            .iter()
            .filter(|job| !job.paused)
            .find_map(|job| Some((job.waiting.first()?, job.copy)))
    }

    pub fn finish_import(&mut self, url: &str, saved: Option<Gallery>) -> Option<ImportJob> {
        let at = self.imports.iter().position(|job| {
            job.waiting
                .first()
                .is_some_and(|book| book.gallery.url == url)
        })?;
        let job = &mut self.imports[at];
        let book = job.waiting.remove(0);
        if saved.is_none() {
            job.failed.push(book.clone());
        }
        let finished = job.waiting.is_empty().then(|| job.clone());
        if let Some(saved) = saved {
            self.add_local(book, saved);
        }
        if finished.as_ref().is_some_and(|job| job.failed.is_empty()) {
            self.imports.remove(at);
        }
        finished
    }

    fn add_local(&mut self, book: ImportBook, saved: Gallery) {
        let url = saved.url.clone();
        self.covers.insert(url.clone(), book.cover);
        match self.entries.iter_mut().find(|entry| entry.url == url) {
            Some(entry) => *entry = saved,
            None => self.entries.push(saved),
        }
        self.describe_local(url, book.local);
    }

    pub fn refresh_local(&mut self, url: &str, pages: usize, local: LocalBook, cover: CoverChoice) {
        let Some(entry) = self
            .entries
            .iter_mut()
            .find(|entry| entry.url == url && entry.url == entry.cover)
        else {
            return;
        };
        entry.pages = pages;
        self.move_marks(url, url, pages);
        self.covers.entry(url.to_owned()).or_insert(cover);
        if self.covers[url].page > pages {
            self.covers.insert(url.to_owned(), cover);
        }
        self.describe_local(url.to_owned(), local);
    }

    fn describe_local(&mut self, url: String, local: LocalBook) {
        if let Some(entry) = self.entries.iter().find(|entry| entry.url == url)
            && let Some(page) = self.progress.get_mut(&url)
        {
            *page = (*page).clamp(1, entry.pages.max(1));
        }
        if local == LocalBook::default() {
            self.local_books.remove(&url);
        } else {
            self.local_books.insert(url, local);
        }
    }

    pub fn remember_root(&mut self, path: &str, looked: Looked) {
        if !self.scan_roots.iter().any(|root| root == path) {
            self.scan_roots.push(path.to_owned());
        }
        self.looked.insert(path.to_owned(), looked);
    }

    pub fn forget_root(&mut self, path: &str) {
        self.scan_roots.retain(|root| root != path);
        self.looked.remove(path);
    }
}
