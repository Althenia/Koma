use koma_domain::{Gallery, Site};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

const SETTLED: Duration = Duration::from_secs(3);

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
    folders: HashMap<PathBuf, (Option<SystemTime>, bool)>,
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
            if self.folders.get(folder) != Some(&(modified, true)) {
                moved.insert(folder);
            }
            folders.insert(folder.to_owned(), (modified, settled));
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
