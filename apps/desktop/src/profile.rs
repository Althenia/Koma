use anyhow::{Context, Result, ensure};
use koma_domain::{CardTags, LIBRARY_SCHEMA, Layout, Library};
use serde_json::Value;
use std::{
    fs,
    io::{BufWriter, ErrorKind, Write},
    path::Path,
};
use tempfile::NamedTempFile;

#[cfg(target_os = "macos")]
pub use koma_provider::vault::{data_dir, data_dir_for};

#[cfg(windows)]
pub fn data_dir() -> std::path::PathBuf {
    std::path::PathBuf::from(
        std::env::var_os("LOCALAPPDATA").expect("Koma requires a Windows user profile"),
    )
    .join("Koma")
}

pub struct Profile;

struct Saved {
    library: Library,
    old: bool,
}

fn parse(data: &[u8]) -> Result<Saved> {
    let mut value: Value = serde_json::from_slice(data)?;
    let object = value.as_object_mut().context("Not a Koma library")?;
    let old = object
        .get("schema")
        .and_then(Value::as_u64)
        .is_none_or(|schema| schema < u64::from(LIBRARY_SCHEMA));
    if object.contains_key("dark") && !object.contains_key("manual_theme") {
        object.insert("manual_theme".into(), Value::Bool(true));
    }
    if let Some(list) = object.remove("list")
        && !object.contains_key("layout")
    {
        let layout = if list.as_bool().context("Unknown view")? {
            Layout::Detailed
        } else {
            Layout::Gallery
        };
        object.insert("layout".to_owned(), serde_json::to_value(layout)?);
    }
    if object.remove("show_tags") == Some(Value::Bool(false)) && !object.contains_key("card_tags") {
        object.insert("card_tags".into(), serde_json::to_value(CardTags::None)?);
    }
    let library = Library::from_saved(value)?;
    ensure!(
        library.schema <= LIBRARY_SCHEMA,
        "A newer Koma version saved this library"
    );
    Ok(Saved { library, old })
}

fn existing(path: &Path) -> Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(data) => Ok(Some(data)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

fn keep_old(path: &Path, data: &[u8]) -> Result<()> {
    let folder = path.parent().context("Missing profile folder")?;
    let mut number = 1;
    loop {
        let copy = folder.join(if number == 1 {
            "library-before-0.4.json".to_owned()
        } else {
            format!("library-before-0.4-{number}.json")
        });
        match existing(&copy)? {
            Some(kept) if kept == data => return Ok(()),
            Some(_) => number += 1,
            None => {
                let mut temp = NamedTempFile::new_in(folder)?;
                temp.write_all(data)?;
                temp.as_file().sync_all()?;
                match temp.persist_noclobber(&copy) {
                    Ok(_) => return Ok(()),
                    Err(e) if e.error.kind() == ErrorKind::AlreadyExists => {}
                    Err(e) => return Err(e.into()),
                }
            }
        }
    }
}

impl Profile {
    pub fn load(path: &Path) -> Result<Library> {
        existing(path)?.map_or_else(|| Ok(Library::default()), |data| Ok(parse(&data)?.library))
    }

    pub fn recover(path: &Path) -> Result<std::path::PathBuf> {
        let data = fs::read(path)?;
        if let Ok(value) = serde_json::from_slice::<Value>(&data) {
            ensure!(
                value
                    .get("schema")
                    .is_none_or(|v| v.as_u64().is_some_and(|n| n <= u64::from(LIBRARY_SCHEMA))),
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
        if let Some(data) = existing(path)?
            && parse(&data)?.old
        {
            keep_old(path, &data)?;
        }
        Self::replace(path, lib)
    }

    pub(crate) fn replace(path: &Path, lib: &Library) -> Result<()> {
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
