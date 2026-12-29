mod finding;
mod names;
mod relocation;
pub use finding::{Found, FoundBook, FoundGroup, Twin, Unread, look};
pub use names::BookName;
pub use relocation::{DownloadCopy, copy_downloads, switch_downloads};

use super::{MAX_IMAGE_BYTES, validate_image};
use anyhow::{Context, Result, ensure};
use image::DynamicImage;
use koma_domain::{CoverPart, CoverPick, Gallery, Library, LocalBook, PageLook, Site, Tag};
use std::{
    cmp::Ordering,
    collections::{HashMap, HashSet},
    fs::{self, File, Metadata},
    io::{BufReader, Cursor, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, LazyLock, Mutex, RwLock,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    time::SystemTime,
};
use zip::{CompressionMethod, ZipArchive, ZipWriter, write::SimpleFileOptions};

const MAX_ENTRIES: usize = 16_384;
const LARGE_PIXELS: u64 = 16_000_000;
const MAX_SCAN_PAGE_BYTES: u64 = 320_000_000;
const MAX_BOOK_BYTES: u64 = 16_000_000_000;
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
            ["png", "jpg", "jpeg", "webp", "gif", "bmp", "tif", "tiff"]
                .iter()
                .any(|e| ext.eq_ignore_ascii_case(e))
        })
}

fn uncompressed(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(_, ext)| {
        ["bmp", "tif", "tiff"]
            .iter()
            .any(|e| ext.eq_ignore_ascii_case(e))
    })
}

fn page_limit(name: &str) -> u64 {
    if uncompressed(name) {
        MAX_SCAN_PAGE_BYTES
    } else {
        MAX_IMAGE_BYTES
    }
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

fn page_name(folder: &str, name: &str) -> String {
    if folder.is_empty() {
        name.to_owned()
    } else {
        format!("{folder}/{name}")
    }
}

fn pictures(folder: &Path, cancel: &AtomicBool) -> Result<Vec<String>> {
    let mut names = Vec::new();
    for (i, item) in fs::read_dir(folder)?.enumerate() {
        check(cancel)?;
        ensure!(i < MAX_SCAN_ITEMS, "Too many folder entries");
        let item = item?;
        if let Ok(name) = item.file_name().into_string()
            && image_name(&name)
            && !item.file_type()?.is_dir()
        {
            names.push(name);
        }
    }
    names.sort_unstable_by(|a, b| natural(a, b));
    Ok(names)
}

fn cut_short(data: &[u8]) -> bool {
    let last = |mark: [u8; 2]| data.windows(2).rposition(|pair| pair == mark);
    last([0xff, 0xd9]) < last([0xff, 0xda])
}

fn decode(data: &[u8]) -> Result<DynamicImage> {
    static LARGE: Mutex<()> = Mutex::new(());
    let format = validate_image(data)?;
    ensure!(
        format != image::ImageFormat::Jpeg || !cut_short(data),
        "Picture is cut short"
    );
    let (width, height) =
        image::ImageReader::with_format(Cursor::new(data), format).into_dimensions()?;
    let _turn = (u64::from(width) * u64::from(height) > LARGE_PIXELS)
        .then(|| LARGE.lock().unwrap_or_else(|e| e.into_inner()));
    let mut reader = image::ImageReader::with_format(Cursor::new(data), format);
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(512 * 1024 * 1024);
    reader.limits(limits);
    Ok(reader.decode()?)
}

fn sound(data: &[u8]) -> Result<image::ImageFormat> {
    let format = validate_image(data)?;
    if format == image::ImageFormat::Jpeg {
        ensure!(!cut_short(data), "Picture is cut short");
    } else {
        decode(data)?;
    }
    Ok(format)
}

fn tiff_pages(data: &[u8]) -> usize {
    let little = data.starts_with(b"II");
    let short = |at: usize| {
        let bytes = data.get(at..at + 2)?.try_into().ok()?;
        Some(if little {
            u16::from_le_bytes(bytes)
        } else {
            u16::from_be_bytes(bytes)
        })
    };
    let long = |at: usize| {
        let bytes = data.get(at..at + 4)?.try_into().ok()?;
        Some(if little {
            u32::from_le_bytes(bytes)
        } else {
            u32::from_be_bytes(bytes)
        } as usize)
    };
    const SUBFILE: u16 = 254;
    const REDUCED: usize = 1;
    let mut seen = HashSet::new();
    let mut pages = 0;
    let mut next = long(4);
    while let Some(at) = next.filter(|at| *at != 0 && seen.insert(*at)) {
        let Some(count) = short(at) else { break };
        let fields = at + 2;
        let end = fields + 12 * usize::from(count);
        let reduced = (fields..end).step_by(12).any(|field| {
            short(field) == Some(SUBFILE)
                && long(field + 8).is_some_and(|value| value & REDUCED != 0)
        });
        pages += usize::from(!reduced);
        next = long(end);
    }
    pages
}

fn page_look(picture: &DynamicImage) -> PageLook {
    let small = picture.thumbnail(128, 192).to_rgb8();
    let pixels: Vec<[u8; 3]> = small.pixels().map(|pixel| pixel.0).collect();
    PageLook::of(&pixels, small.width() as usize)
}

enum Book {
    Folder(PathBuf, Vec<String>),
    Zip(ZipArchive<BufReader<File>>, Vec<usize>),
}

impl Book {
    fn open(path: &Path, local: &LocalBook, cancel: &AtomicBool) -> Result<Self> {
        let left_out: HashSet<&str> = local.left_out.iter().map(String::as_str).collect();
        if inspect(path)?.is_dir() {
            let mut pages = Vec::new();
            let mut bytes = 0;
            let itself = [String::new()];
            let folders: &[String] = if local.folders.is_empty() {
                &itself[..]
            } else {
                &local.folders
            };
            for folder in folders {
                let mut names = pictures(&path.join(folder), cancel)?;
                names.retain(|name| !left_out.contains(page_name(folder, name).as_str()));
                for name in names {
                    let name = page_name(folder, &name);
                    let meta = inspect(&path.join(&name))?;
                    ensure!(
                        meta.is_file() && meta.len() <= page_limit(&name),
                        "Invalid page size"
                    );
                    bytes += meta.len();
                    ensure!(
                        pages.len() < MAX_ENTRIES && bytes <= MAX_BOOK_BYTES,
                        "Book too large"
                    );
                    pages.push(name);
                }
            }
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
                entry.size() <= page_limit(name)
                    && entry.compressed_size() <= page_limit(name) + 65_536,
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
            if entry.is_file() && image_name(name) && !left_out.contains(name) {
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
        fn read(reader: impl Read, size: u64, most: u64) -> Result<Vec<u8>> {
            ensure!((1..=most).contains(&size), "Invalid page size");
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
                read(file, size, page_limit(&pages[index]))
            }
            Self::Zip(zip, pages) => {
                let file = zip.by_index(pages[index])?;
                let (size, most) = (file.size(), page_limit(file.name()));
                read(file, size, most)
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
            let format = sound(&data).with_context(|| format!("Unreadable page {}", i + 1))?;
            visit(i + 1, format, &data)?;
        }
        check(cancel)
    }
}

pub fn local_path(g: &Gallery) -> Result<&Path> {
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

pub fn is_book(path: &Path) -> bool {
    inspect(path).is_ok_and(|meta| meta.is_dir() || archive(path))
}

pub fn available(g: &Gallery) -> bool {
    local_path(g).is_ok_and(is_book)
}

static DESCRIBED: LazyLock<RwLock<HashMap<String, LocalBook>>> = LazyLock::new(RwLock::default);

pub fn describe<'a>(books: impl IntoIterator<Item = (&'a str, &'a LocalBook)>) {
    let mut described = DESCRIBED.write().unwrap_or_else(|e| e.into_inner());
    for (url, local) in books {
        if *local == LocalBook::default() {
            described.remove(url);
        } else {
            described.insert(url.to_owned(), local.clone());
        }
    }
}

fn description(g: &Gallery, path: &Path) -> LocalBook {
    if path != Path::new(&g.url) {
        return LocalBook::default();
    }
    DESCRIBED
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .get(&g.url)
        .cloned()
        .unwrap_or_default()
}

struct Cached {
    path: PathBuf,
    local: LocalBook,
    modified: SystemTime,
    size: u64,
    book: Arc<Mutex<Book>>,
}

static LAST: Mutex<Option<Cached>> = Mutex::new(None);

fn cached(path: &Path, local: LocalBook) -> Result<Arc<Mutex<Book>>> {
    let meta = inspect(path)?;
    if !meta.is_dir() {
        return Ok(Arc::new(Mutex::new(Book::open(
            path,
            &local,
            &AtomicBool::new(false),
        )?)));
    }
    let modified = meta.modified()?;
    let size = meta.len();
    if let Some(entry) = LAST.lock().unwrap_or_else(|e| e.into_inner()).as_ref()
        && entry.path == path
        && entry.local == local
        && entry.modified == modified
        && entry.size == size
    {
        return Ok(entry.book.clone());
    }
    let book = Arc::new(Mutex::new(Book::open(
        path,
        &local,
        &AtomicBool::new(false),
    )?));
    *LAST.lock().unwrap_or_else(|e| e.into_inner()) = Some(Cached {
        path: path.to_owned(),
        local,
        modified,
        size,
        book: book.clone(),
    });
    Ok(book)
}

pub fn read_page(g: &Gallery, n: usize) -> Result<Vec<u8>> {
    ensure!(g.pages > 0 && n <= g.pages, "Invalid page");
    let path = local_path(g)?;
    ensure!(
        fs::canonicalize(path)? == path,
        "Source moved. Look through its folder again."
    );
    let source = cached(path, description(g, path))?;
    let data = {
        let mut book = source
            .lock()
            .map_err(|_| anyhow::anyhow!("Reopen this book"))?;
        ensure!(
            book.len() == g.pages,
            "Page count changed. Look through its folder again."
        );
        book.bytes(n.max(1) - 1)?
    };
    validate_image(&data)?;
    Ok(data)
}

fn local_gallery(path: &Path, pages: usize) -> Result<Gallery> {
    let whole = |path: &Path| path.file_name().and_then(|s| s.to_str()).map(str::to_owned);
    let parent = path.parent().and_then(whole);
    let own = if archive(path) {
        path.file_stem().and_then(|s| s.to_str()).map(str::to_owned)
    } else {
        whole(path)
    };
    let name = BookName::read(own.as_deref().unwrap_or("Local images"));
    let mut tags: Vec<_> = parent
        .map(|parent| Tag::new("group", &parent))
        .into_iter()
        .collect();
    for tag in name.tags() {
        if !tags.contains(&tag) {
            tags.push(tag);
        }
    }
    Ok(Gallery {
        site: Site::Local,
        url: path_text(path)?.into(),
        title: name.title,
        cover: path_text(path)?.into(),
        pages,
        tags,
    })
}

pub fn import(path: &Path) -> Result<Gallery> {
    inspect(path)?;
    let path = fs::canonicalize(path)?;
    let go = AtomicBool::new(false);
    let mut book = Book::open(&path, &LocalBook::default(), &go)?;
    book.verify(&go, |_, _, _| Ok(()))?;
    local_gallery(&path, book.len())
}

pub fn cut(picture: DynamicImage, part: CoverPart) -> DynamicImage {
    if part == CoverPart::Whole {
        return picture;
    }
    let (left, width) = part.columns(picture.width());
    picture.crop_imm(left, 0, width, picture.height())
}

pub fn pick_cover(g: &Gallery, cancel: &AtomicBool) -> Result<CoverPick> {
    let mut looks = Vec::new();
    for n in 1..=g.pages {
        check(cancel)?;
        let look = page_look(&decode(&read_page(g, n)?)?);
        looks.push(look);
        if matches!(look, PageLook::Picture { .. }) {
            break;
        }
    }
    Ok(CoverPick::from_looks(&looks))
}

pub fn recount(g: &Gallery) -> Result<(usize, CoverPick)> {
    let go = AtomicBool::new(false);
    let mut g = g.clone();
    g.pages = Book::open(local_path(&g)?, &LocalBook::default(), &go)?.len();
    ensure!(g.pages > 0, "No supported pages");
    let pick = pick_cover(&g, &go).unwrap_or_else(|_| CoverPick::from_looks(&[]));
    Ok((g.pages, pick))
}

pub fn admit(g: &Gallery, copy_to: Option<&Path>, cancel: &AtomicBool) -> Result<Gallery> {
    if let Some(folder) = copy_to {
        return copy_to_downloads(g, folder, cancel);
    }
    let path = local_path(g)?;
    ensure!(
        fs::canonicalize(path)? == path,
        "Source moved. Look through its folder again."
    );
    let book = Book::open(path, &description(g, path), cancel)?;
    ensure!(
        book.len() == g.pages,
        "Page count changed. Look through its folder again."
    );
    Ok(g.clone())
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
    ensure!(
        fs::canonicalize(path)? == path,
        "Source moved. Look through its folder again."
    );
    let mut book = Book::open(path, &description(g, path), cancel)?;
    ensure!(
        book.len() == g.pages,
        "Page count changed. Look through its folder again."
    );
    fs::create_dir_all(folder)?;
    let folder = fs::canonicalize(folder)?;
    let key = g.url.bytes().fold(0xcbf29ce484222325u64, |n, b| {
        (n ^ u64::from(b)).wrapping_mul(0x100000001b3)
    });
    let target = folder.join(format!("Koma-{key:016x}.cbz"));
    let mut saved = g.clone();
    saved.cover = path_text(&target)?.to_owned();
    if target.try_exists()? {
        let mut existing = Book::open(&target, &LocalBook::default(), cancel)?;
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
    let options = SimpleFileOptions::default();
    book.verify(cancel, |n, format, data| {
        let name = format!("{n:05}.{}", format.extensions_str()[0]);
        let options = options.compression_method(if uncompressed(&name) {
            CompressionMethod::Deflated
        } else {
            CompressionMethod::Stored
        });
        writer.start_file(name, options)?;
        writer.write_all(data)?;
        Ok(())
    })?;
    writer.finish()?.sync_all()?;
    ensure!(
        tmp.as_file().metadata()?.len() <= u64::from(u32::MAX),
        "This book is too large to copy. Leave its files where they are."
    );
    let mut written = ZipArchive::new(tmp.reopen()?)?;
    ensure!(written.len() == g.pages, "Incomplete copy");
    for i in 0..written.len() {
        check(cancel)?;
        let mut page = written.by_index(i)?;
        let size = page.size();
        ensure!(size <= page_limit(page.name()), "Copied page too large");
        let copied = std::io::copy(&mut page, &mut std::io::sink())?;
        ensure!(copied == size, "Incomplete page copy");
    }
    drop(written);
    check(cancel)?;
    tmp.persist_noclobber(target)?;
    Ok(saved)
}
