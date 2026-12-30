use crate::Library;
use serde::{Deserialize, Serialize};

/// A folder people make themselves. A book sits in at most one of them.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct OwnFolder {
    pub name: String,
    pub books: Vec<String>,
}

/// Which folder the Library shows: one of your own, or one an import named.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum FolderId {
    Own(String),
    Imported(String),
}

impl From<&str> for FolderId {
    fn from(name: &str) -> Self {
        Self::Imported(name.to_owned())
    }
}

impl From<String> for FolderId {
    fn from(name: String) -> Self {
        Self::Imported(name)
    }
}

impl FolderId {
    pub fn name(&self) -> &str {
        match self {
            Self::Own(name) | Self::Imported(name) => name,
        }
    }
}

pub const FOLDER_NAME_LIMIT: usize = 80;

const NO_NAME: &str = "Enter a name for the folder.";
const TAKEN: &str = "Another folder already has this name.";
const LONG: &str = "Use at most 80 characters for the name.";
const GONE: &str = "This folder is no longer there.";
const NOT_KEPT: &str = "This book is not in your library.";

impl Library {
    fn own_folder(&self, name: &str) -> Option<usize> {
        self.own_folders
            .iter()
            .position(|folder| folder.name.to_lowercase() == name.to_lowercase())
    }

    fn folder_name(&self, name: &str, keep: Option<usize>) -> Result<String, &'static str> {
        let name = name.trim();
        if name.is_empty() {
            return Err(NO_NAME);
        }
        if name.chars().count() > FOLDER_NAME_LIMIT {
            return Err(LONG);
        }
        let lower = name.to_lowercase();
        let own = self.own_folder(name).is_some_and(|at| Some(at) != keep);
        let imported = self
            .entries
            .iter()
            .filter_map(|book| book.local_group())
            .any(|group| !group.is_empty() && group.to_lowercase() == lower);
        if own || imported {
            return Err(TAKEN);
        }
        Ok(name.to_owned())
    }

    /// Makes an empty folder, newest first, and gives back the name it took.
    pub fn create_folder(&mut self, name: &str) -> Result<String, &'static str> {
        let name = self.folder_name(name, None)?;
        self.own_folders.insert(
            0,
            OwnFolder {
                name: name.clone(),
                books: vec![],
            },
        );
        Ok(name)
    }

    pub fn rename_folder(&mut self, from: &str, to: &str) -> Result<String, &'static str> {
        let at = self.own_folder(from).ok_or(GONE)?;
        let name = self.folder_name(to, Some(at))?;
        self.own_folders[at].name.clone_from(&name);
        Ok(name)
    }

    /// Takes the folder away. Its books stay in the library.
    pub fn remove_folder(&mut self, name: &str) -> bool {
        let Some(at) = self.own_folder(name) else {
            return false;
        };
        self.own_folders.remove(at);
        true
    }

    /// Puts a book in a folder and out of the one it was in. False when it was there already.
    pub fn file_book(&mut self, url: &str, folder: &str) -> Result<bool, &'static str> {
        let at = self.own_folder(folder).ok_or(GONE)?;
        if !self.entries.iter().any(|book| book.url == url) {
            return Err(NOT_KEPT);
        }
        if self.own_folders[at].books.iter().any(|book| book == url) {
            return Ok(false);
        }
        self.unfile_book(url);
        self.own_folders[at].books.insert(0, url.to_owned());
        Ok(true)
    }

    /// Takes a book out of its folder and names the folder it left.
    pub fn unfile_book(&mut self, url: &str) -> Option<String> {
        let mut left = None;
        for folder in &mut self.own_folders {
            let before = folder.books.len();
            folder.books.retain(|book| book != url);
            if folder.books.len() != before {
                left = Some(folder.name.clone());
            }
        }
        left
    }

    pub fn folder_of(&self, url: &str) -> Option<&str> {
        self.own_folders
            .iter()
            .find(|folder| folder.books.iter().any(|book| book == url))
            .map(|folder| folder.name.as_str())
    }

    pub(crate) fn own_folder_links(&mut self) -> impl Iterator<Item = &mut Vec<String>> {
        self.own_folders.iter_mut().map(|folder| &mut folder.books)
    }
}
