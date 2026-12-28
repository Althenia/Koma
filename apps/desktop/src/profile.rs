use anyhow::{Context, Result, ensure};
use koma_domain::{Layout, Library};
use serde_json::Value;
use std::{
    fs,
    io::{BufWriter, ErrorKind, Write},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

#[cfg(target_os = "macos")]
pub fn data_dir_for(home: &Path) -> PathBuf {
    home.join("Library")
        .join("Application Support")
        .join("Koma")
}

#[cfg(target_os = "macos")]
pub fn data_dir() -> PathBuf {
    data_dir_for(&PathBuf::from(
        std::env::var_os("HOME").expect("Koma requires a macOS user profile"),
    ))
}

#[cfg(windows)]
pub fn data_dir() -> PathBuf {
    PathBuf::from(std::env::var_os("LOCALAPPDATA").expect("Koma requires a Windows user profile"))
        .join("Koma")
}

pub struct Profile;

impl Profile {
    pub fn load(path: &Path) -> Result<Library> {
        let data = match fs::read(path) {
            Ok(data) => data,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Library::default()),
            Err(e) => return Err(e.into()),
        };
        let mut value: Value = serde_json::from_slice(&data)?;
        let object = value.as_object_mut().context("Not a Koma library")?;
        if object.contains_key("dark") && !object.contains_key("manual_theme") {
            object.insert("manual_theme".into(), Value::Bool(true));
        }
        if let Some(legacy) = object.remove("list")
            && !object.contains_key("layout")
        {
            let layout = if legacy.as_bool().context("Unknown view")? {
                Layout::List
            } else {
                Layout::Grid
            };
            object.insert("layout".to_owned(), serde_json::to_value(layout)?);
        }
        let mut library: Library = serde_json::from_value(value)?;
        ensure!(
            library.schema <= 1,
            "A newer Koma version saved this library"
        );
        library.schema = 1;
        library.startup = library.startup.min(7);
        Ok(library)
    }

    pub fn recover(path: &Path) -> Result<std::path::PathBuf> {
        let data = fs::read(path)?;
        if let Ok(value) = serde_json::from_slice::<Value>(&data) {
            ensure!(
                value
                    .get("schema")
                    .is_none_or(|v| v.as_u64().is_some_and(|n| n <= 1)),
                "Unsupported schema"
            );
        }
        ensure!(
            Self::load(path).is_err(),
            "Refusing to replace a readable library"
        );
        let parent = path.parent().context("Missing profile folder")?;
        let mut file = tempfile::Builder::new()
            .prefix("library-damaged-")
            .suffix(".json")
            .tempfile_in(parent)?;
        file.write_all(&data)?;
        file.as_file().sync_all()?;
        let (_, backup) = file.keep()?;
        ensure!(
            fs::read(path)? == data && fs::read(&backup)? == data,
            "The file changed during recovery"
        );
        fs::remove_file(path)?;
        Ok(backup)
    }

    pub fn save(path: &Path, lib: &Library) -> Result<()> {
        if path.try_exists()? {
            Self::load(path)?;
        }
        let folder = path.parent().context("Missing profile folder")?;
        fs::create_dir_all(folder)?;
        let mut temp = NamedTempFile::new_in(folder)?;
        let mut out = BufWriter::new(&mut temp);
        serde_json::to_writer(&mut out, lib)?;
        out.flush()?;
        drop(out);
        temp.as_file().sync_all()?;
        temp.persist(path)?;
        Ok(())
    }
}
