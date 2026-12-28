use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

pub fn save_page(
    folder: &Path,
    page: usize,
    id: u64,
    bytes: &[u8],
    extension: &str,
) -> std::io::Result<PathBuf> {
    fs::create_dir_all(folder)?;
    let mut temp = tempfile::NamedTempFile::new_in(folder)?;
    temp.write_all(bytes)?;
    temp.as_file().sync_all()?;
    let path = folder.join(format!("Page {page:04} - {id:016x}.{extension}"));
    if let Err(e) = temp.persist_noclobber(&path)
        && (e.error.kind() != std::io::ErrorKind::AlreadyExists
            || !path.symlink_metadata()?.is_file()
            || path.metadata()?.len() != bytes.len() as u64
            || fs::read(&path)? != bytes)
    {
        return Err(e.error);
    }
    Ok(path)
}
