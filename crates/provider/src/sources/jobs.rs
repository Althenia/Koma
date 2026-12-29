use super::*;
use std::{
    io::{Seek, SeekFrom},
    thread,
};

#[derive(Clone, Copy, Debug)]
pub enum Progress {
    Waiting,
    Total(u64),
    Paid,
    Bytes(u64),
    Verifying,
    Extracting,
}

enum Stage {
    New,
    Page(Url),
    File(Url),
    Verify(Url),
    Closed,
}

struct Partial {
    file: tempfile::NamedTempFile,
    _dir: tempfile::TempDir,
    stream: Option<ureq::BodyReader<'static>>,
    received: u64,
}

pub struct ArchiveJob {
    pub(super) listing: Listing,
    pub(super) index: usize,
    target: PathBuf,
    tags_in_zip: bool,
    stage: Stage,
    partial: Option<Partial>,
    pub(super) pages: Option<Gallery>,
    pub(super) warning: Option<String>,
}

impl Listing {
    pub fn job(self, index: usize, folder: &Path, tags_in_zip: bool) -> Result<ArchiveJob> {
        let item = self.offers.get(index).context("No such choice")?;
        let (id, _) = identity(&self.book)?;
        let extension = match &item.action {
            Action::Torrent(_, hash) => format!("{hash}.torrent"),
            Action::Issue(format) => format.to_string(),
            Action::Unlock { original: true, .. } | Action::Bot(_) => "original.zip".into(),
            Action::Unlock {
                original: false, ..
            } => "resampled.zip".into(),
            Action::Continue(_) => "session.zip".into(),
            Action::Invalidate | Action::Hath(_) => String::new(),
        };
        let target = folder.join(format!("{}-{id}-site.{extension}", self.book.site.host()));
        Ok(ArchiveJob {
            listing: self,
            index,
            target,
            tags_in_zip,
            stage: Stage::New,
            partial: None,
            pages: None,
            warning: None,
        })
    }
}

impl ArchiveJob {
    pub fn can_resume(&self) -> bool {
        !matches!(self.stage, Stage::Closed)
    }
    pub fn pages(&self) -> Option<&Gallery> {
        self.pages.as_ref()
    }

    fn start(&mut self, stop: &AtomicBool) -> Result<Option<Outcome>> {
        let list = &self.listing;
        let item = &list.offers[self.index];
        let site = list.book.site;
        let account = Some((site, list.scope));
        self.stage = Stage::Closed;
        ensure!(
            list.loaded.elapsed().as_secs() < 300,
            "Offer expired. Review the choices again."
        );
        if list.bot.is_none() {
            ensure!(
                auth(site)?.0 == list.scope,
                "Account changed. Refresh the choices."
            );
        }
        if !matches!(item.action, Action::Hath(_) | Action::Invalidate) {
            ensure!(
                !self.target.try_exists()?,
                "Site file already saved. Existing files are never replaced."
            );
            let folder = self.target.parent().context("Missing download directory")?;
            fs::create_dir_all(folder)?;
            let dir = tempfile::tempdir_in(folder)?;
            let ext = self
                .target
                .extension()
                .and_then(|s| s.to_str())
                .context("Missing file extension")?;
            let file = tempfile::Builder::new()
                .suffix(&format!(".{ext}"))
                .tempfile_in(dir.path())?;
            self.partial = Some(Partial {
                file,
                _dir: dir,
                stream: None,
                received: 0,
            });
        }
        if stop.load(Ordering::Acquire) {
            self.stage = Stage::New;
            bail!("Paused before authorization");
        }
        self.stage = match &item.action {
            Action::Bot(cost) => Stage::File(
                list.bot
                    .as_ref()
                    .context("Missing bot")?
                    .resolve(list, *cost, stop)?,
            ),
            Action::Issue(kind) => {
                let mut url = list.endpoint.clone();
                url.query_pairs_mut().append_pair("format", kind);
                let reply: Value = serde_json::from_str(&text(exchange(&url, account, Some(""))?)?)
                    .context("Invalid download reply")?;
                let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
                ensure!(
                    reply["expires_at"].as_u64().is_some_and(|v| v > now),
                    "Download link expired. Request a new one."
                );
                Stage::File(file_url(
                    site,
                    reply["url"].as_str().context("Missing download URL")?,
                    *kind == "torrent",
                )?)
            }
            Action::Torrent(url, _) => Stage::File(url.clone()),
            Action::Continue(page) => Stage::Page(page.clone()),
            action => {
                let (balance, fresh) =
                    quotes(site, &text(exchange(&list.endpoint, account, None)?)?)?;
                ensure!(
                    balance == list.balance
                        && fresh.contains(item)
                        && (!matches!(action, Action::Invalidate) || fresh == list.offers),
                    "Offer or session changed. Review current prices before authorizing."
                );
                let form = match action {
                    Action::Unlock { original: true, .. } => {
                        "dltype=org&dlcheck=Download+Original+Archive".into()
                    }
                    Action::Unlock {
                        original: false, ..
                    } => "dltype=res&dlcheck=Download+Resample+Archive".into(),
                    Action::Hath(res) => format!("hathdl_xres={res}"),
                    Action::Invalidate => "invalidate_sessions=1".into(),
                    _ => bail!("Invalid archive choice"),
                };
                if stop.load(Ordering::Acquire) {
                    self.stage = Stage::New;
                    bail!("Paused before authorization");
                }
                let raw = text(exchange(&list.endpoint, account, Some(&form))?)?;
                ensure!(
                    !raw.contains("do not have enough funds"),
                    "Insufficient funds for this archive."
                );
                let page = Html::parse_document(&raw);
                if !matches!(action, Action::Unlock { .. }) {
                    let result = field(page.root_element(), "#db > p");
                    let lower = result.to_ascii_lowercase();
                    let cancel = matches!(action, Action::Invalidate);
                    let success = lower == "request processed"
                        || if cancel {
                            lower.contains("session")
                                && (lower.contains("invalidated") || lower.contains("cancelled"))
                        } else {
                            lower.contains("queued")
                                || lower.contains("sent to")
                                || lower.contains("submitted")
                        };
                    let rejected = [
                        "not ",
                        "fail",
                        "error",
                        "reject",
                        "denied",
                        "cannot",
                        "unable",
                        "invalid request",
                        "insufficient",
                    ]
                    .iter()
                    .any(|s| lower.contains(s));
                    ensure!(
                        success && !rejected,
                        "Provider {} rejected or unconfirmed. Check the provider before submitting again.",
                        if cancel {
                            "cancellation"
                        } else {
                            "H@H submission"
                        }
                    );
                    return Ok(Some(Outcome::Provider(result.chars().take(350).collect())));
                }
                Stage::Page(continuation(site,&page)?.context("Unlock not confirmed. Refresh the existing archive session before authorizing again.")?)
            }
        };
        Ok(None)
    }

    fn close_if_expired<T>(&mut self, result: Result<T>) -> Result<T> {
        if result.as_ref().is_err_and(|error| error.is::<Expired>()) {
            self.stage = Stage::Closed;
        }
        result
    }

    pub fn run(
        &mut self,
        stop: &AtomicBool,
        workers: usize,
        remove: bool,
        mut progress: impl FnMut(Progress),
    ) -> Result<Outcome> {
        check(stop)?;
        ensure!(
            self.can_resume(),
            "Review this archive again before authorizing."
        );
        if !matches!(self.stage, Stage::New) {
            let site = self.listing.book.site;
            let scope = if let Some(bot) = &self.listing.bot {
                bot.current_scope(site)
            } else {
                auth(site).map(|(scope, _)| scope)
            };
            if !scope.is_ok_and(|scope| scope == self.listing.scope) {
                self.stage = Stage::Closed;
                bail!("Account changed. Refresh the choices.");
            }
        }
        progress(Progress::Waiting);
        check(stop)?;
        if matches!(self.stage, Stage::New) {
            if let Some(result) = self.start(stop)? {
                return Ok(result);
            }
            if matches!(
                self.listing.offers[self.index].action,
                Action::Unlock { .. } | Action::Bot(_)
            ) {
                progress(Progress::Paid);
            }
        }
        if let Stage::Page(page) = &self.stage {
            let link = download_link(self.listing.book.site, page, stop);
            self.stage = Stage::File(self.close_if_expired(link)?);
        }
        let torrent = self.target.extension().is_some_and(|s| s == "torrent");
        if let Stage::File(link) = &self.stage {
            check(stop)?;
            let link = link.clone();
            let body = match &self.partial {
                Some(partial) if partial.stream.is_some() => None,
                _ => {
                    let body = exchange(&link, None, None);
                    Some(self.close_if_expired(body)?)
                }
            };
            let partial = self.partial.as_mut().context("Missing temporary file")?;
            if let Some(body) = body {
                if let Some(total) = body.content_length() {
                    progress(Progress::Total(total));
                }
                partial.file.as_file_mut().set_len(0)?;
                partial.file.seek(SeekFrom::Start(0))?;
                partial.received = 0;
                partial.stream = Some(body.into_reader());
            }
            partial.receive(stop, torrent, &mut progress)?;
            self.stage = Stage::Verify(link);
        }
        check(stop)?;
        progress(Progress::Verifying);
        check(stop)?;
        let Stage::Verify(link) = &self.stage else {
            bail!("No download to verify");
        };
        let partial = self.partial.as_ref().context("Missing source file")?;
        partial.file.as_file().sync_all()?;
        let folder = self.target.parent().context("Missing download directory")?;
        let result = if torrent {
            let data = fs::read(partial.file.path())?;
            if !data.starts_with(b"d")
                || !data.ends_with(b"ee")
                || !data.windows(7).any(|s| s == b"4:infod")
            {
                self.stage = Stage::File(link.clone());
                bail!("Invalid torrent file");
            }
            Outcome::Torrent(self.target.clone())
        } else {
            let g = &self.listing.book;
            let mut book = match local::import(partial.file.path()) {
                Ok(book) if g.pages == 0 || g.pages == book.pages => book,
                result => {
                    self.stage = Stage::File(link.clone());
                    let reason = result
                        .err()
                        .map(|e| e.to_string())
                        .unwrap_or_else(|| "Incomplete archive".into());
                    bail!("Site archive rejected: {reason}. No pages published.");
                }
            };
            book.title = format!("{} · Site archive", g.title);
            book.tags.clone_from(&g.tags);
            let saved = fs::canonicalize(folder)?
                .join(self.target.file_name().context("Missing file name")?);
            let saved = saved.to_str().context("Unsupported file name")?;
            if workers > 0 && self.pages.is_none() {
                check(stop)?;
                progress(Progress::Extracting);
                match unpack(&book, folder, stop, workers) {
                    Ok(pages) => self.pages = Some(pages),
                    Err(e) if stop.load(Ordering::Acquire) => return Err(e),
                    Err(e) => {
                        self.warning = Some(format!("Archive retained. Extraction failed: {e}"))
                    }
                }
            }
            if remove && let Some(pages) = self.pages.take() {
                self.stage = Stage::Closed;
                self.partial.take();
                return Ok(Outcome::Pages(pages));
            }
            if self.tags_in_zip
                && let Err(error) = describe_archive(partial.file.reopen()?, g, book.pages)
            {
                self.stage = Stage::File(link.clone());
                return Err(error.context("Cannot write the tags into this archive"));
            }
            book.url = saved.into();
            book.cover.clone_from(&book.url);
            Outcome::Book(book)
        };
        if self.pages.is_none() {
            check(stop)?;
        }
        self.stage = Stage::Closed;
        let partial = self.partial.take().context("Missing temporary file")?;
        if let Err(e) = partial.file.persist_noclobber(&self.target) {
            if let Some(pages) = self.pages.take() {
                self.warning = Some(format!(
                    "Extracted, but the archive could not be saved: {}",
                    e.error
                ));
                return Ok(Outcome::Pages(pages));
            }
            return Err(e.error.into());
        }
        Ok(result)
    }
}

fn describe_archive(file: fs::File, book: &Gallery, pages: usize) -> Result<()> {
    let mut zip = zip::ZipWriter::new_append(file)?;
    let options =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    match zip.start_file(crate::archive::COMIC_INFO, options) {
        Err(zip::result::ZipError::InvalidArchive(_)) => {}
        started => {
            started?;
            let mut book = book.clone();
            book.pages = pages;
            zip.write_all(crate::archive::comic_info(&book).as_bytes())?;
        }
    }
    zip.finish()?.sync_all()?;
    Ok(())
}

impl Partial {
    fn receive(
        &mut self,
        stop: &AtomicBool,
        torrent: bool,
        progress: &mut impl FnMut(Progress),
    ) -> Result<()> {
        let limit = if torrent {
            8 * 1024 * 1024
        } else {
            2_u64 * 1024 * 1024 * 1024
        };
        let mut buf = vec![0; 64 * 1024];
        let mut last = self.received;
        loop {
            check(stop)?;
            let stream = self.stream.as_mut().context("Missing file stream")?;
            let n = match stream.read(&mut buf) {
                Ok(n) => n,
                Err(_) => {
                    self.stream = None;
                    bail!("Transfer interrupted. Retry the existing link without paying again.");
                }
            };
            if n == 0 {
                break;
            }
            if self.received + n as u64 > limit {
                self.stream = None;
                bail!("Site file exceeds the size limit");
            }
            if let Err(e) = self.file.write_all(&buf[..n]) {
                self.stream = None;
                return Err(e.into());
            }
            self.received += n as u64;
            if last == 0 || self.received - last >= 1024 * 1024 {
                last = self.received;
                progress(Progress::Bytes(last));
            }
        }
        self.stream = None;
        if last != self.received {
            progress(Progress::Bytes(self.received));
        }
        Ok(())
    }
}

pub(super) fn extract_pages(book: &Gallery, stop: &AtomicBool, workers: usize) -> Result<Gallery> {
    let source = Path::new(&book.url);
    ensure!(
        book.site == Site::Local && source.is_file(),
        "Choose a saved site archive"
    );
    unpack(
        book,
        source.parent().context("Missing download folder")?,
        stop,
        workers,
    )
}

fn unpack(book: &Gallery, folder: &Path, stop: &AtomicBool, workers: usize) -> Result<Gallery> {
    check(stop)?;
    let stage = tempfile::Builder::new()
        .prefix(".Extracted-")
        .tempdir_in(folder)?;
    let dir = stage.path();
    let workers = workers.clamp(1, 4).min(book.pages.max(1));
    thread::scope(|scope| -> Result<()> {
        let mut tasks = vec![];
        for i in 1..=workers {
            tasks.push(
                thread::Builder::new().spawn_scoped(scope, move || -> Result<()> {
                    for n in (i..=book.pages).step_by(workers) {
                        check(stop)?;
                        let bytes = local::read_page(book, n)
                            .with_context(|| format!("Unreadable page {n}"))?;
                        let ext = image::guess_format(&bytes)?.extensions_str()[0];
                        let mut file = fs::File::create_new(dir.join(format!("{n:05}.{ext}")))?;
                        file.write_all(&bytes)?;
                        file.sync_all()?;
                    }
                    Ok(())
                })?,
            );
        }
        for task in tasks {
            task.join()
                .map_err(|_| anyhow::anyhow!("Page extraction stopped"))??;
        }
        Ok(())
    })?;
    let mut extracted = local::import(dir)?;
    ensure!(extracted.pages == book.pages, "Incomplete extraction");
    extracted.title = format!("{} · Pages", book.title);
    extracted.tags.clone_from(&book.tags);
    let path = fs::canonicalize(folder)?.join(
        dir.file_name()
            .and_then(|s| s.to_str())
            .and_then(|s| s.strip_prefix('.'))
            .context("Invalid extraction path")?,
    );
    extracted.url = path.to_str().context("Invalid extraction path")?.into();
    extracted.cover.clone_from(&extracted.url);
    ensure!(!path.try_exists()?, "Extracted folder already exists");
    check(stop)?;
    fs::rename(dir, path)?;
    Ok(extracted)
}
