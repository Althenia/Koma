//! Restoration results on disk.
//!
//! Results live in their own folder, never next to the originals, which the store never opens
//! for writing. Each result is written to a temporary file, flushed and renamed into place before
//! the index mentions it, so a crash leaves either no result or a complete one. Accepted results
//! are kept; previews can be evicted under a disk limit, oldest use first.

use crate::{Error, Layout, PageId, Raster, Result, VariantKey, digest};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

const INDEX: &str = "index.json";
const VARIANTS: &str = "variants";
const TEMP: &str = "tmp";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Kind {
    /// Made to look at; may be evicted.
    Preview,
    /// Chosen by a person; never evicted.
    Accepted,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    /// [`VariantKey::id`].
    pub id: String,
    pub key: VariantKey,
    pub kind: Kind,
    /// Size of the stored file in bytes.
    pub bytes: u64,
    pub width: u32,
    pub height: u32,
    pub layout: Layout,
    /// SHA-256 of the stored file.
    pub sha256: String,
    /// Logical time of the last commit or read, for eviction order.
    pub used: u64,
}

impl Entry {
    pub fn page(&self) -> &PageId {
        &self.key.page
    }
}

/// Space given back by a cleanup, measured from the files actually removed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reclaim {
    pub files: usize,
    pub bytes: u64,
}

impl Reclaim {
    fn add(&mut self, other: Reclaim) {
        self.files += other.files;
        self.bytes += other.bytes;
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    pub accepted: u64,
    pub previews: u64,
    pub files: usize,
}

impl Usage {
    pub fn total(&self) -> u64 {
        self.accepted + self.previews
    }
}

/// What opening a store had to repair after an interruption.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Opened {
    /// Half-written temporary files removed.
    pub temporary: usize,
    /// Index entries whose file was missing or damaged, dropped.
    pub dropped: usize,
    /// Result files the index did not know, removed.
    pub orphans: usize,
    pub reclaimed: Reclaim,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Index {
    entries: BTreeMap<String, Entry>,
    clock: u64,
    limit: Option<u64>,
}

#[derive(Debug)]
pub struct Store {
    root: PathBuf,
    index: Index,
}

/// Writes `bytes` to `path` through a flushed temporary file in the same folder.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(dir)?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    tmp.write_all(bytes)?;
    tmp.as_file().sync_all()?;
    tmp.persist(path)?;
    sync_dir(dir);
    Ok(())
}

fn sync_dir(dir: &Path) {
    #[cfg(unix)]
    if let Ok(d) = fs::File::open(dir) {
        let _ = d.sync_all();
    }
    #[cfg(not(unix))]
    let _ = dir;
}

fn remove(path: &Path) -> Reclaim {
    let bytes = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    match fs::remove_file(path) {
        Ok(()) => Reclaim { files: 1, bytes },
        Err(_) => Reclaim::default(),
    }
}

impl Store {
    /// Opens (or creates) a store and repairs anything an interruption left behind.
    pub fn open(root: &Path) -> Result<(Self, Opened)> {
        fs::create_dir_all(root.join(VARIANTS))?;
        fs::create_dir_all(root.join(TEMP))?;
        let index: Index = match fs::read(root.join(INDEX)) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_default(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Index::default(),
            Err(e) => return Err(e.into()),
        };
        let mut store = Store {
            root: root.to_path_buf(),
            index,
        };
        let mut opened = Opened::default();
        for e in fs::read_dir(root.join(TEMP))?.flatten() {
            let r = remove(&e.path());
            opened.temporary += r.files;
            opened.reclaimed.add(r);
        }
        let ids: Vec<String> = store.index.entries.keys().cloned().collect();
        for id in ids {
            let path = store.path(&id);
            let entry = &store.index.entries[&id];
            // Size is checked here; the digest is checked on every read.
            let intact = fs::metadata(&path).is_ok_and(|m| m.len() == entry.bytes);
            if !intact {
                opened.reclaimed.add(remove(&path));
                store.index.entries.remove(&id);
                opened.dropped += 1;
            }
        }
        for e in fs::read_dir(root.join(VARIANTS))?.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            let known = name
                .strip_suffix(".png")
                .is_some_and(|id| store.index.entries.contains_key(id));
            if !known {
                let r = remove(&e.path());
                opened.orphans += r.files;
                opened.reclaimed.add(r);
            }
        }
        if opened != Opened::default() || !root.join(INDEX).exists() {
            store.save()?;
        }
        Ok((store, opened))
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn save(&self) -> Result<()> {
        write_atomic(&self.root.join(INDEX), &serde_json::to_vec(&self.index)?)
    }

    fn tick(&mut self) -> u64 {
        self.index.clock += 1;
        self.index.clock
    }

    pub fn path(&self, id: &str) -> PathBuf {
        self.root.join(VARIANTS).join(format!("{id}.png"))
    }

    pub fn get(&self, id: &str) -> Option<&Entry> {
        self.index.entries.get(id)
    }

    pub fn entries(&self) -> impl Iterator<Item = &Entry> {
        self.index.entries.values()
    }

    pub fn for_page<'a>(&'a self, page: &'a PageId) -> impl Iterator<Item = &'a Entry> + 'a {
        self.entries().filter(move |e| e.page() == page)
    }

    /// The accepted result for a page, if a person chose one.
    pub fn accepted(&self, page: &PageId) -> Option<&Entry> {
        self.entries()
            .filter(|e| e.page() == page && e.kind == Kind::Accepted)
            .max_by_key(|e| e.used)
    }

    /// Stores a result. Committing the same key again keeps the first file, and an
    /// [`Kind::Accepted`] commit upgrades an existing preview.
    pub fn commit(&mut self, key: &VariantKey, raster: &Raster, kind: Kind) -> Result<Entry> {
        if raster.width == 0
            || raster.height == 0
            || raster.data.len()
                != raster.width as usize * raster.height as usize * raster.channels()
        {
            return Err(Error::Invalid(
                "result has no pixels or a wrong buffer size".into(),
            ));
        }
        let id = key.id();
        if self.index.entries.contains_key(&id) {
            let used = self.tick();
            let e = self.index.entries.get_mut(&id).expect("present");
            if kind == Kind::Accepted {
                e.kind = Kind::Accepted;
            }
            e.used = used;
            let e = e.clone();
            self.save()?;
            return Ok(e);
        }
        let png = raster.encode_png()?;
        // Validate what will be stored by decoding it back.
        let check = Raster::decode(&png)?;
        if check.width != raster.width || check.height != raster.height || check.data != raster.data
        {
            return Err(Error::Corrupt(
                "encoded result does not decode to the same pixels".into(),
            ));
        }
        let mut tmp = tempfile::NamedTempFile::new_in(self.root.join(TEMP))?;
        tmp.write_all(&png)?;
        tmp.as_file().sync_all()?;
        let path = self.path(&id);
        tmp.persist(&path)?;
        sync_dir(&self.root.join(VARIANTS));
        let used = self.tick();
        let entry = Entry {
            id: id.clone(),
            key: key.clone(),
            kind,
            bytes: png.len() as u64,
            width: raster.width,
            height: raster.height,
            layout: raster.layout,
            sha256: digest(&png),
            used,
        };
        self.index.entries.insert(id.clone(), entry.clone());
        if let Err(e) = self.save() {
            self.index.entries.remove(&id);
            let _ = fs::remove_file(&path);
            return Err(e);
        }
        self.enforce_keeping(Some(&id))?;
        Ok(entry)
    }

    /// Reads a result back, checking it against its recorded digest.
    pub fn read(&mut self, id: &str) -> Result<Raster> {
        let entry = self
            .get(id)
            .ok_or_else(|| Error::NotFound(format!("result {id}")))?
            .clone();
        let bytes = fs::read(self.path(id))?;
        if digest(&bytes) != entry.sha256 {
            return Err(Error::Corrupt(format!(
                "result {id} does not match its digest"
            )));
        }
        let used = self.tick();
        if let Some(e) = self.index.entries.get_mut(id) {
            e.used = used;
        }
        self.save()?;
        Raster::decode(&bytes)
    }

    /// Keep a reviewed group in a single index write, never replacing a chosen page.
    pub fn accept_previews(&mut self, ids: &[String]) -> Result<()> {
        let mut pages = std::collections::HashSet::new();
        for id in ids {
            let entry = self.get(id).ok_or_else(|| Error::NotFound(id.clone()))?;
            if !pages.insert(entry.page()) || self.accepted(entry.page()).is_some() {
                return Err(Error::Invalid("page already has a chosen version".into()));
            }
        }
        for id in ids {
            if let Some(e) = self.index.entries.get_mut(id) {
                e.kind = Kind::Accepted;
            }
        }
        if let Err(error) = self.save() {
            for id in ids {
                if let Some(e) = self.index.entries.get_mut(id) {
                    e.kind = Kind::Preview;
                }
            }
            return Err(error);
        }
        Ok(())
    }

    /// Keeps a preview for good.
    pub fn accept(&mut self, id: &str) -> Result<()> {
        let e = self
            .index
            .entries
            .get_mut(id)
            .ok_or_else(|| Error::NotFound(format!("result {id}")))?;
        e.kind = Kind::Accepted;
        self.save()
    }

    /// Turns an accepted result back into an evictable preview.
    pub fn unaccept(&mut self, id: &str) -> Result<()> {
        let e = self
            .index
            .entries
            .get_mut(id)
            .ok_or_else(|| Error::NotFound(format!("result {id}")))?;
        e.kind = Kind::Preview;
        self.save()
    }

    /// Deletes one result.
    pub fn discard(&mut self, id: &str) -> Result<Reclaim> {
        if self.index.entries.remove(id).is_none() {
            return Ok(Reclaim::default());
        }
        let r = remove(&self.path(id));
        self.save()?;
        Ok(r)
    }

    fn discard_where(
        &mut self,
        keep: Option<&str>,
        pred: impl Fn(&Entry) -> bool,
    ) -> Result<Reclaim> {
        let ids: Vec<String> = self
            .index
            .entries
            .values()
            .filter(|e| pred(e) && Some(e.id.as_str()) != keep)
            .map(|e| e.id.clone())
            .collect();
        let mut reclaim = Reclaim::default();
        for id in &ids {
            self.index.entries.remove(id);
            reclaim.add(remove(&self.path(id)));
        }
        if !ids.is_empty() {
            self.save()?;
        }
        Ok(reclaim)
    }

    /// Returns a whole book to its originals by removing all its results.
    pub fn revert_book(&mut self, book: &str) -> Result<Reclaim> {
        self.discard_where(None, |e| e.page().book == book)
    }

    /// Removes every preview, keeping accepted results.
    pub fn clear_previews(&mut self) -> Result<Reclaim> {
        self.discard_where(None, |e| e.kind == Kind::Preview)
    }

    /// Removes results made from a page whose original no longer has digest `source`.
    pub fn drop_changed_source(&mut self, page: &PageId, source: &str) -> Result<Reclaim> {
        self.discard_where(None, |e| e.page() == page && e.key.source != source)
    }

    pub fn usage(&self) -> Usage {
        let mut u = Usage::default();
        for e in self.entries() {
            match e.kind {
                Kind::Accepted => u.accepted += e.bytes,
                Kind::Preview => u.previews += e.bytes,
            }
            u.files += 1;
        }
        u
    }

    pub fn limit(&self) -> Option<u64> {
        self.index.limit
    }

    /// Sets the disk limit and evicts previews to meet it.
    pub fn set_limit(&mut self, limit: Option<u64>) -> Result<Reclaim> {
        self.index.limit = limit;
        self.save()?;
        self.enforce_keeping(None)
    }

    /// Evicts least recently used previews until usage is within the limit. Accepted results
    /// stay even when they alone exceed it.
    pub fn enforce_limit(&mut self) -> Result<Reclaim> {
        self.enforce_keeping(None)
    }

    fn enforce_keeping(&mut self, keep: Option<&str>) -> Result<Reclaim> {
        let Some(limit) = self.index.limit else {
            return Ok(Reclaim::default());
        };
        let mut total = self.usage().total();
        if total <= limit {
            return Ok(Reclaim::default());
        }
        let mut previews: Vec<(u64, String, u64)> = self
            .entries()
            .filter(|e| e.kind == Kind::Preview && Some(e.id.as_str()) != keep)
            .map(|e| (e.used, e.id.clone(), e.bytes))
            .collect();
        previews.sort();
        let mut chosen = Vec::new();
        for (_, id, bytes) in previews {
            if total <= limit {
                break;
            }
            total = total.saturating_sub(bytes);
            chosen.push(id);
        }
        self.discard_where(keep, |e| chosen.contains(&e.id))
    }
}
