//! Sign-ins and the app lock on macOS. They stay in files that only the user's
//! own account can read; the macOS Keychain is never asked.
use std::{
    collections::BTreeMap,
    fs::{self, Permissions},
    io::{ErrorKind, Write},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::Mutex,
};
use zeroize::{Zeroize, Zeroizing};

pub fn data_dir_for(home: &Path) -> PathBuf {
    home.join("Library")
        .join("Application Support")
        .join("Koma")
}

pub fn data_dir() -> PathBuf {
    data_dir_for(&PathBuf::from(
        std::env::var_os("HOME").expect("Koma requires a macOS user profile"),
    ))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    /// The file is there, but it holds no sign-ins Koma can read.
    Damaged,
    /// macOS refused to read or write the file.
    Unavailable,
}

pub fn read(path: &Path) -> Result<Option<Zeroizing<Vec<u8>>>, Fault> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(Zeroizing::new(bytes))),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(_) => Err(Fault::Unavailable),
    }
}

/// Replaces the file in one step, or removes it when there is nothing to keep.
pub fn replace(path: &Path, bytes: Option<&[u8]>) -> Result<(), Fault> {
    let Some(bytes) = bytes else {
        return match fs::remove_file(path) {
            Err(e) if e.kind() != ErrorKind::NotFound => Err(Fault::Unavailable),
            _ => Ok(()),
        };
    };
    let save = || -> std::io::Result<()> {
        let folder = path.parent().ok_or(ErrorKind::InvalidInput)?;
        fs::create_dir_all(folder)?;
        let mut file = tempfile::Builder::new()
            .permissions(Permissions::from_mode(0o600))
            .tempfile_in(folder)?;
        file.write_all(bytes)?;
        file.as_file().sync_all()?;
        file.persist(path)?;
        Ok(())
    };
    save().map_err(|_| Fault::Unavailable)
}

struct Entries(BTreeMap<String, String>);
impl Drop for Entries {
    fn drop(&mut self) {
        self.0.values_mut().for_each(Zeroize::zeroize);
    }
}

static CHANGES: Mutex<()> = Mutex::new(());

pub struct SignIns(PathBuf);

impl Default for SignIns {
    fn default() -> Self {
        Self::at(&data_dir())
    }
}

impl SignIns {
    pub fn at(folder: &Path) -> Self {
        Self(folder.join("sign-ins.json"))
    }

    fn entries(&self) -> Result<Entries, Fault> {
        read(&self.0)?.map_or_else(
            || Ok(Entries(BTreeMap::new())),
            |bytes| {
                serde_json::from_slice(&bytes)
                    .map(Entries)
                    .map_err(|_| Fault::Damaged)
            },
        )
    }

    pub fn get(&self, name: &str) -> Result<Option<Zeroizing<String>>, Fault> {
        Ok(self.entries()?.0.remove(name).map(Zeroizing::new))
    }

    /// Nothing in a damaged file can be used, so the next change replaces it.
    /// A file macOS will not open is left alone.
    pub fn set(&self, name: &str, secret: Option<&str>) -> Result<(), Fault> {
        let _change = CHANGES.lock().unwrap_or_else(|e| e.into_inner());
        let mut entries = match self.entries() {
            Err(Fault::Damaged) => Entries(BTreeMap::new()),
            found => found?,
        };
        let old = match secret {
            Some(secret) => entries.0.insert(name.to_owned(), secret.to_owned()),
            None => entries.0.remove(name),
        };
        drop(old.map(Zeroizing::new));
        if entries.0.is_empty() {
            return replace(&self.0, None);
        }
        let bytes = Zeroizing::new(serde_json::to_vec(&entries.0).map_err(|_| Fault::Unavailable)?);
        replace(&self.0, Some(&bytes))
    }
}
