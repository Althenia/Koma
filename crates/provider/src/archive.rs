use super::*;
mod downloads;
mod recovery;
pub use downloads::*;
pub use recovery::*;
use std::{
    fs::{self, File},
    io::{ErrorKind, Read, Write},
    path::PathBuf,
};

pub fn archive_path(g: &Gallery, folder: &Path) -> Result<PathBuf> {
    let url = Url::parse(&g.url)?;
    ensure!(
        g.site != Site::Local
            && url.host_str() == Some(g.site.host())
            && url.path().starts_with("/g/"),
        "Invalid gallery"
    );
    let id = url
        .path()
        .split('/')
        .nth(2)
        .context("Missing gallery ID")?
        .parse::<u64>()?;
    Ok(folder.join(format!("{}-{id}.zip", g.site.host())))
}

pub fn cleanup_part(g: &Gallery, folder: &Path) {
    if let Ok(target) = archive_path(g, folder) {
        let _ = fs::remove_file(target.with_extension("part"));
    }
}

fn read_image(file: impl Read) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    file.take(MAX_IMAGE_BYTES + 1).read_to_end(&mut bytes)?;
    ensure!((bytes.len() as u64) <= MAX_IMAGE_BYTES, "Page too large");
    Ok(bytes)
}

fn open_zip(file: File, pages: usize) -> Result<zip::ZipArchive<File>> {
    let zip = zip::ZipArchive::new(file)?;
    ensure!(pages > 0 && zip.len() == pages, "Incomplete archive");
    Ok(zip)
}

fn zip_page(zip: &mut zip::ZipArchive<File>, n: usize) -> Result<Vec<u8>> {
    let entry = zip.by_index(n - 1)?;
    let size = entry.size();
    ensure!(size <= MAX_IMAGE_BYTES, "Page too large");
    let name = entry.name().to_owned();
    let bytes = read_image(entry)?;
    ensure!(size == bytes.len() as u64, "Truncated archive page");
    let format = validate_image(&bytes)?;
    ensure!(
        format
            .extensions_str()
            .iter()
            .any(|ext| name == format!("{n:04}.{ext}")),
        "Unexpected archive entry on page {n}"
    );
    Ok(bytes)
}

pub fn read_page(g: &Gallery, n: usize, folder: &Path) -> Result<Vec<u8>> {
    if g.site == Site::Local {
        return crate::local::read_page(g, n);
    }
    let path = archive_path(g, folder)?;
    let file = match File::open(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => return page(g, n),
        file => file?,
    };
    zip_page(&mut open_zip(file, g.pages)?, n.max(1))
}

fn prepare_page(mut bytes: Vec<u8>, png: bool) -> Result<(Vec<u8>, image::ImageFormat)> {
    ensure!((bytes.len() as u64) <= MAX_IMAGE_BYTES, "Page too large");
    let mut format = validate_image(&bytes)?;
    let image = image::load_from_memory_with_format(&bytes, format)?;
    if png && format == image::ImageFormat::WebP {
        let mut out = Cursor::new(Vec::new());
        format = image::ImageFormat::Png;
        image.write_to(&mut out, format)?;
        bytes = out.into_inner();
        ensure!(
            (bytes.len() as u64) <= MAX_IMAGE_BYTES,
            "Converted page too large"
        );
    }
    Ok((bytes, format))
}

fn checkpoint(control: &TransferControl) -> Result<()> {
    ensure!(control.interruption().is_none(), "Transfer stopped");
    Ok(())
}

fn verify(file: File, pages: usize, control: &TransferControl, recovering: bool) -> Result<()> {
    let mut zip = open_zip(file, pages)?;
    for n in 1..=pages {
        checkpoint(control)?;
        let bytes = zip_page(&mut zip, n).with_context(|| format!("Checking page {n}"))?;
        if recovering {
            image::load_from_memory(&bytes)?;
        }
    }
    Ok(())
}

fn publication(ticket: u64) -> String {
    format!("Koma {ticket:016x}")
}

fn check_publication(path: &Path, job: &TransferRecord, ticket: u64) -> Result<()> {
    ensure!(path.symlink_metadata()?.is_file(), "Expected a regular ZIP");
    let zip = open_zip(File::open(path)?, job.gallery.pages)?;
    ensure!(
        zip.comment() == publication(ticket).as_bytes(),
        "This ZIP belongs to another download. Nothing was changed."
    );
    Ok(())
}

struct Export<'a> {
    target: &'a Path,
    pages: usize,
    png: bool,
    control: &'a TransferControl,
    staging: Option<&'a Path>,
    ticket: Option<u64>,
    replace: Option<Revision>,
}

impl Export<'_> {
    fn write(
        &self,
        mut fetch: impl FnMut(usize) -> Result<Vec<u8>>,
        mut progress: impl FnMut(usize) -> Result<()>,
    ) -> Result<()> {
        ensure!(self.pages > 0, "No pages");
        ensure!(
            self.replace.is_some() || !self.target.try_exists()?,
            "Archive already exists"
        );
        let folder = self
            .staging
            .unwrap_or(self.target.parent().context("Missing download folder")?);
        fs::create_dir_all(folder)?;
        progress(0)?;
        if let Some(dir) = self.staging {
            for n in 1..=self.pages {
                checkpoint(self.control)?;
                let path = dir.join(format!("{n}.page"));
                if path.try_exists()? {
                    ensure!(path.symlink_metadata()?.is_file(), "Invalid saved page");
                    if prepare_page(read_image(File::open(&path)?)?, self.png).is_ok() {
                        progress(n)?;
                        continue;
                    }
                    fs::remove_file(&path)?;
                }
                let bytes = fetch(n).with_context(|| format!("Fetching page {n}"))?;
                let (bytes, _) =
                    prepare_page(bytes, self.png).with_context(|| format!("Checking page {n}"))?;
                let mut temp = tempfile::Builder::new()
                    .prefix("koma-")
                    .suffix(".part")
                    .tempfile_in(dir)?;
                temp.write_all(&bytes)?;
                temp.as_file().sync_all()?;
                temp.persist_noclobber(path).map_err(|e| e.error)?;
                progress(n)?;
            }
        }
        let _slot = self.control.zip_slot().context("Transfer stopped")?;
        let mut part = tempfile::Builder::new()
            .prefix("koma-")
            .suffix(".part")
            .tempfile_in(folder)?;
        let mut zip = zip::ZipWriter::new(part.as_file_mut());
        if let Some(ticket) = self.ticket {
            zip.set_comment(publication(ticket));
        }
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        for n in 1..=self.pages {
            checkpoint(self.control)?;
            let (bytes, format) = if let Some(dir) = self.staging {
                let path = dir.join(format!("{n}.page"));
                ensure!(path.symlink_metadata()?.is_file(), "Invalid saved page");
                let bytes = read_image(File::open(path)?)?;
                let format = validate_image(&bytes)?;
                (bytes, format)
            } else {
                let bytes = fetch(n).with_context(|| format!("Fetching page {n}"))?;
                prepare_page(bytes, self.png).with_context(|| format!("Checking page {n}"))?
            };
            zip.start_file(format!("{n:04}.{}", format.extensions_str()[0]), options)?;
            zip.write_all(&bytes)?;
            if self.staging.is_none() {
                progress(n)?;
            }
        }
        drop(fetch);
        checkpoint(self.control)?;
        zip.finish()?.sync_all()?;
        verify(part.reopen()?, self.pages, self.control, false)?;
        ensure!(self.control.begin_publish(), "Transfer stopped");
        if let Some(revision) = &self.replace {
            revision.publish(part, self.target)?;
        } else {
            part.persist_noclobber(self.target).map_err(|e| e.error)?;
        }
        Ok(())
    }
}

pub fn archive_from_pages(
    g: &Gallery,
    folder: &Path,
    png: bool,
    fetch: impl FnMut(usize) -> Result<Vec<u8>>,
    progress: impl FnMut(usize) -> Result<()>,
) -> Result<()> {
    Export {
        target: &archive_path(g, folder)?,
        pages: g.pages,
        png,
        control: &TransferControl::default(),
        staging: None,
        ticket: None,
        replace: None,
    }
    .write(fetch, progress)
}

pub fn archive(
    g: &Gallery,
    folder: &Path,
    png: bool,
    progress: impl FnMut(usize) -> Result<()>,
) -> Result<()> {
    archive_from_pages(g, folder, png, |n| page(g, n), progress)
}

fn clear_staging(staging: &Path, pages: usize) -> Result<()> {
    let mut keep = false;
    for entry in fs::read_dir(staging)? {
        let entry = entry?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let page = name
            .strip_suffix(".page")
            .and_then(|n| n.parse::<usize>().ok());
        let owned = page.is_some_and(|n| (1..=pages).contains(&n))
            || (name.starts_with("koma-") && name.ends_with(".part"));
        if owned && entry.file_type()?.is_file() {
            fs::remove_file(entry.path())?;
        } else {
            keep = true;
        }
    }
    if !keep {
        fs::remove_dir(staging)?;
    }
    Ok(())
}

fn transfer(
    job: &TransferRecord,
    control: &TransferControl,
    fetch: impl FnMut(usize) -> Result<Vec<u8>>,
    mut progress: impl FnMut(usize),
    retain_failed: bool,
) -> Result<TransferState> {
    let target = archive_path(&job.gallery, &job.folder)?;
    let staging = target.with_extension(format!("{:016x}.koma.part", job.ticket));
    if staging.try_exists()? {
        ensure!(
            staging.symlink_metadata()?.is_dir(),
            "Invalid transfer folder"
        );
    }
    let result = if control.interruption().is_some() {
        checkpoint(control)
    } else if job.recovering
        && target.try_exists()?
        && check_publication(&target, job, job.ticket).is_ok()
    {
        verify(File::open(&target)?, job.gallery.pages, control, true).and_then(|()| {
            ensure!(control.begin_publish(), "Transfer stopped");
            Ok(())
        })
    } else {
        Export {
            target: &target,
            pages: job.gallery.pages,
            png: job.png,
            control,
            staging: Some(&staging),
            ticket: Some(job.ticket),
            replace: if job.plan.redo {
                let ticket = job
                    .plan
                    .published_ticket
                    .context("Cannot establish ownership of this ZIP. The file was kept.")?;
                check_publication(&target, job, ticket)?;
                Some(Revision::open(&target, job.ticket)?)
            } else {
                None
            },
        }
        .write(fetch, |n| {
            if n > job.done {
                progress(n);
            }
            Ok(())
        })
    };
    let stopped = control.interruption();
    if stopped != Some(TransferState::Paused)
        && (result.is_ok() || !retain_failed || stopped == Some(TransferState::Cancelled))
        && staging.try_exists()?
    {
        clear_staging(&staging, job.gallery.pages).context("Cannot clear incomplete pages")?;
    }
    if let Some(state) = stopped {
        return Ok(state);
    }
    result?;
    Ok(TransferState::Completed)
}

pub fn run_transfer(
    job: &TransferRecord,
    control: &TransferControl,
    fetch: impl FnMut(usize) -> Result<Vec<u8>>,
    progress: impl FnMut(usize),
) -> TransferState {
    transfer(job, control, fetch, progress, false)
        .unwrap_or_else(|error| TransferState::Failed(format!("{error:#}")))
}
