//! Writing chosen pages to a new folder or CBZ in reading order.
//!
//! Export never overwrites: it builds the result beside the destination and moves it into place
//! only when every page is written, so an interrupted export leaves nothing half-made.

use crate::{Error, Result, digest};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExportTarget {
    Folder(PathBuf),
    Cbz(PathBuf),
}

impl ExportTarget {
    pub fn path(&self) -> &Path {
        match self {
            Self::Folder(p) | Self::Cbz(p) => p,
        }
    }
}

/// One page to write: the stored bytes as they are, never re-encoded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExportItem {
    pub bytes: Vec<u8>,
    /// File extension without the dot, such as `png` for a result or the original's own.
    pub extension: String,
    /// Whether this page is a restoration result rather than the original.
    pub restored: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExportReport {
    pub path: PathBuf,
    pub pages: usize,
    pub restored: usize,
    pub bytes: u64,
    /// File names in reading order.
    pub names: Vec<String>,
    /// SHA-256 of the CBZ, for archives.
    pub sha256: Option<String>,
}

/// Name of page `index` (zero-based) out of `count`, padded so names sort in reading order.
pub fn page_name(index: usize, count: usize, extension: &str) -> String {
    let width = count.to_string().len().max(3);
    let ext = extension.trim_start_matches('.').to_ascii_lowercase();
    format!("{:0width$}.{ext}", index + 1)
}

fn check_extension(ext: &str) -> Result<()> {
    let ok = !ext.is_empty() && ext.len() <= 5 && ext.chars().all(|c| c.is_ascii_alphanumeric());
    if ok {
        Ok(())
    } else {
        Err(Error::Invalid(format!("unusable page extension {ext:?}")))
    }
}

/// Exports `count` pages, asking `page` for each one in order.
pub fn export(
    target: &ExportTarget,
    count: usize,
    mut page: impl FnMut(usize) -> Result<ExportItem>,
) -> Result<ExportReport> {
    if count == 0 {
        return Err(Error::Invalid("nothing to export".into()));
    }
    let dest = target.path();
    if dest.exists() {
        return Err(Error::Exists(dest.to_path_buf()));
    }
    let parent = dest
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    if !parent.is_dir() {
        return Err(Error::NotFound(parent.display().to_string()));
    }
    let mut names = Vec::with_capacity(count);
    let mut restored = 0;
    let mut bytes = 0u64;
    match target {
        ExportTarget::Folder(_) => {
            let tmp = tempfile::Builder::new()
                .prefix(".koma-export-")
                .tempdir_in(parent)?;
            for i in 0..count {
                let item = page(i)?;
                check_extension(&item.extension)?;
                let name = page_name(i, count, &item.extension);
                let mut f = fs::File::create_new(tmp.path().join(&name))?;
                f.write_all(&item.bytes)?;
                f.sync_all()?;
                bytes += item.bytes.len() as u64;
                restored += item.restored as usize;
                names.push(name);
            }
            let tmp = tmp.keep();
            if dest.exists() {
                let _ = fs::remove_dir_all(&tmp);
                return Err(Error::Exists(dest.to_path_buf()));
            }
            if let Err(e) = fs::rename(&tmp, dest) {
                let _ = fs::remove_dir_all(&tmp);
                return Err(e.into());
            }
            Ok(ExportReport {
                path: dest.to_path_buf(),
                pages: count,
                restored,
                bytes,
                names,
                sha256: None,
            })
        }
        ExportTarget::Cbz(_) => {
            let mut tmp = tempfile::Builder::new()
                .prefix(".koma-export-")
                .suffix(".cbz")
                .tempfile_in(parent)?;
            {
                let mut zip = zip::ZipWriter::new(tmp.as_file_mut());
                // Pages are already compressed pictures; storing keeps them byte for byte.
                let options = zip::write::SimpleFileOptions::default()
                    .compression_method(zip::CompressionMethod::Stored)
                    .large_file(false);
                for i in 0..count {
                    let item = page(i)?;
                    check_extension(&item.extension)?;
                    let name = page_name(i, count, &item.extension);
                    zip.start_file(name.as_str(), options)?;
                    zip.write_all(&item.bytes)?;
                    bytes += item.bytes.len() as u64;
                    restored += item.restored as usize;
                    names.push(name);
                }
                zip.finish()?;
            }
            tmp.as_file().sync_all()?;
            let archive = fs::read(tmp.path())?;
            let sha = digest(&archive);
            tmp.persist_noclobber(dest).map_err(|e| {
                if dest.exists() {
                    Error::Exists(dest.to_path_buf())
                } else {
                    Error::Io(e.error)
                }
            })?;
            Ok(ExportReport {
                path: dest.to_path_buf(),
                pages: count,
                restored,
                bytes,
                names,
                sha256: Some(sha),
            })
        }
    }
}
