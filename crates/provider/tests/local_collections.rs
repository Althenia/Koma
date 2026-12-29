use anyhow::Result;
use image::{DynamicImage, ImageFormat};
use koma_domain::{CoverChoice, ImportBook, ImportJob, Library, Site, Tag};
use koma_provider::{
    local::{admit, available, copy_to_downloads, import, look, writable_directory},
    read_page,
};
use std::{
    fs,
    io::{Cursor, Write},
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

static RUN: AtomicBool = AtomicBool::new(false);
static STOP: AtomicBool = AtomicBool::new(true);

fn bring(roots: &[PathBuf], lib: &mut Library) -> Result<usize> {
    let found = look(roots, lib, &RUN, &|_, _| ())?;
    for book in &found.known {
        lib.refresh_local(
            &book.gallery.url,
            book.gallery.pages,
            book.local.clone(),
            CoverChoice::page(book.pick.page),
        );
    }
    let books: Vec<ImportBook> = found
        .books
        .iter()
        .map(|book| ImportBook {
            gallery: book.gallery.clone(),
            local: book.local.clone(),
            cover: CoverChoice::page(book.pick.page),
        })
        .collect();
    lib.imports
        .push(ImportJob::new("books".into(), books, 0, false));
    while let Some((book, _)) = lib.next_import() {
        let g = book.gallery.clone();
        lib.finish_import(&g.url, Some(admit(&g, None, &RUN)?));
    }
    Ok(found.books.len())
}

fn page(width: u32) -> Result<Vec<u8>> {
    let mut out = Cursor::new(Vec::new());
    DynamicImage::new_rgb8(width, 4).write_to(&mut out, ImageFormat::Png)?;
    Ok(out.into_inner())
}

fn pair(folder: &Path) -> Result<()> {
    fs::create_dir_all(folder)?;
    fs::write(folder.join("10.png"), page(10)?)?;
    fs::write(folder.join("2.PNG"), page(2)?)?;
    Ok(())
}

fn zip_file(path: &Path, entries: &[(&str, Vec<u8>)]) -> Result<()> {
    let mut out = ZipWriter::new(fs::File::create(path)?);
    for (name, data) in entries {
        out.start_file(
            *name,
            SimpleFileOptions::default().compression_method(CompressionMethod::Deflated),
        )?;
        out.write_all(data)?;
    }
    out.finish()?;
    Ok(())
}

#[test]
fn h18_long_unicode_paths_overlap_and_survive_offline_restart() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut parent = tmp.path().to_owned();
    for _ in 0..16 {
        parent.push("Long collection name");
    }
    let folder = parent.join("夏休み📚").join("雲と汽車");
    pair(&folder)?;
    let roots = vec![tmp.path().to_owned(), folder.clone(), folder.join(".")];
    let mut lib = Library {
        scan_roots: vec![writable_directory(&parent)?],
        image_directory: writable_directory(tmp.path())?,
        directory: writable_directory(&folder)?,
        ..Library::default()
    };
    let g = import(&folder)?;
    assert_eq!(g.site, Site::Local);
    assert_eq!(g.title, "雲と汽車");
    assert!(g.tags.contains(&Tag::new("group", "夏休み📚")));
    assert_eq!(bring(&roots, &mut lib)?, 1);
    lib.read(&g, 2);
    lib.favorites.push(g.url.clone());
    assert_eq!(bring(&roots, &mut lib)?, 0);
    let mut reopened: Library = serde_json::from_slice(&serde_json::to_vec(&lib)?)?;
    assert_eq!(reopened.entries.len(), 1);
    assert_eq!(reopened.scan_roots, lib.scan_roots);
    assert_eq!(reopened.image_directory, lib.image_directory);
    assert_eq!(reopened.directory, lib.directory);
    assert_eq!(reopened.progress[&g.url], 2);
    assert_eq!(reopened.favorites, std::slice::from_ref(&g.url));
    let book = &reopened.entries[0];
    assert_eq!(read_page(book, 0, tmp.path())?, page(2)?);
    assert_eq!(read_page(book, 2, tmp.path())?, page(10)?);
    assert!(read_page(book, 3, tmp.path()).is_err());
    fs::remove_file(folder.join("10.png"))?;
    bring(&roots, &mut reopened)?;
    assert_eq!(reopened.entries[0].pages, 1);
    assert_eq!(reopened.progress[&g.url], 1);
    reopened.remove(&g.url);
    assert_eq!(fs::read(folder.join("2.PNG"))?, page(2)?);
    Ok(())
}

#[test]
fn h18_nested_deflated_archives_read_in_numeric_order_without_extraction() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    for name in ["月.CBZ", "雪.zip"] {
        let path = tmp.path().join(name);
        zip_file(
            &path,
            &[
                ("話10/1.png", page(10)?),
                ("話2/02.png", page(2)?),
                ("話2/1.png", page(1)?),
                ("notes.txt", vec![]),
                ("__MACOSX/._1.png", vec![]),
            ],
        )?;
        let original = fs::read(&path)?;
        let book = import(&path)?;
        assert_eq!(book.pages, 3);
        for (n, width) in [(0, 1), (1, 1), (2, 2), (3, 10)] {
            assert_eq!(read_page(&book, n, tmp.path())?, page(width)?);
        }
        assert_eq!(fs::read(path)?, original);
    }
    assert_eq!(fs::read_dir(tmp.path())?.count(), 2);
    Ok(())
}

#[test]
fn h18_unsafe_or_corrupt_entries_reject_the_whole_archive() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path().join("selected");
    fs::create_dir(&dir)?;
    let path = dir.join("pages.cbz");
    for name in [
        "../escape.txt",
        "a/../../escape.txt",
        "a\\..\\escape.txt",
        "/absolute.txt",
        "C:/external.txt",
        "page:stream",
        "CON.png",
        "PAGE.PNG",
    ] {
        zip_file(&path, &[("page.png", page(1)?), (name, page(2)?)])?;
        assert!(import(&path).is_err(), "{name}");
    }
    let mut out = ZipWriter::new(fs::File::create(&path)?);
    out.start_file("page.png", SimpleFileOptions::default())?;
    out.write_all(&page(1)?)?;
    out.add_symlink("linked.png", "page.png", SimpleFileOptions::default())?;
    out.finish()?;
    assert!(import(&path).is_err());
    zip_file(&path, &[("1.png", page(1)?)])?;
    let mut huge = fs::read(&path)?;
    let header = huge.windows(4).rposition(|v| v == b"PK\x01\x02").unwrap();
    huge[header + 24..header + 28].copy_from_slice(&40_000_001u32.to_le_bytes());
    fs::write(&path, huge)?;
    assert!(import(&path).is_err());
    let mut broken = page(2)?;
    broken.truncate(42);
    zip_file(&path, &[("1.png", page(1)?), ("2.png", broken)])?;
    assert!(import(&path).is_err());
    assert_eq!(fs::read_dir(dir)?.count(), 1);
    assert!(!tmp.path().join("escape.txt").exists());
    Ok(())
}

#[test]
fn h18_missing_drive_oversize_and_failed_book_do_not_hide_healthy_siblings() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let missing = tmp.path().join("drive");
    let good = tmp.path().join("good");
    pair(&good)?;
    let huge = tmp.path().join("huge");
    fs::create_dir(&huge)?;
    let bad = huge.join("bad.png");
    fs::File::create(&bad)?.set_len(40_000_001)?;
    assert!(writable_directory(&bad).is_err());
    fs::write(tmp.path().join("broken.zip"), b"bad header")?;
    let roots = [tmp.path().to_owned(), missing.clone()];
    let mut lib = Library::default();
    assert!(look(&roots, &lib, &STOP, &|_, _| ()).is_err());
    let found = look(&roots, &lib, &RUN, &|_, _| ())?;
    let mut unread: Vec<_> = found.unread.iter().map(|file| file.name.as_str()).collect();
    unread.sort_unstable();
    assert_eq!(unread, ["broken.zip", "drive", "huge"]);
    assert_eq!(bring(&roots, &mut lib)?, 1);
    let book = lib.entries[0].clone();
    assert_eq!(book.title, "good");
    lib.read(&book, 2);
    fs::rename(&good, &missing)?;
    assert!(!available(&book));
    assert!(read_page(&book, 1, tmp.path()).is_err());
    bring(std::slice::from_ref(&good), &mut lib)?;
    assert_eq!(lib.entries.len(), 1);
    fs::rename(&missing, &good)?;
    assert_eq!(bring(&roots, &mut lib)?, 0);
    assert_eq!(lib.progress[&book.url], 2);
    assert_eq!(read_page(&book, 2, tmp.path())?, page(10)?);
    Ok(())
}

#[cfg(unix)]
#[test]
fn h18_looking_does_not_follow_links_or_read_redirected_pages() -> Result<()> {
    use std::os::unix::fs::symlink;
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("books");
    let outside = tmp.path().join("other");
    pair(&root)?;
    pair(&outside)?;
    symlink(&outside, root.join("linked"))?;
    symlink(&root, root.join("cycle"))?;
    let found = look(
        std::slice::from_ref(&root),
        &Library::default(),
        &RUN,
        &|_, _| (),
    )?;
    assert_eq!(found.books.len(), 1);
    let book = &found.books[0].gallery;
    let first = root.join("2.PNG");
    fs::remove_file(&first)?;
    symlink(outside.join("10.png"), &first)?;
    assert!(read_page(book, 1, tmp.path()).is_err());
    Ok(())
}

#[test]
fn h18_managed_copy_is_repeatable_and_keeps_original_identity_and_files() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let src = tmp.path().join("source");
    let dst = tmp.path().join("downloads");
    pair(&src)?;
    let g = import(&src)?;
    assert!(copy_to_downloads(&g, &dst, &STOP).is_err());
    assert!(copy_to_downloads(&g, &src.join("2.PNG"), &RUN).is_err());
    let copy = copy_to_downloads(&g, &dst, &RUN)?;
    assert_eq!(copy.url, g.url);
    assert_ne!(copy.cover, g.cover);
    assert_eq!(copy_to_downloads(&g, &dst, &RUN)?.cover, copy.cover);
    assert_eq!(fs::read_dir(&dst)?.count(), 1);
    assert_eq!(fs::read(src.join("2.PNG"))?, page(2)?);
    let mut lib = Library::default();
    lib.read(&copy, 2);
    assert_eq!(bring(&[tmp.path().to_owned()], &mut lib)?, 0);
    fs::rename(&src, tmp.path().join("removed"))?;
    let saved: Library = serde_json::from_slice(&serde_json::to_vec(&lib)?)?;
    assert_eq!(saved.progress[&g.url], 2);
    assert_eq!(read_page(&saved.entries[0], 2, &dst)?, page(10)?);
    fs::rename(tmp.path().join("removed"), &src)?;
    fs::remove_file(&copy.cover)?;
    assert!(available(&copy));
    assert_eq!(read_page(&copy, 2, &dst)?, page(10)?);
    assert_eq!(copy_to_downloads(&copy, &dst, &RUN)?.url, g.url);
    Ok(())
}

#[test]
fn h18_failed_copy_never_publishes_partial_pages_or_overwrites_a_collision() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let src = tmp.path().join("book");
    let dst = tmp.path().join("downloads");
    pair(&src)?;
    let g = import(&src)?;
    fs::write(src.join("10.png"), b"broken")?;
    assert!(copy_to_downloads(&g, &dst, &RUN).is_err());
    assert_eq!(fs::read_dir(&dst)?.count(), 0);
    pair(&src)?;
    let saved = copy_to_downloads(&g, &dst, &RUN)?;
    fs::write(&saved.cover, b"another book")?;
    assert!(copy_to_downloads(&g, &dst, &RUN).is_err());
    assert_eq!(fs::read(saved.cover)?, b"another book");
    assert_eq!(fs::read(src.join("10.png"))?, page(10)?);
    Ok(())
}
