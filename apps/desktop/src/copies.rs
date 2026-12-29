use koma_domain::{Gallery, Site};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

const SETTLED: Duration = Duration::from_secs(3);

#[cfg(windows)]
mod names;

pub type BookPlaces = (String, Vec<PathBuf>);

#[derive(Default)]
pub struct Copies {
    folder: PathBuf,
    known: HashMap<String, String>,
}

impl Copies {
    pub fn changed<'a>(
        &mut self,
        folder: &Path,
        books: impl Iterator<Item = &'a Gallery>,
        places: impl Fn(&Gallery) -> Vec<PathBuf>,
    ) -> Vec<BookPlaces> {
        if self.folder != folder {
            self.folder = folder.to_owned();
            self.known.clear();
        }
        let mut changed = Vec::new();
        for book in books {
            let source = if book.site == Site::Local {
                book.cover.as_str()
            } else {
                ""
            };
            if self
                .known
                .get(&book.url)
                .is_none_or(|known| known != source)
            {
                self.known.insert(book.url.clone(), source.to_owned());
                changed.push((book.url.clone(), places(book)));
            }
        }
        changed
    }
}

#[derive(Default)]
pub struct Watch {
    books: HashMap<String, Vec<PathBuf>>,
    folders: HashMap<PathBuf, Folder>,
}

#[derive(Default)]
struct Folder {
    modified: Option<SystemTime>,
    settled: bool,
    #[cfg(windows)]
    names: Option<names::Changes>,
}

impl Folder {
    fn unchanged(&self, modified: Option<SystemTime>) -> bool {
        // Two changes can share a Windows file timestamp, even after the
        // previous check considered the folder settled.
        #[cfg(windows)]
        if self.names.as_ref().is_some_and(names::Changes::signaled) {
            return false;
        }
        self.settled && self.modified == modified
    }
}

impl Watch {
    pub fn check(
        &mut self,
        changed: Vec<BookPlaces>,
        now: SystemTime,
        exists: impl Fn(&Path) -> bool,
    ) -> Vec<(String, bool)> {
        let due: HashSet<String> = changed.iter().map(|(url, _)| url.clone()).collect();
        self.books.extend(changed);
        let parents: HashSet<&Path> = self
            .books
            .values()
            .flatten()
            .filter_map(|path| path.parent())
            .collect();
        let mut folders = HashMap::new();
        let mut moved = HashSet::new();
        for folder in parents {
            let modified = fs::metadata(folder).and_then(|meta| meta.modified()).ok();
            let settled = modified
                .is_none_or(|time| now.duration_since(time).is_ok_and(|age| age >= SETTLED));
            let mut state = self.folders.remove(folder).unwrap_or_default();
            if !state.unchanged(modified) {
                moved.insert(folder);
                #[cfg(windows)]
                {
                    // Arm before probing the books, so a concurrent edit is
                    // visible at the next check. Missing folders use metadata.
                    state.names = modified.and_then(|_| names::Changes::watch(folder));
                }
            }
            state.modified = modified;
            state.settled = settled;
            folders.insert(folder.to_owned(), state);
        }
        let found = self
            .books
            .iter()
            .filter(|(url, paths)| {
                due.contains(*url)
                    || paths
                        .iter()
                        .filter_map(|path| path.parent())
                        .any(|folder| moved.contains(folder))
            })
            .map(|(url, paths)| (url.clone(), paths.iter().any(|path| exists(path))))
            .collect();
        self.folders = folders;
        found
    }
}
