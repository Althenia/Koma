mod relocation;
pub use relocation::{DownloadCopy, copy_downloads, switch_downloads};

use super::{MAX_IMAGE_BYTES, validate_image};
use anyhow::{Context, Result, ensure};
use koma_domain::{Gallery, Library, Site, Tag};
use std::{
    cmp::Ordering,
    collections::{HashMap, HashSet},
    fs::{self, File, Metadata},
    io::{BufReader, Cursor, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    time::SystemTime,
};
use zip::{CompressionMethod, ZipArchive, ZipWriter, write::SimpleFileOptions};

const MAX_ENTRIES: usize = 16_384;
const MAX_BOOK_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const MAX_INDEX_BYTES: u64 = 8 * 1024 * 1024;
const MAX_SCAN_ITEMS: usize = 500_000;
const MAX_SCAN_PATH_BYTES: usize = 32 * 1024 * 1024;

fn check(cancel: &AtomicBool) -> Result<()> {
    ensure!(!cancel.load(Relaxed), "Scan canceled");
    Ok(())
}

fn path_text(path: &Path) -> Result<&str> {
    path.to_str().context("Path cannot be saved as Unicode")
}

fn linked(meta: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return true;
        }
    }
    meta.is_symlink()
}

fn inspect(path: &Path) -> Result<Metadata> {
    let meta = fs::symlink_metadata(path)?;
    ensure!(
        !linked(&meta) && (meta.is_file() || meta.is_dir()),
        "Not a regular file or folder"
    );
    Ok(meta)
}

fn archive(path: &Path) -> bool {
    path.extension()
        .is_some_and(|s| s.eq_ignore_ascii_case("zip") || s.eq_ignore_ascii_case("cbz"))
}

fn image_name(name: &str) -> bool {
    !name
        .split('/')
        .any(|s| s.starts_with('.') || s == "__MACOSX")
        && name.rsplit_once('.').is_some_and(|(_, ext)| {
            ["png", "jpg", "jpeg", "webp", "gif"]
                .iter()
                .any(|e| ext.eq_ignore_ascii_case(e))
        })
}

fn natural(a: &str, b: &str) -> Ordering {
    let (mut left, mut right) = (a.as_bytes(), b.as_bytes());
    while let (Some(x), Some(y)) = (left.first(), right.first()) {
        let order = if x.is_ascii_digit() && y.is_ascii_digit() {
            let i = left.iter().take_while(|v| v.is_ascii_digit()).count();
            let j = right.iter().take_while(|v| v.is_ascii_digit()).count();
            let l = &left[..i];
            let r = &right[..j];
            let l = &l[l.iter().take_while(|&&v| v == b'0').count()..];
            let r = &r[r.iter().take_while(|&&v| v == b'0').count()..];
            left = &left[i..];
            right = &right[j..];
            l.len().cmp(&r.len()).then_with(|| l.cmp(r))
        } else {
            left = &left[1..];
            right = &right[1..];
            x.to_ascii_lowercase().cmp(&y.to_ascii_lowercase())
        };
        if order != Ordering::Equal {
            return order;
        }
    }
    left.len().cmp(&right.len()).then_with(|| a.cmp(b))
}

fn safe_name(name: &str) -> bool {
    let name = name.strip_suffix('/').unwrap_or(name);
    name.split('/').all(|part| {
        let stem = part
            .split('.')
            .next()
            .unwrap_or_default()
            .trim_end()
            .to_ascii_uppercase();
        !part.is_empty()
            && !part.ends_with(['.', ' '])
            && !part.contains(['\\', ':', '*', '?', '"', '<', '>', '|'])
            && !part.chars().any(char::is_control)
            && !matches!(
                stem.as_str(),
                "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
            )
            && !(stem.len() == 4
                && (stem.starts_with("COM") || stem.starts_with("LPT"))
                && stem.as_bytes()[3].is_ascii_digit())
    })
}

fn zip_count(file: &mut File) -> Result<usize> {
    let size = file.metadata()?.len();
    ensure!(size <= u64::from(u32::MAX), "ZIP64 is not supported");
    let mut tail = vec![0; size.min(65_535 + 22) as usize];
    file.seek(SeekFrom::End(-(tail.len() as i64)))?;
    file.read_exact(&mut tail)?;
    let pos = tail
        .windows(4)
        .rposition(|w| w == b"PK\x05\x06")
        .context("Missing ZIP directory")?;
    let end = &tail[pos..];
    ensure!(end.len() >= 22, "Truncated ZIP directory");
    let count = u16::from_le_bytes([end[10], end[11]]) as usize;
    let length = u32::from_le_bytes(end[12..16].try_into()?) as u64;
    let offset = u32::from_le_bytes(end[16..20].try_into()?) as u64;
    ensure!(
        end[4..8] == [0; 4]
            && end[8..10] == end[10..12]
            && count <= MAX_ENTRIES
            && length <= MAX_INDEX_BYTES
            && offset + length + end.len() as u64 == size
            && end.len() == 22 + u16::from_le_bytes([end[20], end[21]]) as usize,
        "Unsupported or oversized ZIP directory"
    );
    Ok(count)
}

enum Book {
    Folder(PathBuf, Vec<String>),
    Zip(ZipArchive<BufReader<File>>, Vec<usize>),
}

impl Book {
    fn open(path: &Path, cancel: &AtomicBool) -> Result<Self> {
        if inspect(path)?.is_dir() {
            let mut pages = Vec::new();
            let mut bytes = 0;
            for (i, item) in fs::read_dir(path)?.enumerate() {
                check(cancel)?;
                ensure!(i < MAX_SCAN_ITEMS, "Too many folder entries");
                let item = item?;
                let name = item.file_name();
                if !name.to_str().is_some_and(image_name) || item.file_type()?.is_dir() {
                    continue;
                }
                let meta = inspect(&item.path())?;
                ensure!(
                    meta.is_file() && meta.len() <= MAX_IMAGE_BYTES,
                    "Invalid page size"
                );
                bytes += meta.len();
                ensure!(
                    pages.len() < MAX_ENTRIES && bytes <= MAX_BOOK_BYTES,
                    "Book too large"
                );
                pages.push(
                    name.into_string()
                        .map_err(|_| anyhow::anyhow!("Invalid page name"))?,
                );
            }
            pages.sort_unstable_by(|a, b| natural(a, b));
            return Ok(Self::Folder(path.to_owned(), pages));
        }
        ensure!(archive(path), "Choose an image folder or a ZIP or CBZ file");
        let mut file = File::open(path)?;
        let count = zip_count(&mut file)?;
        let mut zip = ZipArchive::new(BufReader::new(file))?;
        ensure!(zip.len() == count, "Duplicate ZIP entries");
        let start = zip.central_directory_start();
        let mut names = HashSet::new();
        let mut pages = Vec::new();
        let mut ranges = Vec::new();
        let mut total = 0;
        for i in 0..count {
            check(cancel)?;
            let entry = zip.by_index_raw(i)?;
            let name = entry.name();
            ensure!(
                safe_name(name) && !entry.is_symlink() && !entry.encrypted(),
                "Unsafe ZIP entry"
            );
            ensure!(
                names.insert(name.trim_end_matches('/').to_lowercase()),
                "Duplicate ZIP name"
            );
            ensure!(
                entry.size() <= MAX_IMAGE_BYTES
                    && entry.compressed_size() <= MAX_IMAGE_BYTES + 65_536,
                "ZIP entry too large"
            );
            total += entry.size();
            ensure!(total <= MAX_BOOK_BYTES, "Expanded ZIP too large");
            let end = entry
                .data_start()
                .checked_add(entry.compressed_size())
                .context("Invalid ZIP range")?;
            ensure!(end <= start, "Truncated ZIP entry");
            ranges.push((entry.header_start(), end));
            if entry.is_file() && image_name(name) {
                pages.push((name.to_owned(), i));
            }
        }
        ranges.sort_unstable();
        ensure!(
            ranges.windows(2).all(|w| w[0].1 <= w[1].0),
            "Overlapping ZIP entries"
        );
        pages.sort_unstable_by(|a, b| natural(&a.0, &b.0));
        Ok(Self::Zip(zip, pages.into_iter().map(|(_, i)| i).collect()))
    }

    fn len(&self) -> usize {
        match self {
            Self::Folder(_, pages) => pages.len(),
            Self::Zip(_, pages) => pages.len(),
        }
    }

    fn bytes(&mut self, index: usize) -> Result<Vec<u8>> {
        fn read(reader: impl Read, size: u64) -> Result<Vec<u8>> {
            ensure!((1..=MAX_IMAGE_BYTES).contains(&size), "Invalid page size");
            let mut data = Vec::with_capacity(size as usize + 1);
            reader.take(size + 1).read_to_end(&mut data)?;
            ensure!(data.len() as u64 == size, "Page size changed");
            Ok(data)
        }
        match self {
            Self::Folder(dir, pages) => {
                let path = dir.join(&pages[index]);
                ensure!(inspect(&path)?.is_file(), "Page is not a file");
                let file = File::open(path)?;
                let size = file.metadata()?.len();
                read(file, size)
            }
            Self::Zip(zip, pages) => {
                let file = zip.by_index(pages[index])?;
                let size = file.size();
                read(file, size)
            }
        }
    }

    fn verify(
        &mut self,
        cancel: &AtomicBool,
        mut visit: impl FnMut(usize, image::ImageFormat, &[u8]) -> Result<()>,
    ) -> Result<()> {
        ensure!(self.len() != 0, "No supported pages");
        for i in 0..self.len() {
            check(cancel)?;
            let data = self.bytes(i)?;
            let format = validate_image(&data)?;
            let mut reader = image::ImageReader::with_format(Cursor::new(&data), format);
            let mut limits = image::Limits::default();
            limits.max_alloc = Some(256 * 1024 * 1024);
            reader.limits(limits);
            reader
                .decode()
                .with_context(|| format!("Unreadable page {}", i + 1))?;
            visit(i + 1, format, &data)?;
        }
        check(cancel)
    }
}

fn local_path(g: &Gallery) -> Result<&Path> {
    let mut path = Path::new(&g.cover);
    ensure!(
        g.site == Site::Local && path.is_absolute(),
        "Not a local book"
    );
    if g.url != g.cover && !path.try_exists()? {
        path = Path::new(&g.url);
        ensure!(path.is_absolute(), "Invalid source path");
    }
    Ok(path)
}

pub fn available(g: &Gallery) -> bool {
    local_path(g).is_ok_and(|p| inspect(p).is_ok_and(|m| m.is_dir() || archive(p)))
}

struct Cached {
    path: PathBuf,
    modified: SystemTime,
    size: u64,
    book: Arc<Mutex<Book>>,
}

static LAST: Mutex<Option<Cached>> = Mutex::new(None);

fn cached(path: &Path) -> Result<Arc<Mutex<Book>>> {
    let meta = inspect(path)?;
    if !meta.is_dir() {
        return Ok(Arc::new(Mutex::new(Book::open(
            path,
            &AtomicBool::new(false),
        )?)));
    }
    let modified = meta.modified()?;
    let size = meta.len();
    if let Some(entry) = LAST.lock().unwrap_or_else(|e| e.into_inner()).as_ref()
        && entry.path == path
        && entry.modified == modified
        && entry.size == size
    {
        return Ok(entry.book.clone());
    }
    let book = Arc::new(Mutex::new(Book::open(path, &AtomicBool::new(false))?));
    *LAST.lock().unwrap_or_else(|e| e.into_inner()) = Some(Cached {
        path: path.to_owned(),
        modified,
        size,
        book: book.clone(),
    });
    Ok(book)
}

pub fn read_page(g: &Gallery, n: usize) -> Result<Vec<u8>> {
    ensure!(g.pages > 0 && n <= g.pages, "Invalid page");
    let path = local_path(g)?;
    ensure!(fs::canonicalize(path)? == path, "Source moved. Scan again.");
    let source = cached(path)?;
    let data = {
        let mut book = source
            .lock()
            .map_err(|_| anyhow::anyhow!("Reopen this book"))?;
        ensure!(book.len() == g.pages, "Page count changed. Scan again.");
        book.bytes(n.max(1) - 1)?
    };
    validate_image(&data)?;
    Ok(data)
}

fn load(path: &Path, cancel: &AtomicBool) -> Result<Gallery> {
    let mut book = Book::open(path, cancel)?;
    book.verify(cancel, |_, _, _| Ok(()))?;
    let title = match book {
        Book::Folder(..) => path.file_name(),
        Book::Zip(..) => path.file_stem(),
    }
    .and_then(|s| s.to_str())
    .unwrap_or("Local images");
    let tags = path
        .parent()
        .and_then(Path::file_name)
        .and_then(|s| s.to_str())
        .map(|parent| Tag::new("group", parent))
        .into_iter()
        .collect();
    Ok(Gallery {
        site: Site::Local,
        url: path_text(path)?.into(),
        title: title.into(),
        cover: path_text(path)?.into(),
        pages: book.len(),
        tags,
    })
}

pub fn import(path: &Path) -> Result<Gallery> {
    inspect(path)?;
    load(&fs::canonicalize(path)?, &AtomicBool::new(false))
}

#[derive(Default)]
pub struct Scan {
    pub roots: Vec<String>,
    pub books: Vec<Gallery>,
    pub skipped: usize,
    pub first_error: Option<String>,
}

impl Scan {
    fn skip(&mut self, path: &Path, error: impl std::fmt::Display) {
        self.skipped += 1;
        self.first_error.get_or_insert_with(|| {
            format!(
                "{}: {error}",
                path.file_name()
                    .unwrap_or(path.as_os_str())
                    .to_string_lossy()
            )
        });
    }

    pub fn apply(self, library: &mut Library) -> usize {
        let mut existing = HashMap::new();
        for (i, g) in library
            .entries
            .iter()
            .enumerate()
            .filter(|(_, g)| g.site == Site::Local)
        {
            existing.insert(g.url.as_str(), i);
            existing.insert(g.cover.as_str(), i);
        }
        let changes: Vec<_> = self
            .books
            .into_iter()
            .map(|g| (existing.get(g.url.as_str()).copied(), g))
            .collect();
        let before = library.entries.len();
        for (index, book) in changes {
            if let Some(index) = index {
                let saved = &mut library.entries[index];
                if saved.url == saved.cover {
                    saved.pages = book.pages;
                    if let Some(p) = library.progress.get_mut(&saved.url) {
                        *p = (*p).clamp(1, book.pages);
                    }
                }
            } else {
                library.entries.push(book);
            }
        }
        library.entries.len() - before
    }
}

pub fn scan(roots: &[PathBuf], cancel: &AtomicBool) -> Result<Scan> {
    let mut result = Scan::default();
    let mut seen = HashSet::new();
    let mut todo = Vec::new();
    let mut items = 0;
    let mut path_bytes = 0usize;
    let mut sources = HashSet::new();
    for root in roots {
        check(cancel)?;
        let source = inspect(root).and_then(|m| {
            ensure!(m.is_dir() || archive(root), "Choose a ZIP or CBZ file");
            let path = fs::canonicalize(root)?;
            path_text(&path)?;
            Ok(path)
        });
        match source {
            Ok(path) if sources.insert(path.clone()) => {
                path_bytes += path.as_os_str().len();
                ensure!(
                    sources.len() <= MAX_SCAN_ITEMS && path_bytes <= MAX_SCAN_PATH_BYTES,
                    "Too many scan sources"
                );
                result.roots.push(path_text(&path)?.to_owned());
                todo.push(path);
            }
            Ok(_) => (),
            Err(e) => result.skip(root, e),
        }
    }
    drop(sources);
    while let Some(path) = todo.pop() {
        check(cancel)?;
        if !seen.insert(path.clone()) {
            continue;
        }
        let mut candidate = false;
        match inspect(&path) {
            Ok(m) if m.is_dir() => {
                let entries = match fs::read_dir(&path) {
                    Ok(entries) => entries,
                    Err(e) => {
                        result.skip(&path, e);
                        continue;
                    }
                };
                for item in entries {
                    check(cancel)?;
                    items += 1;
                    ensure!(
                        items <= MAX_SCAN_ITEMS,
                        "Scan limit reached. Choose a smaller folder."
                    );
                    let entry = match item {
                        Ok(entry) => entry,
                        Err(e) => {
                            result.skip(&path, e);
                            continue;
                        }
                    };
                    let child = entry.path();
                    let name = entry.file_name();
                    if name
                        .to_str()
                        .is_some_and(|s| s.starts_with('.') || s == "__MACOSX")
                    {
                        continue;
                    }
                    match inspect(&child) {
                        Ok(m) if m.is_dir() || archive(&child) => {
                            path_bytes += child.as_os_str().len();
                            ensure!(
                                path_bytes <= MAX_SCAN_PATH_BYTES,
                                "Scan limit reached. Choose a smaller folder."
                            );
                            todo.push(child);
                        }
                        Ok(_) => candidate |= name.to_str().is_some_and(image_name),
                        Err(e) => result.skip(&child, e),
                    }
                }
            }
            Ok(_) => candidate = true,
            Err(e) => result.skip(&path, e),
        }
        if candidate {
            match load(&path, cancel) {
                Ok(g) => result.books.push(g),
                Err(e) => result.skip(&path, e),
            }
        }
    }
    check(cancel)?;
    result
        .books
        .sort_unstable_by(|a, b| natural(&a.url, &b.url));
    check(cancel)?;
    *LAST.lock().unwrap_or_else(|e| e.into_inner()) = None;
    Ok(result)
}

pub fn writable_directory(path: &Path) -> Result<String> {
    ensure!(inspect(path)?.is_dir(), "Choose a folder");
    let path = fs::canonicalize(path)?;
    let mut probe = tempfile::NamedTempFile::new_in(&path)?;
    probe.write_all(b"Koma")?;
    probe.as_file().sync_all()?;
    probe.close()?;
    Ok(path_text(&path)?.to_owned())
}

pub fn copy_to_downloads(g: &Gallery, folder: &Path, cancel: &AtomicBool) -> Result<Gallery> {
    check(cancel)?;
    let path = local_path(g)?;
    ensure!(fs::canonicalize(path)? == path, "Source moved. Scan again.");
    let mut book = Book::open(path, cancel)?;
    ensure!(book.len() == g.pages, "Page count changed. Scan again.");
    fs::create_dir_all(folder)?;
    let folder = fs::canonicalize(folder)?;
    let key = g.url.bytes().fold(0xcbf29ce484222325u64, |n, b| {
        (n ^ u64::from(b)).wrapping_mul(0x100000001b3)
    });
    let target = folder.join(format!("Koma-{key:016x}.cbz"));
    let mut saved = g.clone();
    saved.cover = path_text(&target)?.to_owned();
    if target.try_exists()? {
        let mut existing = Book::open(&target, cancel)?;
        ensure!(
            existing.len() == g.pages,
            "A different book already exists here"
        );
        book.verify(cancel, |n, _, data| {
            ensure!(
                existing.bytes(n - 1)? == data,
                "A different book already exists here"
            );
            Ok(())
        })?;
        return Ok(saved);
    }
    let mut tmp = tempfile::NamedTempFile::new_in(&folder)?;
    let mut writer = ZipWriter::new(tmp.as_file_mut());
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    book.verify(cancel, |n, format, data| {
        writer.start_file(format!("{n:05}.{}", format.extensions_str()[0]), options)?;
        writer.write_all(data)?;
        Ok(())
    })?;
    writer.finish()?.sync_all()?;
    let mut written = ZipArchive::new(tmp.reopen()?)?;
    ensure!(written.len() == g.pages, "Incomplete copy");
    for i in 0..written.len() {
        check(cancel)?;
        let mut page = written.by_index(i)?;
        let size = page.size();
        ensure!(size <= MAX_IMAGE_BYTES, "Copied page too large");
        let copied = std::io::copy(&mut page, &mut std::io::sink())?;
        ensure!(copied == size, "Incomplete page copy");
    }
    drop(written);
    check(cancel)?;
    tmp.persist_noclobber(target)?;
    Ok(saved)
}
