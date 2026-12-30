use super::*;
mod adoption;
mod comic;
mod downloads;
mod recovery;
pub use adoption::adopt_downloads;
pub(crate) use comic::{COMIC_INFO, comic_info};
pub use downloads::*;
pub use recovery::*;
use std::{
    fs::{self, File},
    io::{BufReader, BufWriter, ErrorKind, Read, Write},
    path::PathBuf,
};
use transport::Store;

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
    let described = usize::from(zip.index_for_name(COMIC_INFO).is_some());
    ensure!(
        pages > 0 && zip.len() == pages + described,
        "Incomplete archive"
    );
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

fn page_format(file: &mut File) -> Result<image::ImageFormat> {
    ensure!(file.metadata()?.len() <= MAX_IMAGE_BYTES, "Page too large");
    file.rewind()?;
    let format = validate_picture(BufReader::new(&mut *file))?;
    file.rewind()?;
    Ok(format)
}

fn decode_page(file: &mut File) -> Result<(image::ImageFormat, image::DynamicImage)> {
    let format = page_format(file)?;
    let picture = image::ImageReader::with_format(BufReader::new(file), format).decode()?;
    Ok((format, picture))
}

fn prepare_page(file: &mut File, png: bool) -> Result<image::ImageFormat> {
    let (format, picture) = decode_page(file)?;
    if !png || format != image::ImageFormat::WebP {
        return Ok(format);
    }
    file.clear()?;
    let mut out = BufWriter::new(&mut *file);
    picture.write_to(&mut out, image::ImageFormat::Png)?;
    out.flush()?;
    drop(out);
    ensure!(
        file.metadata()?.len() <= MAX_IMAGE_BYTES,
        "Converted page too large"
    );
    Ok(image::ImageFormat::Png)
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
    comic_info: Option<String>,
}

fn from_memory(
    mut fetch: impl FnMut(usize) -> Result<Vec<u8>>,
) -> impl FnMut(usize, &mut File) -> Result<()> {
    move |n, file| Ok(file.write_all(&fetch(n)?)?)
}

impl Export<'_> {
    fn write(
        &self,
        mut fetch: impl FnMut(usize, &mut File) -> Result<()>,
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
                    if decode_page(&mut File::open(&path)?).is_ok() {
                        progress(n)?;
                        continue;
                    }
                    fs::remove_file(&path)?;
                }
                let mut temp = tempfile::Builder::new()
                    .prefix("koma-")
                    .suffix(".part")
                    .tempfile_in(dir)?;
                fetch(n, temp.as_file_mut()).with_context(|| format!("Fetching page {n}"))?;
                prepare_page(temp.as_file_mut(), self.png)
                    .with_context(|| format!("Checking page {n}"))?;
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
        let mut page = tempfile::tempfile_in(folder)?;
        for n in 1..=self.pages {
            checkpoint(self.control)?;
            let format = if let Some(dir) = self.staging {
                let path = dir.join(format!("{n}.page"));
                ensure!(path.symlink_metadata()?.is_file(), "Invalid saved page");
                page = File::open(path)?;
                page_format(&mut page)?
            } else {
                page.clear()?;
                fetch(n, &mut page).with_context(|| format!("Fetching page {n}"))?;
                prepare_page(&mut page, self.png).with_context(|| format!("Checking page {n}"))?
            };
            page.rewind()?;
            zip.start_file(format!("{n:04}.{}", format.extensions_str()[0]), options)?;
            std::io::copy(&mut page, &mut zip)?;
            if self.staging.is_none() {
                progress(n)?;
            }
        }
        drop(fetch);
        if let Some(description) = &self.comic_info {
            zip.start_file(COMIC_INFO, options)?;
            zip.write_all(description.as_bytes())?;
        }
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
        comic_info: None,
    }
    .write(from_memory(fetch), progress)
}

pub fn archive(
    g: &Gallery,
    folder: &Path,
    png: bool,
    progress: impl FnMut(usize) -> Result<()>,
) -> Result<()> {
    archive_from_pages(g, folder, png, |n| page(g, n), progress)
}

/// Removes the pages and partial files a transfer left in its folder, then the folder unless
/// something else is in it.
///
/// On Windows another program, such as a virus scanner, can hold a removed file open or briefly
/// add a file of its own beside one of ours (seen as `2.PAGE.tmp`). So a folder that looks busy is
/// looked at again for up to two seconds, and once removed it is waited for until it is no
/// longer listed, which would otherwise block a retry that makes it again.
fn clear_staging(staging: &Path, pages: usize) -> Result<()> {
    use std::time::{Duration, Instant};
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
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
            let removed = match entry.file_type() {
                Ok(kind) if owned && kind.is_file() => fs::remove_file(entry.path()),
                Ok(_) => {
                    keep = true;
                    Ok(())
                }
                Err(e) => Err(e),
            };
            match removed {
                Err(e) if e.kind() != ErrorKind::NotFound => return Err(e.into()),
                _ => {}
            }
        }
        match fs::remove_dir(staging) {
            Ok(()) => break,
            Err(e) if e.kind() == ErrorKind::DirectoryNotEmpty => {
                if Instant::now() >= deadline {
                    return if keep { Ok(()) } else { Err(e.into()) };
                }
            }
            Err(e) => return Err(e.into()),
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    while Instant::now() < deadline
        && !matches!(fs::symlink_metadata(staging), Err(e) if e.kind() == ErrorKind::NotFound)
    {
        std::thread::sleep(Duration::from_millis(10));
    }
    Ok(())
}

fn transfer(
    job: &TransferRecord,
    control: &TransferControl,
    fetch: impl FnMut(usize, &mut File) -> Result<()>,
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
            comic_info: job.plan.tags_in_zip.then(|| comic_info(&job.gallery)),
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
    transfer(job, control, from_memory(fetch), progress, false)
        .unwrap_or_else(|error| TransferState::Failed(format!("{error:#}")))
}
