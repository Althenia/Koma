use super::*;
use std::{
    cell::Cell,
    collections::HashMap,
    time::{Duration, Instant, SystemTime},
};

pub(super) struct Revision {
    ticket: u64,
    size: u64,
    modified: SystemTime,
}
impl Revision {
    pub(super) fn open(path: &Path, ticket: u64) -> Result<Self> {
        let meta = path.symlink_metadata()?;
        ensure!(meta.is_file(), "The previous ZIP must be a regular file");
        Ok(Self {
            ticket,
            size: meta.len(),
            modified: meta.modified()?,
        })
    }
    pub(super) fn publish(&self, file: tempfile::NamedTempFile, target: &Path) -> Result<()> {
        let prior = target.with_extension(format!("previous-{:016x}.zip", self.ticket));
        let now = Self::open(target, self.ticket)?;
        ensure!(
            now.size == self.size && now.modified == self.modified,
            "ZIP changed during download. The new copy was not installed."
        );
        match fs::hard_link(target, &prior) {
            Ok(()) => {}
            Err(err) if err.kind() == ErrorKind::AlreadyExists => return Err(err.into()),
            Err(_) => {
                let mut saved =
                    tempfile::NamedTempFile::new_in(target.parent().context("Missing directory")?)?;
                let bytes = std::io::copy(&mut File::open(target)?, &mut saved)?;
                ensure!(bytes == self.size, "Previous ZIP changed");
                saved.as_file().sync_all()?;
                saved.persist_noclobber(&prior).map_err(|e| e.error)?;
            }
        }
        let now = Self::open(target, self.ticket)?;
        ensure!(
            now.size == self.size && now.modified == self.modified,
            "ZIP changed while saving the previous copy"
        );
        file.persist(target).map_err(|e| e.error)?;
        Ok(())
    }
}

thread_local! {static DEADLINE:Cell<Option<Instant>>=const {Cell::new(None)};}

pub fn transfer_deadline(connection: Duration) -> Result<Duration> {
    DEADLINE.with(|slot| match slot.get() {
        Some(until) => until
            .checked_duration_since(Instant::now())
            .map(|left| left.min(connection))
            .context("Image download timed out. Retry this page."),
        None => Ok(connection),
    })
}

fn limited<T>(seconds: u64, f: impl FnOnce() -> Result<T>) -> Result<T> {
    DEADLINE.with(|slot| {
        let previous = slot.replace(Some(
            Instant::now() + Duration::from_secs(if seconds == 0 { 30 } else { seconds.min(3600) }),
        ));
        let result = f();
        let timely = transfer_deadline(Duration::MAX);
        slot.set(previous);
        timely?;
        result
    })
}

pub fn run_download_with(
    job: &TransferRecord,
    control: &TransferControl,
    reuse: &[Option<usize>],
    mut fetch: impl FnMut(usize, bool) -> Result<Vec<u8>>,
    progress: impl FnMut(usize),
) -> TransferState {
    download(
        job,
        control,
        reuse,
        |n, original, out| Ok(out.write_all(&fetch(n, original)?)?),
        progress,
    )
}

fn download(
    job: &TransferRecord,
    control: &TransferControl,
    reuse: &[Option<usize>],
    mut fetch: impl FnMut(usize, bool, &mut File) -> Result<()>,
    progress: impl FnMut(usize),
) -> TransferState {
    let mut previous = None;
    let get = move |n: usize, out: &mut File| -> Result<()> {
        let mut copy = None;
        if let Some(repair) = job.plan.repair
            && repair != n
        {
            copy = Some((&job.gallery, n));
        } else if let Some(old) = &job.plan.previous
            && let Some(Some(index)) = reuse.get(n - 1)
        {
            copy = Some((old, *index));
        }
        if let Some((old, index)) = copy {
            let mut read = || -> Result<Vec<u8>> {
                ensure!(index > 0 && index <= old.pages, "Invalid previous page");
                if previous.is_none() {
                    previous = Some(open_zip(
                        File::open(archive_path(old, &job.folder)?)?,
                        old.pages,
                    )?);
                }
                zip_page(
                    previous.as_mut().context("Missing previous archive")?,
                    index,
                )
            };
            match read() {
                Ok(bytes) => return Ok(out.write_all(&bytes)?),
                Err(e) if job.plan.repair.is_some() => return Err(e),
                Err(_) => {}
            }
        }
        ensure!(control.reserve_image(), "Transfer stopped");
        limited(job.plan.timeout, || fetch(n, job.plan.original, out))?;
        out.rewind()?;
        let mut start = Vec::new();
        out.take(65_536).read_to_end(&mut start)?;
        ensure!(!start.is_empty(), "Empty image. Retry this page.");
        if job.plan.original && job.gallery.site == Site::Ex && image::guess_format(&start).is_err()
        {
            return Err(crate::gallery::refusal(&start));
        }
        Ok(())
    };
    transfer(job, control, get, progress, true)
        .unwrap_or_else(|error| TransferState::Failed(format!("{error:#}")))
}

fn page_hashes(g: &Gallery, html: &str, hashes: &mut HashMap<usize, String>) -> usize {
    let Ok((id, _)) = crate::gallery::identity(g) else {
        return 0;
    };
    let doc = Html::parse_document(html);
    let mut width = 0;
    for a in doc.select(&css("#gdt a[href]")) {
        let Ok(link) = crate::gallery::same_site(g.site, a.attr("href").unwrap_or_default()) else {
            continue;
        };
        let Some(path) = link.path().strip_prefix("/s/") else {
            continue;
        };
        let Some((_, last)) = path.split_once('/') else {
            continue;
        };
        let Some((gallery, page)) = last.split_once('-') else {
            continue;
        };
        let Ok(n) = page.parse::<usize>() else {
            continue;
        };
        if gallery.parse::<u64>() != Ok(id) || n == 0 || n > g.pages {
            continue;
        }
        width = width.max(n);
        if let Some(hash) = a
            .select(&css("[data-orghash]"))
            .find_map(|e| e.attr("data-orghash"))
            .filter(|s| hash_valid(s))
        {
            hashes.insert(n, hash.to_ascii_lowercase());
        }
    }
    width
}
fn hash_valid(hash: &str) -> bool {
    hash.len() == 40 && hash.bytes().all(|c| c.is_ascii_hexdigit())
}

fn matches(
    old: HashMap<usize, String>,
    new: HashMap<usize, String>,
    pages: usize,
) -> Vec<Option<usize>> {
    let by_hash = old
        .into_iter()
        .map(|(number, hash)| (hash, number))
        .collect::<HashMap<_, _>>();
    (1..=pages)
        .map(|n| new.get(&n).and_then(|hash| by_hash.get(hash).copied()))
        .collect()
}

pub fn reuse_pages(
    old: &Gallery,
    new: &Gallery,
    old_html: &[&str],
    new_html: &[&str],
) -> Vec<Option<usize>> {
    let collect = |g: &Gallery, pages: &[&str]| {
        let mut map = HashMap::new();
        for raw in pages {
            page_hashes(g, raw, &mut map);
        }
        map
    };
    matches(collect(old, old_html), collect(new, new_html), new.pages)
}

fn source_hash(g: &Gallery, n: usize) -> Result<String> {
    let link = crate::gallery::same_site(g.site, &page_link(g, n)?)?;
    let html = Html::parse_document(&request(g.site, link.path())?);
    html.select(&css("#i6 a[href]"))
        .find_map(|a| {
            let link = crate::gallery::same_site(g.site, a.attr("href")?).ok()?;
            link.query_pairs().find_map(|(key, value)| {
                (key == "f_shash" && hash_valid(&value)).then(|| value.to_ascii_lowercase())
            })
        })
        .context("Image hash unavailable")
}

fn lookup(g: &Gallery, job: &TransferRecord, control: &TransferControl) -> HashMap<usize, String> {
    let mut found = HashMap::new();
    let Ok((id, token)) = crate::gallery::identity(g) else {
        return found;
    };
    let base = format!("/g/{id}/{token}/");
    let mut offset = 0;
    let mut last = 0;
    while last < g.pages && control.interruption().is_none() {
        let path = if offset == 0 {
            base.clone()
        } else {
            format!("{base}?p={offset}")
        };
        let Ok(raw) = limited(job.plan.timeout, || request(g.site, &path)) else {
            break;
        };
        let through = page_hashes(g, &raw, &mut found);
        if through <= last {
            break;
        }
        last = through;
        offset += 1;
    }
    if job.plan.lookup_hashes {
        for n in 1..=g.pages {
            if control.interruption().is_some() {
                break;
            }
            if let std::collections::hash_map::Entry::Vacant(entry) = found.entry(n) {
                let Ok(hash) = limited(job.plan.timeout, || source_hash(g, n)) else {
                    break;
                };
                entry.insert(hash);
            }
        }
    }
    found
}

pub fn run_download(
    job: &TransferRecord,
    control: &TransferControl,
    progress: impl FnMut(usize),
) -> TransferState {
    crate::connection::until(control.stopped(), || fetch_book(job, control, progress))
}

fn fetch_book(
    job: &TransferRecord,
    control: &TransferControl,
    progress: impl FnMut(usize),
) -> TransferState {
    let reuse = if let Some(old) = &job.plan.previous {
        matches(
            lookup(old, job, control),
            lookup(&job.gallery, job, control),
            job.gallery.pages,
        )
    } else {
        vec![]
    };
    download(
        job,
        control,
        &reuse,
        |n, original, out| {
            if original {
                crate::gallery::original_into(&job.gallery, n, out)
            } else {
                crate::gallery::page_into(&job.gallery, n, out)
            }
        },
        progress,
    )
}

pub fn download_update(g: &Gallery) -> Result<Option<Gallery>> {
    crate::gallery::newer(g)
}

pub fn refresh_downloads_with(
    books: Vec<Gallery>,
    mut refresh: impl FnMut(&Gallery) -> Result<Gallery>,
) -> Vec<Gallery> {
    let mut seen = std::collections::HashSet::new();
    let mut result = vec![];
    for batch in books.chunks(25) {
        for g in batch {
            let Ok((id, token)) = crate::gallery::identity(g) else {
                continue;
            };
            if g.site != Site::Nh
                && (token.len() != 10 || !token.bytes().all(|b| b.is_ascii_hexdigit()))
            {
                continue;
            }
            if seen.insert((g.site, id, token))
                && let Ok(updated) = refresh(g)
                && updated.site == g.site
                && updated.url == g.url
            {
                result.push(updated);
            }
        }
    }
    result
}
