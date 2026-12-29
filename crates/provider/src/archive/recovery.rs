use super::*;
use std::collections::HashSet;

const COMIC: &str =
    "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<ComicInfo><Publisher>Koma</Publisher>";

pub(super) fn escaped(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_control())
        .collect::<String>()
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}
fn comic(book: &Gallery) -> String {
    let tags = book
        .tags
        .iter()
        .filter(|t| t.kind != "local")
        .map(|t| escaped(&t.name))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "{COMIC}<Title>{}</Title><Writer>{}</Writer><PageCount>{}</PageCount><Tags>{tags}</Tags></ComicInfo>\n",
        escaped(&book.title),
        escaped(book.artist().unwrap_or_default()),
        book.pages
    )
}

fn metadata_target(record: &DownloadMetadata, folder: &Path) -> Result<PathBuf> {
    match record {
        DownloadMetadata::Gallery(job) => archive_path(&job.gallery, folder),
        DownloadMetadata::Archive(a) => {
            let (id, _) = crate::gallery::identity(&a.source)?;
            let name = Path::new(&a.book.url)
                .file_name()
                .and_then(|s| s.to_str())
                .context("Missing archive name")?;
            let prefix = format!("{}-{id}-site.", a.source.site.host());
            let suffix = name
                .strip_prefix(&prefix)
                .context("Archive source mismatch")?;
            ensure!(
                a.book.site == Site::Local
                    && matches!(
                        suffix,
                        "original.zip"
                            | "resampled.zip"
                            | "session.zip"
                            | "bot.zip"
                            | "zip"
                            | "cbz"
                    ),
                "Unsupported site archive"
            );
            Ok(folder.join(name))
        }
    }
}

fn beside(target: &Path, suffix: &str) -> PathBuf {
    let mut path = target.as_os_str().to_os_string();
    path.push(suffix);
    PathBuf::from(path)
}
fn read_record(path: &Path) -> Result<DownloadMetadata> {
    let meta = path.symlink_metadata()?;
    ensure!(
        meta.is_file() && meta.len() <= 4 * 1024 * 1024,
        "Invalid recovery record"
    );
    let mut saved = serde_json::from_reader(File::open(path)?.take(4 * 1024 * 1024))?;
    move_to_exhentai(&mut saved);
    let mut record = serde_json::from_value(saved)?;
    if let DownloadMetadata::Archive(archive) = &mut record
        && let Some(file) = adoption::exhentai_file(&archive.book.url)
    {
        archive.book.cover.clone_from(&file);
        archive.book.url = file;
    }
    Ok(record)
}
fn ours(path: &Path, target: &Path, json: bool) -> bool {
    if !path.symlink_metadata().is_ok_and(|m| m.is_file()) {
        return false;
    }
    if json {
        return read_record(path)
            .and_then(|record| {
                metadata_target(&record, target.parent().context("Invalid directory")?)
            })
            .is_ok_and(|p| p == target);
    }
    let mut prefix = vec![0; COMIC.len()];
    File::open(path)
        .and_then(|mut f| f.read_exact(&mut prefix))
        .is_ok()
        && prefix == COMIC.as_bytes()
}
fn write_record(target: &Path, json: bool, data: &[u8]) -> Result<()> {
    let path = beside(target, if json { ".koma.json" } else { ".ComicInfo.xml" });
    let mut temp = tempfile::NamedTempFile::new_in(target.parent().context("Missing directory")?)?;
    temp.write_all(data)?;
    temp.as_file().sync_all()?;
    if path.try_exists()? {
        ensure!(
            ours(&path, target, json),
            "A different metadata file is already here"
        );
        temp.persist(path).map_err(|e| e.error)?;
    } else {
        temp.persist_noclobber(path).map_err(|e| e.error)?;
    }
    Ok(())
}

pub fn save_download_metadata(record: &DownloadMetadata, folder: &Path) -> Result<()> {
    let target = metadata_target(record, folder)?;
    if let DownloadMetadata::Gallery(job) = record
        && job.state != TransferState::Completed
    {
        if !staging(job, folder)?.is_dir() || target.try_exists()? {
            return Ok(());
        }
    } else {
        ensure!(
            target.symlink_metadata()?.is_file(),
            "Missing saved archive"
        );
        write_record(&target, false, comic(record.book()).as_bytes())?;
    }
    write_record(&target, true, &serde_json::to_vec(record)?)
}

fn recover(path: &Path, folder: &Path) -> Result<DownloadMetadata> {
    let mut record = read_record(path)?;
    let target = metadata_target(&record, folder)?;
    ensure!(
        beside(&target, ".koma.json") == path && record.book().pages > 0,
        "Mismatched recovery record"
    );
    match &mut record {
        DownloadMetadata::Gallery(job) => {
            crate::gallery::identity(&job.gallery)?;
            job.folder = folder.to_owned();
            if job.state == TransferState::Completed {
                ensure!(target.symlink_metadata()?.is_file(), "Missing archive");
                if let Some(ticket) = job.plan.published_ticket {
                    check_publication(&target, job, ticket)?;
                }
                verify(
                    File::open(target)?,
                    job.gallery.pages,
                    &TransferControl::default(),
                    true,
                )?;
                job.done = job.gallery.pages;
                job.plan.previous = None;
                job.plan.redo = false;
                job.plan.repair = None;
            } else {
                ensure!(
                    staging(job, folder)?.symlink_metadata()?.is_dir(),
                    "Missing checkpoint"
                );
                job.state = TransferState::Paused;
                job.done = job.done.min(job.gallery.pages);
            }
        }
        DownloadMetadata::Archive(a) => {
            let saved = crate::local::import(&target)?;
            ensure!(saved.pages == a.book.pages, "Archive has changed");
            a.book.url = saved.url;
            a.book.cover = saved.cover;
        }
    }
    Ok(record)
}

pub fn recover_downloads(folder: &Path) -> Result<Vec<DownloadMetadata>> {
    let mut files = vec![];
    if !folder.try_exists()? {
        return Ok(vec![]);
    }
    adoption::rename_downloads(folder);
    for entry in fs::read_dir(folder)?.flatten() {
        if entry.file_name().to_string_lossy().ends_with(".koma.json") {
            files.push(entry.path());
        }
    }
    files.sort_unstable();
    Ok(files
        .iter()
        .filter_map(|path| recover(path, folder).ok())
        .collect())
}
fn staging(job: &TransferRecord, folder: &Path) -> Result<PathBuf> {
    Ok(
        archive_path(&job.gallery, folder)?
            .with_extension(format!("{:016x}.koma.part", job.ticket)),
    )
}

pub fn discard_download(job: &TransferRecord, folder: &Path) -> Result<()> {
    ensure!(
        !job.state.pending() && job.folder == folder,
        "Download still in use or moved"
    );
    let dir = staging(job, folder)?;
    if dir.try_exists()? {
        ensure!(dir.symlink_metadata()?.is_dir(), "Invalid checkpoint");
        clear_staging(&dir, job.gallery.pages)?;
    }
    let target = archive_path(&job.gallery, folder)?;
    if !target.try_exists()? {
        let path = beside(&target, ".koma.json");
        if ours(&path, &target, true) {
            fs::remove_file(path)?;
        }
    }
    Ok(())
}

#[derive(PartialEq)]
struct SavedFile {
    path: PathBuf,
    modified: std::time::SystemTime,
    #[cfg(unix)]
    identity: (u64, u64),
    #[cfg(windows)]
    created: u64,
    len: u64,
}
impl SavedFile {
    fn inspect(path: &Path) -> Result<Self> {
        let info = path.symlink_metadata()?;
        ensure!(info.is_file(), "Refusing to delete a link or folder");
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            ensure!(
                info.file_attributes() & 0x400 == 0,
                "Refusing to delete a reparse point"
            );
        }
        Ok(Self {
            path: fs::canonicalize(path)?,
            modified: info.modified()?,
            #[cfg(unix)]
            identity: {
                use std::os::unix::fs::MetadataExt;
                (info.dev(), info.ino())
            },
            #[cfg(windows)]
            created: std::os::windows::fs::MetadataExt::creation_time(&info),
            len: info.len(),
        })
    }
    fn unchanged(&self) -> Result<()> {
        ensure!(
            Self::inspect(&self.path)? == *self,
            "File changed after review. Nothing was deleted at this path."
        );
        Ok(())
    }
    fn remove(&self) -> Result<()> {
        self.unchanged()?;
        fs::remove_file(&self.path)?;
        Ok(())
    }
}

struct Removal {
    url: String,
    book: SavedFile,
    sidecars: Vec<SavedFile>,
}
impl Removal {
    fn review(record: &DownloadMetadata, folder: &Path) -> Result<Self> {
        let target = metadata_target(record, folder)?;
        let book = SavedFile::inspect(&target)?;
        match record {
            DownloadMetadata::Gallery(j) => {
                ensure!(
                    j.state == TransferState::Completed && j.folder == folder,
                    "Not a completed download in this folder"
                );
                check_publication(
                    &target,
                    j,
                    j.plan.published_ticket.context(
                        "Cannot establish ownership of this ZIP. Remove the task to keep the file.",
                    )?,
                )?;
            }
            DownloadMetadata::Archive(a) => {
                ensure!(
                    Path::new(&a.book.url) == book.path && a.book.cover == a.book.url,
                    "Archive moved"
                );
                ensure!(
                    crate::local::import(&book.path)?.pages == a.book.pages,
                    "Site archive was replaced"
                );
            }
        }
        let mut sidecars = vec![];
        for (json, ext) in [(true, ".koma.json"), (false, ".ComicInfo.xml")] {
            let path = beside(&target, ext);
            if ours(&path, &target, json) {
                sidecars.push(SavedFile::inspect(&path)?);
            }
        }
        Ok(Self {
            url: record.book().url.clone(),
            book,
            sidecars,
        })
    }
    fn delete(self) -> Result<()> {
        for sidecar in &self.sidecars {
            sidecar.unchanged()?;
        }
        self.book.remove()?;
        for sidecar in self.sidecars {
            sidecar.remove()?;
        }
        Ok(())
    }
}

pub struct DeletionPreview(Vec<Removal>);
impl DeletionPreview {
    pub fn paths(&self) -> impl ExactSizeIterator<Item = &Path> {
        self.0.iter().map(|entry| entry.book.path.as_path())
    }
    pub fn urls(&self) -> impl Iterator<Item = &str> {
        self.0.iter().map(|entry| entry.url.as_str())
    }
    pub fn delete(self) -> Vec<(String, Result<()>)> {
        self.0
            .into_iter()
            .map(|entry| (entry.url.clone(), entry.delete()))
            .collect()
    }
}
pub fn preview_deletion(records: &[DownloadMetadata], folder: &Path) -> Result<DeletionPreview> {
    ensure!(!records.is_empty(), "Select a file first");
    let mut seen = HashSet::new();
    let mut targets = vec![];
    for record in records {
        let entry = Removal::review(record, folder)?;
        ensure!(
            seen.insert(entry.book.path.clone()),
            "Multiple tasks refer to one file"
        );
        targets.push(entry);
    }
    Ok(DeletionPreview(targets))
}
pub fn delete_downloads(records: &[DownloadMetadata], folder: &Path) -> Vec<(String, Result<()>)> {
    records
        .iter()
        .map(|r| {
            (
                r.book().url.clone(),
                Removal::review(r, folder).and_then(Removal::delete),
            )
        })
        .collect()
}
