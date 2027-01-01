//! Koma-owned storage for the restoration runtime.
//!
//! ```text
//! <root>/state.json        active and previous set
//! <root>/downloads/        <sha256>.part while downloading
//! <root>/blobs/            verified model files by SHA-256, hard-linked into sets
//! <root>/sets/<id>/        installed sets: python, comfy, models, set.json, files.json
//! <root>/staging/<id>/     a set being installed; renamed into sets/ after its smoke test
//! <root>/work/             the runtime's input, output, temp, user and log folders
//! <root>/runtime.json      the process Koma started, for cleanup after a crash
//! ```
//!
//! Nothing outside `<root>` is written. Activation and rollback replace `state.json`
//! atomically, so an interrupted switch leaves the previous set in use.

use super::{
    fetch,
    install::{self, below},
    manifest::{Artifact, Feature, Manifest, Profile},
};
use serde::{Deserialize, Serialize};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Installed {
    /// Folder name below `sets/`.
    pub id: String,
    pub set: String,
    pub profile: String,
    pub serial: u64,
    pub features: Vec<Feature>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct State {
    pub active: Option<Installed>,
    pub previous: Option<Installed>,
    /// Sets whose smoke test failed; never activated again.
    #[serde(default)]
    pub refused: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct Store {
    root: PathBuf,
}

impl Store {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }
    pub fn downloads(&self) -> PathBuf {
        self.root.join("downloads")
    }
    pub fn blobs(&self) -> PathBuf {
        self.root.join("blobs")
    }
    pub fn sets(&self) -> PathBuf {
        self.root.join("sets")
    }
    pub fn staging(&self) -> PathBuf {
        self.root.join("staging")
    }
    pub fn work(&self) -> PathBuf {
        self.root.join("work")
    }
    pub fn set_dir(&self, id: &str) -> PathBuf {
        self.sets().join(id)
    }
    pub fn part(&self, artifact: &Artifact) -> PathBuf {
        self.downloads().join(format!("{}.part", artifact.sha256))
    }
    pub fn blob(&self, artifact: &Artifact) -> PathBuf {
        self.blobs().join(&artifact.sha256)
    }
    /// Where a downloaded archive or wheel waits until it is unpacked.
    pub fn download(&self, artifact: &Artifact) -> PathBuf {
        self.downloads().join(&artifact.sha256)
    }
    pub fn runtime_record(&self) -> PathBuf {
        self.root.join("runtime.json")
    }

    pub fn state(&self) -> State {
        install::read_small(&self.root.join("state.json"))
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    fn save_state(&self, state: &State) -> io::Result<()> {
        write_atomic(
            &self.root.join("state.json"),
            serde_json::to_vec_pretty(state)?.as_slice(),
        )
    }

    /// The active set, if its folder still holds a complete install.
    pub fn active(&self) -> Option<(Installed, Manifest)> {
        let active = self.state().active?;
        let manifest = self.set_manifest(&active.id)?;
        Some((active, manifest))
    }

    pub fn set_manifest(&self, id: &str) -> Option<Manifest> {
        install::read_small(&self.set_dir(id).join("set.json"))
            .and_then(|text| serde_json::from_str(&text).ok())
    }

    /// Marks a staged set complete and moves it into `sets/`.
    pub fn commit_staged(&self, id: &str, manifest: &Manifest) -> io::Result<PathBuf> {
        let staged = self.staging().join(id);
        let inventory = inventory(&staged)?;
        write_atomic(
            &staged.join(INVENTORY),
            serde_json::to_vec(&inventory)?.as_slice(),
        )?;
        write_atomic(
            &staged.join("set.json"),
            serde_json::to_vec_pretty(manifest)?.as_slice(),
        )?;
        fs::create_dir_all(self.sets())?;
        let target = self.set_dir(id);
        if target.exists() {
            remove_tree(&target)?;
        }
        fs::rename(&staged, &target)?;
        Ok(target)
    }

    /// Makes `installed` the active set and keeps the former one for rollback. The set
    /// before that is removed unless it is the new one.
    pub fn activate(&self, installed: Installed) -> io::Result<u64> {
        let mut state = self.state();
        let mut reclaimed = 0;
        if state.active.as_ref().is_some_and(|a| a.id == installed.id) {
            state.active = Some(installed);
            self.save_state(&state)?;
            return Ok(0);
        }
        let dropped = state.previous.take();
        state.previous = state.active.take();
        state.active = Some(installed);
        self.save_state(&state)?;
        if let Some(dropped) = dropped
            && state.active.as_ref().is_none_or(|a| a.id != dropped.id)
            && state.previous.as_ref().is_none_or(|p| p.id != dropped.id)
        {
            reclaimed += self.remove_set(&dropped.id)?;
        }
        Ok(reclaimed)
    }

    /// Switches back to the previous set. Returns it, or `None` when there is none.
    pub fn rollback(&self) -> io::Result<Option<Installed>> {
        let mut state = self.state();
        let Some(previous) = state.previous.take() else {
            return Ok(None);
        };
        if self.set_manifest(&previous.id).is_none() {
            self.save_state(&state)?;
            return Ok(None);
        }
        if let Some(bad) = state.active.take() {
            state.refused.push(bad.id.clone());
        }
        state.active = Some(previous.clone());
        self.save_state(&state)?;
        Ok(Some(previous))
    }

    /// Records a set whose smoke test failed and removes its staged files.
    pub fn refuse(&self, id: &str) -> io::Result<()> {
        let mut state = self.state();
        if !state.refused.iter().any(|r| r == id) {
            state.refused.push(id.to_owned());
        }
        self.save_state(&state)?;
        let staged = self.staging().join(id);
        if staged.exists() {
            remove_tree(&staged)?;
        }
        Ok(())
    }

    pub fn remove_set(&self, id: &str) -> io::Result<u64> {
        let dir = self.set_dir(id);
        if !dir.exists() {
            return Ok(0);
        }
        let before = self.usage();
        remove_tree(&dir)?;
        self.collect()?;
        Ok(before.saturating_sub(self.usage()))
    }

    /// Deletes blobs no installed set links to, leftover staging folders and finished
    /// archives. Returns the bytes freed.
    pub fn collect(&self) -> io::Result<u64> {
        let before = self.usage();
        let state = self.state();
        let keep: Vec<String> = [state.active, state.previous]
            .into_iter()
            .flatten()
            .map(|s| s.id)
            .collect();
        let mut wanted = std::collections::HashSet::new();
        for id in &keep {
            if let Some(manifest) = self.set_manifest(id) {
                for profile in &manifest.profiles {
                    for model in profile.model_files() {
                        wanted.insert(model.artifact.sha256.clone());
                    }
                }
            }
        }
        if let Ok(entries) = fs::read_dir(self.blobs()) {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if !wanted.contains(&name) {
                    fs::remove_file(entry.path())?;
                }
            }
        }
        if let Ok(entries) = fs::read_dir(self.sets()) {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if !keep.contains(&name) {
                    remove_tree(&entry.path())?;
                }
            }
        }
        Ok(before.saturating_sub(self.usage()))
    }

    /// Removes downloaded archives and wheels once a set is installed from them.
    pub fn clear_downloads(&self, keep_parts: bool) -> io::Result<()> {
        if let Ok(entries) = fs::read_dir(self.downloads()) {
            for entry in entries.flatten() {
                let part = entry.file_name().to_string_lossy().ends_with(".part");
                if !(keep_parts && part) {
                    fs::remove_file(entry.path())?;
                }
            }
        }
        Ok(())
    }

    /// Bytes Koma's runtime occupies, counting hard-linked models once.
    pub fn usage(&self) -> u64 {
        install::size(&self.root)
    }

    /// Removes everything below the root. Returns the bytes freed.
    pub fn remove_all(&self) -> io::Result<u64> {
        let before = self.usage();
        for folder in ["sets", "staging", "blobs", "downloads", "work"] {
            let path = self.root.join(folder);
            if path.exists() {
                remove_tree(&path)?;
            }
        }
        for file in [
            "state.json",
            "runtime.json",
            "remote.json",
            "remote.json.sig",
        ] {
            let _ = fs::remove_file(self.root.join(file));
        }
        Ok(before.saturating_sub(self.usage()))
    }

    /// Copies a file the person already has into the blob store if it matches one of the
    /// profile's model files. Returns the matched name.
    pub fn import(&self, file: &Path, profile: &Profile) -> io::Result<Option<String>> {
        let size = fs::metadata(file)?.len();
        let candidates: Vec<_> = profile
            .model_files()
            .map(|m| &m.artifact)
            .filter(|a| a.size == size)
            .collect();
        if candidates.is_empty() {
            return Ok(None);
        }
        let sum = fetch::sha256_file(file)?;
        let Some(artifact) = candidates.into_iter().find(|a| a.sha256 == sum) else {
            return Ok(None);
        };
        let target = self.blob(artifact);
        if fetch::intact(&target, artifact) {
            return Ok(Some(artifact.name.clone()));
        }
        fs::create_dir_all(self.blobs())?;
        let partial = target.with_extension("import");
        fs::copy(file, &partial)?;
        if !fetch::intact(&partial, artifact) {
            let _ = fs::remove_file(&partial);
            return Ok(None);
        }
        fs::rename(&partial, &target)?;
        Ok(Some(artifact.name.clone()))
    }

    /// Links a feature's verified model blobs into an installed or staged set folder.
    pub fn link_models(
        &self,
        set: &Path,
        profile: &Profile,
        features: &[Feature],
    ) -> io::Result<()> {
        let models = set.join("models");
        for model in profile.models_for(features) {
            install::place(&self.blob(&model.artifact), &below(&models, &model.dest)?)?;
        }
        if features.contains(&Feature::DiffusionCream) {
            // Also works when adding the workflow to a set installed by an older Koma.
            write_atomic(
                &models.join("cream.yaml"),
                b"cream:\n  checkpoints: checkpoints\n  controlnet: controlnet\n",
            )?;
        }
        Ok(())
    }

    /// Installed files of set `id` that are missing or changed since it was installed,
    /// relative to the set. Models are checked by [`Store::damaged_models`].
    pub fn damaged_files(&self, id: &str) -> io::Result<Vec<String>> {
        let set = self.set_dir(id);
        let Ok(text) = fs::read_to_string(set.join(INVENTORY)) else {
            return Ok(Vec::new());
        };
        let recorded: std::collections::BTreeMap<String, (u64, String)> =
            serde_json::from_str(&text)?;
        let mut damaged = Vec::new();
        for (relative, (size, sha256)) in recorded {
            let path = below(&set, &relative)?;
            let intact = fs::metadata(&path).is_ok_and(|m| m.is_file() && m.len() == size)
                && fetch::sha256_file(&path).is_ok_and(|sum| sum == sha256);
            if !intact {
                damaged.push(relative);
            }
        }
        Ok(damaged)
    }

    /// Model files of `features` whose blob or set copy is missing or doesn't match the
    /// manifest. Returns their manifest names.
    pub fn damaged_models(&self, id: &str, profile: &Profile, features: &[Feature]) -> Vec<String> {
        let models = self.set_dir(id).join("models");
        profile
            .models_for(features)
            .filter(|model| {
                let linked = below(&models, &model.dest).ok();
                !fetch::intact(&self.blob(&model.artifact), &model.artifact)
                    || !linked.is_some_and(|path| fetch::intact(&path, &model.artifact))
            })
            .map(|model| model.artifact.name.clone())
            .collect()
    }

    /// Deletes a damaged model's blob and set copy so the next install fetches it again.
    pub fn discard_model(&self, id: &str, profile: &Profile, name: &str) -> io::Result<()> {
        for model in profile.model_files().filter(|m| m.artifact.name == name) {
            let _ = fs::remove_file(self.blob(&model.artifact));
            let _ = fs::remove_file(self.part(&model.artifact));
            let linked = below(&self.set_dir(id).join("models"), &model.dest)?;
            let _ = fs::remove_file(linked);
        }
        Ok(())
    }

    /// Deletes interrupted staging folders and the runtime's scratch files.
    pub fn tidy(&self) -> io::Result<()> {
        if self.staging().exists() {
            remove_tree(&self.staging())?;
        }
        for folder in ["input", "output", "temp"] {
            let path = self.work().join(folder);
            if path.exists() {
                remove_tree(&path)?;
            }
        }
        Ok(())
    }
}

pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let folder = path
        .parent()
        .ok_or_else(|| io::Error::other(format!("{} has no parent folder", path.display())))?;
    fs::create_dir_all(folder)?;
    let mut file = tempfile::NamedTempFile::new_in(folder)?;
    io::Write::write_all(&mut file, bytes)?;
    file.as_file().sync_all()?;
    file.persist(path).map_err(|e| e.error)?;
    Ok(())
}

/// Copies a finished `produced` file to `output` so that `output` never holds a partial
/// file: the bytes go to `<output>.part` first, reach the disk, then take its name.
pub fn publish(produced: &Path, output: &Path) -> io::Result<()> {
    let staged = output.with_extension("png.part");
    fs::copy(produced, &staged)?;
    // Flushing needs a handle with write access on Windows.
    fs::OpenOptions::new()
        .write(true)
        .open(&staged)
        .and_then(|f| f.sync_all())?;
    fs::rename(&staged, output)
}

/// Removes a folder tree without following links out of it.
pub fn remove_tree(path: &Path) -> io::Result<()> {
    match fs::remove_dir_all(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

/// The record of a set's own files, written when it is installed.
const INVENTORY: &str = "files.json";

/// Size and SHA-256 of every file below `set` except models (checked against the
/// manifest), Python caches and the records themselves.
fn inventory(set: &Path) -> io::Result<std::collections::BTreeMap<String, (u64, String)>> {
    let mut files = std::collections::BTreeMap::new();
    let mut pending = vec![set.to_path_buf()];
    while let Some(folder) = pending.pop() {
        for entry in fs::read_dir(&folder)? {
            let entry = entry?;
            let path = entry.path();
            let kind = entry.file_type()?;
            let relative = path
                .strip_prefix(set)
                .map_err(io::Error::other)?
                .to_string_lossy()
                .replace('\\', "/");
            if kind.is_dir() {
                if relative != "models" && entry.file_name() != "__pycache__" {
                    pending.push(path);
                }
            } else if kind.is_file()
                && !matches!(relative.as_str(), "set.json" | INVENTORY)
                && path.extension().is_none_or(|e| e != "pyc")
            {
                let size = entry.metadata()?.len();
                files.insert(relative, (size, fetch::sha256_file(&path)?));
            }
        }
    }
    Ok(files)
}
