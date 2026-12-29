use crate::{
    display::{Displayed, Side, displayed},
    pictures::Pictures,
    queue::Job,
};
use anyhow::Result;
use koma_domain::{CoverChoice, CoverPart, Gallery, Site};
use koma_provider::{self as net, connection::ReadControl};
use std::{
    fs,
    path::{Path, PathBuf},
    time::SystemTime,
};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Key {
    pub url: String,
    pub page: usize,
    pub side: Side,
}

impl Key {
    pub fn new(g: &Gallery, page: usize, side: Side) -> Self {
        Self {
            url: g.url.clone(),
            page,
            side,
        }
    }

    pub fn full_page_outside(&self, url: &str, pages: &[usize]) -> bool {
        self.side == Side::Page && (self.url != url || !pages.contains(&self.page))
    }
}

pub struct Load {
    pub book: Gallery,
    pub page: usize,
    pub side: Side,
    pub cover: CoverChoice,
    pub folder: PathBuf,
    pub control: ReadControl,
}

pub struct Loaded {
    pub picture: Displayed,
    pub original_bytes: usize,
}

impl Job for Load {
    fn stop(&self) {
        self.control.cancel();
    }
}

fn version(path: &Path) -> Option<String> {
    let meta = fs::metadata(path).ok()?;
    let modified = meta.modified().ok()?;
    let since = modified.duration_since(SystemTime::UNIX_EPOCH).ok()?;
    Some(format!("{} {}", since.as_nanos(), meta.len()))
}

fn decode(bytes: Vec<u8>, side: Side, part: CoverPart) -> Result<Loaded> {
    Ok(Loaded {
        original_bytes: bytes.len(),
        picture: displayed(bytes, side, part)?,
    })
}

fn saved(pictures: &Pictures, address: &str, side: Side) -> Option<Loaded> {
    let picture = decode(pictures.load(address)?, side, CoverPart::Whole);
    if picture.is_err() {
        pictures.forget(address);
    }
    picture.ok()
}

impl Load {
    pub fn read(&self, pictures: &Pictures) -> Result<Loaded> {
        let local = self.book.site == Site::Local;
        let (page, part) = match self.page {
            0 if local => (self.cover.page.min(self.book.pages), self.cover.part),
            page => (page, CoverPart::Whole),
        };
        let version = if local {
            net::local::local_path(&self.book).ok().and_then(version)
        } else {
            net::archive_path(&self.book, &self.folder)
                .ok()
                .filter(|path| path.is_file())
                .and_then(|path| version(&path))
        };
        let on_disk = local || version.is_some();
        let small = (self.side != Side::Page && (on_disk || page != 0)).then(|| {
            format!(
                "{:?} {part:?} {page} {} {} {}",
                self.side,
                self.book.pages,
                version.unwrap_or_default(),
                self.book.url
            )
        });
        if let Some(address) = &small
            && let Some(picture) = saved(pictures, address, self.side)
        {
            return Ok(picture);
        }
        let loaded = if on_disk {
            decode(
                net::read_page(&self.book, page, &self.folder)?,
                self.side,
                part,
            )?
        } else {
            self.read_online(page, pictures)?
        };
        if let Some(address) = &small {
            let _ = pictures.store(address, &loaded.picture.bytes);
        }
        Ok(loaded)
    }

    fn read_online(&self, page: usize, pictures: &Pictures) -> Result<Loaded> {
        let address = match page {
            0 => format!("{} {}", self.book.url, self.book.cover),
            page => format!("{} {page}", self.book.url),
        };
        if let Some(picture) = saved(pictures, &address, self.side) {
            return Ok(picture);
        }
        let bytes = self
            .control
            .run(|| net::read_page(&self.book, page, &self.folder))?;
        let _ = pictures.store(&address, &bytes);
        decode(bytes, self.side, CoverPart::Whole).inspect_err(|_| pictures.forget(&address))
    }
}
