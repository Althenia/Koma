use anyhow::Result;
use image::{DynamicImage, ImageFormat, Rgb, RgbImage};
use koma_domain::{
    CoverChoice, CoverPart, Gallery, ImportBook, ImportJob, Library, LocalBook, Site, Tag,
};
use koma_provider::local::{
    Found, FoundBook, Twin, admit, cut, describe, look, read_page, recount,
};
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    io::{Cursor, Write},
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};
use zip::{ZipWriter, write::SimpleFileOptions};

static RUN: AtomicBool = AtomicBool::new(false);

const WHITE: Rgb<u8> = Rgb([255, 255, 255]);
const INK: Rgb<u8> = Rgb([20, 20, 20]);
const BLUE: Rgb<u8> = Rgb([40, 60, 160]);
const RED: Rgb<u8> = Rgb([200, 40, 40]);

fn png(picture: RgbImage) -> Vec<u8> {
    let mut out = Cursor::new(Vec::new());
    DynamicImage::ImageRgb8(picture)
        .write_to(&mut out, ImageFormat::Png)
        .unwrap();
    out.into_inner()
}

fn blank_page() -> Vec<u8> {
    let mut picture = RgbImage::from_pixel(400, 600, WHITE);
    for (x, y) in [(200, 300), (201, 300), (90, 480)] {
        picture.put_pixel(x, y, INK);
    }
    png(picture)
}

fn text_page() -> Vec<u8> {
    png(RgbImage::from_fn(400, 600, |x, y| {
        let line = (60..508).contains(&y) && (y - 60) % 32 < 8;
        let word = (40..360).contains(&x) && (x - 40) % 20 < 12;
        if line && word { INK } else { WHITE }
    }))
}

fn full_picture() -> Vec<u8> {
    png(RgbImage::from_fn(400, 600, |x, y| {
        if x.abs_diff(200).pow(2) + y.abs_diff(300).pow(2) < 160 * 160 {
            RED
        } else {
            BLUE
        }
    }))
}

fn two_page_scan() -> Vec<u8> {
    png(RgbImage::from_fn(800, 600, |x, _| {
        if x < 400 { BLUE } else { RED }
    }))
}

fn plain(mark: u8) -> Vec<u8> {
    png(RgbImage::from_pixel(60, 90, Rgb([mark, 90, 120])))
}

fn folder(path: PathBuf, pages: &[(&str, Vec<u8>)]) -> Result<PathBuf> {
    fs::create_dir_all(&path)?;
    for (name, data) in pages {
        fs::write(path.join(name), data)?;
    }
    Ok(path)
}

fn archive(path: PathBuf, pages: &[(&str, Vec<u8>)]) -> Result<PathBuf> {
    let mut out = ZipWriter::new(fs::File::create(&path)?);
    for (name, data) in pages {
        out.start_file(*name, SimpleFileOptions::default())?;
        out.write_all(data)?;
    }
    out.finish()?;
    Ok(path)
}

fn files(root: &Path) -> Result<BTreeMap<PathBuf, Vec<u8>>> {
    let mut all = BTreeMap::new();
    let mut todo = vec![root.to_owned()];
    while let Some(folder) = todo.pop() {
        for entry in fs::read_dir(folder)? {
            let path = entry?.path();
            if path.is_dir() {
                todo.push(path);
            } else {
                let data = fs::read(&path)?;
                all.insert(path, data);
            }
        }
    }
    Ok(all)
}

fn search(paths: &[PathBuf], lib: &Library) -> Result<Found> {
    look(paths, lib, &RUN, &|_, _| ())
}

fn chosen(book: &FoundBook) -> ImportBook {
    ImportBook {
        gallery: book.gallery.clone(),
        local: book.local.clone(),
        cover: CoverChoice::page(book.pick.page),
    }
}

fn begin(lib: &mut Library, books: Vec<ImportBook>, copy: bool) {
    describe(
        books
            .iter()
            .map(|book| (book.gallery.url.as_str(), &book.local)),
    );
    lib.imports
        .push(ImportJob::new("Manga".into(), books, 0, copy));
}

fn go_on(lib: &mut Library, downloads: &Path, most: usize) -> usize {
    for done in 0..most {
        let Some((book, copy)) = lib.next_import() else {
            return done;
        };
        let g = book.gallery.clone();
        let saved = admit(&g, copy.then_some(downloads), &RUN).ok();
        lib.finish_import(&g.url, saved);
    }
    most
}

fn restart(saved: &[u8]) -> Result<Library> {
    let lib: Library = serde_json::from_slice(saved)?;
    describe(
        lib.local_books
            .iter()
            .map(|(url, local)| (url.as_str(), local)),
    );
    Ok(lib)
}

fn titled<'a>(found: &'a Found, title: &str) -> &'a FoundBook {
    found
        .books
        .iter()
        .find(|book| book.gallery.title == title)
        .unwrap_or_else(|| panic!("{title} is missing"))
}

fn titles(books: &[Gallery]) -> Vec<&str> {
    let mut titles: Vec<_> = books.iter().map(|book| book.title.as_str()).collect();
    titles.sort_unstable();
    titles
}

#[test]
fn folders_one_big_folder_zip_and_cbz_import_together_with_names_read() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let pages = [
        ("10.png", plain(10)),
        ("2.png", plain(2)),
        ("1.png", plain(1)),
    ];
    let big = tmp.path().join("Manga");
    folder(
        big.join("[ito haru] Night Train Over the Ridge [English]"),
        &pages,
    )?;
    folder(
        big.join("deeper/[Blue Works (mori aki)] 夏の港 [Chinese]"),
        &pages,
    )?;
    let single = folder(tmp.path().join("ลมเหนือ"), &pages)?;
    let zip = archive(tmp.path().join("[kase] Paper Moon.zip"), &pages)?;
    let cbz = archive(tmp.path().join("Harbor Lights.cbz"), &pages)?;
    let mut lib = Library::default();
    let found = search(&[big, single, zip, cbz], &lib)?;
    assert!(found.unread.is_empty());
    assert!(found.groups.is_empty());

    begin(&mut lib, found.books.iter().map(chosen).collect(), false);
    go_on(&mut lib, tmp.path(), 10);
    assert_eq!(
        titles(&lib.entries),
        [
            "Harbor Lights",
            "Night Train Over the Ridge",
            "Paper Moon",
            "ลมเหนือ",
            "夏の港",
        ]
    );
    let train = &titled(&found, "Night Train Over the Ridge").gallery;
    assert!(train.tags.contains(&Tag::new("artist", "ito haru")));
    assert!(train.tags.contains(&Tag::new("language", "english")));
    let port = &titled(&found, "夏の港").gallery;
    assert!(port.tags.contains(&Tag::new("artist", "mori aki")));
    assert!(port.tags.contains(&Tag::new("group", "Blue Works")));
    assert!(port.tags.contains(&Tag::new("language", "chinese")));
    for book in &lib.entries {
        assert_eq!(book.site, Site::Local);
        for (n, mark) in [(1, 1), (2, 2), (3, 10)] {
            assert_eq!(read_page(book, n)?, plain(mark), "{} page {n}", book.title);
        }
    }
    Ok(())
}

#[test]
fn the_cover_skips_blank_and_text_pages_and_can_become_half_of_a_scan() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let book = folder(
        tmp.path().join("Tidal"),
        &[
            ("1.png", blank_page()),
            ("2.png", text_page()),
            ("3.png", full_picture()),
            ("4.png", two_page_scan()),
        ],
    )?;
    let words = folder(
        tmp.path().join("Letters"),
        &[("1.png", blank_page()), ("2.png", text_page())],
    )?;
    let mut lib = Library::default();
    let found = search(&[book, words], &lib)?;
    let pick = &titled(&found, "Tidal").pick;
    assert_eq!(pick.page, 3);
    assert!(pick.picture && pick.color);
    assert_eq!(pick.blank, [1]);
    assert_eq!(pick.text, [2]);
    let pick = &titled(&found, "Letters").pick;
    assert_eq!(pick.page, 2);
    assert!(!pick.picture);

    begin(&mut lib, found.books.iter().map(chosen).collect(), false);
    go_on(&mut lib, tmp.path(), 10);
    let g = titled(&found, "Tidal").gallery.clone();
    assert_eq!(lib.covers[&g.url], CoverChoice::page(3));

    for (part, color) in [(CoverPart::Left, BLUE), (CoverPart::Right, RED)] {
        lib.covers
            .insert(g.url.clone(), CoverChoice { page: 4, part });
        lib = restart(&serde_json::to_vec(&lib)?)?;
        let choice = lib.covers[&g.url];
        assert_eq!(choice, CoverChoice { page: 4, part });
        let scan = image::load_from_memory(&read_page(&g, choice.page)?)?;
        let half = cut(scan, choice.part).to_rgb8();
        assert_eq!(half.dimensions(), (400, 600));
        assert!(half.pixels().all(|pixel| *pixel == color), "{part:?}");
    }
    let scan = image::load_from_memory(&two_page_scan())?;
    assert_eq!(cut(scan, CoverPart::Whole).width(), 800);
    Ok(())
}

#[test]
fn a_stopped_import_goes_on_after_a_restart_without_doubles_or_touching_the_files() -> Result<()> {
    for copy in [false, true] {
        let tmp = tempfile::tempdir()?;
        let source = tmp.path().join("Manga");
        let downloads = tmp.path().join("Koma");
        for (at, name) in ["Aster", "Birch", "Cedar", "Dahlia"].iter().enumerate() {
            folder(
                source.join(name),
                &[
                    ("1.png", plain(at as u8 * 2)),
                    ("2.png", plain(at as u8 * 2 + 1)),
                ],
            )?;
        }
        archive(
            source.join("Elm.cbz"),
            &[("1.png", plain(40)), ("2.png", plain(41))],
        )?;
        let before = files(&source)?;
        let mut lib = Library::default();
        let found = search(std::slice::from_ref(&source), &lib)?;
        begin(&mut lib, found.books.iter().map(chosen).collect(), copy);

        assert_eq!(go_on(&mut lib, &downloads, 2), 2);
        let saved = serde_json::to_vec(&lib)?;
        assert_eq!(go_on(&mut lib, &downloads, 1), 1);
        drop(lib);

        let mut lib = restart(&saved)?;
        assert_eq!(lib.entries.len(), 2);
        assert_eq!((lib.imports[0].done(), lib.imports[0].total), (2, 5));
        assert_eq!(go_on(&mut lib, &downloads, 10), 3);
        assert!(lib.imports.is_empty());
        assert_eq!(
            titles(&lib.entries),
            ["Aster", "Birch", "Cedar", "Dahlia", "Elm"]
        );
        let urls: HashSet<_> = lib.entries.iter().map(|book| &book.url).collect();
        assert_eq!(urls.len(), 5);
        for book in &lib.entries {
            assert_eq!(book.pages, 2);
            assert_eq!(
                copy,
                Path::new(&book.cover).starts_with(fs::canonicalize(tmp.path())?.join("Koma"))
            );
            read_page(book, 2)?;
        }
        let copies = if copy { files(&downloads)?.len() } else { 0 };
        assert_eq!(copies, if copy { 5 } else { 0 });
        assert!(copy || !downloads.exists());

        let again = search(std::slice::from_ref(&source), &lib)?;
        assert!(again.books.is_empty());
        assert_eq!(again.already, 5);
        for book in lib.entries.clone() {
            lib.remove(&book.url);
        }
        assert_eq!(files(&source)?, before);
    }
    Ok(())
}

#[test]
fn a_paused_import_waits_and_a_failed_book_can_be_tried_again() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let first = folder(tmp.path().join("Aster"), &[("1.png", plain(1))])?;
    let second = folder(tmp.path().join("Birch"), &[("1.png", plain(2))])?;
    let mut lib = Library::default();
    let found = search(&[first.clone(), second], &lib)?;
    begin(&mut lib, found.books.iter().map(chosen).collect(), false);
    lib.imports[0].paused = true;
    let mut lib = restart(&serde_json::to_vec(&lib)?)?;
    assert_eq!(go_on(&mut lib, tmp.path(), 10), 0);

    lib.imports[0].paused = false;
    let away = tmp.path().join("away");
    fs::rename(&first, &away)?;
    go_on(&mut lib, tmp.path(), 10);
    assert_eq!(titles(&lib.entries), ["Birch"]);
    assert_eq!(lib.imports[0].failed.len(), 1);

    fs::rename(&away, &first)?;
    lib.imports[0].try_again();
    go_on(&mut lib, tmp.path(), 10);
    assert_eq!(titles(&lib.entries), ["Aster", "Birch"]);
    assert!(lib.imports.is_empty());
    Ok(())
}

#[test]
fn doubles_damaged_pictures_and_unreadable_files_are_pointed_out() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut broken = plain(2);
    broken.truncate(45);
    let root = tmp.path().join("Manga");
    folder(root.join("[ito haru] Night Train"), &[("1.png", plain(1))])?;
    folder(root.join("Harbor"), &[("1.png", plain(3))])?;
    folder(root.join("old/Harbor"), &[("1.png", plain(3))])?;
    folder(
        root.join("Tidal"),
        &[
            ("1.png", plain(1)),
            ("2.png", broken.clone()),
            ("3.png", plain(3)),
        ],
    )?;
    folder(root.join("Ruined"), &[("1.png", broken)])?;
    fs::write(root.join("Packed.rar"), b"Rar!")?;
    let mut lib = Library {
        entries: vec![Gallery {
            site: Site::Ex,
            url: "https://exhentai.org/g/1/0123456789/".into(),
            title: "[ito haru] Night Train".into(),
            cover: String::new(),
            pages: 1,
            tags: vec![],
        }],
        ..Library::default()
    };
    let found = search(std::slice::from_ref(&root), &lib)?;
    assert_eq!(found.books.len(), 4);
    assert_eq!(
        titled(&found, "Night Train").twin,
        Some(Twin::Library(Site::Ex))
    );
    let harbors: Vec<_> = found
        .books
        .iter()
        .filter(|book| book.gallery.title == "Harbor")
        .map(|book| book.twin)
        .collect();
    assert_eq!(harbors, [None, Some(Twin::Import)]);
    let mut unread: Vec<_> = found.unread.iter().map(|file| file.name.as_str()).collect();
    unread.sort_unstable();
    assert_eq!(unread, ["Packed.rar", "Ruined"]);

    let tidal = titled(&found, "Tidal");
    assert_eq!((tidal.damaged, tidal.gallery.pages), (1, 2));
    begin(&mut lib, vec![chosen(tidal)], false);
    go_on(&mut lib, tmp.path(), 10);
    let lib = restart(&serde_json::to_vec(&lib)?)?;
    let book = lib.entries.last().unwrap();
    assert_eq!(read_page(book, 1)?, plain(1));
    assert_eq!(read_page(book, 2)?, plain(3));
    assert!(read_page(book, 3).is_err());
    Ok(())
}

#[test]
fn a_second_folder_added_to_an_open_review_finds_the_same_doubles() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let first = tmp.path().join("First");
    let second = tmp.path().join("Second");
    for (root, title, mark) in [
        (&first, "Tidal", 1),
        (&first, "Harbor", 2),
        (&second, "Tidal", 3),
        (&second, "Meadow", 4),
        (&second, "Lantern", 5),
    ] {
        folder(
            root.join(title),
            &[("1.png", plain(mark)), ("2.png", plain(mark + 10))],
        )?;
    }
    let mut lib = Library::default();
    let mut review = search(std::slice::from_ref(&first), &lib)?;
    let more = search(std::slice::from_ref(&second), &lib)?;
    assert!(
        review
            .books
            .iter()
            .chain(&more.books)
            .all(|book| book.twin.is_none())
    );
    for (title, id) in [("Harbor", 1), ("Meadow", 2)] {
        lib.entries.push(Gallery {
            site: Site::Nh,
            url: format!("https://nhentai.net/g/{id}/"),
            title: title.into(),
            cover: String::new(),
            pages: 2,
            tags: Vec::new(),
        });
    }
    let doubles = |found: &Found| {
        found
            .books
            .iter()
            .map(|book| (book.gallery.url.clone(), book.twin))
            .collect::<Vec<_>>()
    };
    let expected = [
        (&first, "Harbor", Some(Twin::Library(Site::Nh))),
        (&first, "Tidal", None),
        (&second, "Lantern", None),
        (&second, "Meadow", Some(Twin::Library(Site::Nh))),
        (&second, "Tidal", Some(Twin::Import)),
    ]
    .map(|(root, title, twin)| {
        let path = root.join(title).canonicalize().unwrap();
        (path.to_str().unwrap().to_owned(), twin)
    });
    review.merge(more.clone(), &lib);
    assert_eq!(doubles(&review), expected);
    review.merge(more, &lib);
    assert_eq!(doubles(&review), expected);
    assert_eq!(doubles(&search(&[first, second], &lib)?), expected);
    Ok(())
}

#[test]
fn chapters_inside_a_folder_can_be_one_book_or_several() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("Manga");
    let long = root.join("Long Road");
    for chapter in [1, 2, 10] {
        folder(
            long.join(format!("Chapter {chapter}")),
            &[("1.png", plain(chapter))],
        )?;
    }
    let mut lib = Library::default();
    let found = search(std::slice::from_ref(&root), &lib)?;
    assert_eq!(found.books.len(), 3);
    assert_eq!(found.groups.len(), 1);
    let group = &found.groups[0];
    assert!(group.together);
    assert_eq!(group.parts.len(), 3);
    assert_eq!(group.whole.gallery.title, "Long Road");
    assert_ne!(group.whole.local, LocalBook::default());

    let mut apart = Library::default();
    begin(&mut apart, found.books.iter().map(chosen).collect(), false);
    go_on(&mut apart, tmp.path(), 10);
    assert_eq!(apart.entries.len(), 3);

    begin(&mut lib, vec![chosen(&group.whole)], false);
    go_on(&mut lib, tmp.path(), 10);
    let mut lib = restart(&serde_json::to_vec(&lib)?)?;
    assert_eq!(lib.entries.len(), 1);
    for (n, chapter) in [(1, 1), (2, 2), (3, 10)] {
        assert_eq!(read_page(&lib.entries[0], n)?, plain(chapter));
    }

    folder(long.join("Chapter 11"), &[("1.png", plain(11))])?;
    let more = search(std::slice::from_ref(&root), &lib)?;
    assert!(more.books.is_empty() && more.groups.is_empty());
    assert_eq!(more.known.len(), 1);
    let grown = &more.known[0];
    lib.refresh_local(
        &grown.gallery.url,
        grown.gallery.pages,
        grown.local.clone(),
        CoverChoice::page(grown.pick.page),
    );
    let lib = restart(&serde_json::to_vec(&lib)?)?;
    assert_eq!(lib.entries.len(), 1);
    assert_eq!(read_page(&lib.entries[0], 4)?, plain(11));
    Ok(())
}

fn encoded(picture: &[u8], format: ImageFormat) -> Vec<u8> {
    let mut out = Cursor::new(Vec::new());
    image::load_from_memory(picture)
        .unwrap()
        .write_to(&mut out, format)
        .unwrap();
    out.into_inner()
}

fn pixels(data: &[u8]) -> RgbImage {
    image::load_from_memory(data).unwrap().to_rgb8()
}

#[test]
fn bmp_and_tiff_scans_import_from_a_folder_and_a_zip() -> Result<()> {
    let drawn = [blank_page(), text_page(), full_picture(), two_page_scan()];
    for (format, ext) in [
        (ImageFormat::Bmp, "bmp"),
        (ImageFormat::Bmp, "BMP"),
        (ImageFormat::Tiff, "tif"),
        (ImageFormat::Tiff, "TIFF"),
    ] {
        for copy in [false, true] {
            let tmp = tempfile::tempdir()?;
            let source = tmp.path().join("Scans");
            let downloads = tmp.path().join("Koma");
            let data: Vec<_> = drawn.iter().map(|page| encoded(page, format)).collect();
            let names: Vec<_> = (1..=4).map(|n| format!("{n}.{ext}")).collect();
            let pages: Vec<_> = names
                .iter()
                .map(String::as_str)
                .zip(data.iter().cloned())
                .collect();
            folder(source.join("Loose Leaves"), &pages)?;
            archive(source.join("Packed Leaves.zip"), &pages)?;
            let before = files(&source)?;
            let mut lib = Library::default();
            let found = search(std::slice::from_ref(&source), &lib)?;
            assert!(found.unread.is_empty(), "{:?}", found.unread);
            assert_eq!(found.books.len(), 2);
            for book in &found.books {
                assert_eq!((book.gallery.pages, book.damaged), (4, 0), "{ext}");
                assert_eq!(book.pick.page, 3);
                assert_eq!(
                    (&book.pick.blank[..], &book.pick.text[..]),
                    (&[1][..], &[2][..])
                );
            }
            begin(&mut lib, found.books.iter().map(chosen).collect(), copy);
            go_on(&mut lib, &downloads, 10);
            let lib = restart(&serde_json::to_vec(&lib)?)?;
            assert_eq!(titles(&lib.entries), ["Loose Leaves", "Packed Leaves"]);
            for book in &lib.entries {
                assert_eq!(lib.covers[&book.url], CoverChoice::page(3));
                for (at, page) in data.iter().enumerate() {
                    assert_eq!(&read_page(book, at + 1)?, page);
                    assert_eq!(pixels(page), pixels(&drawn[at]));
                }
                let scan = image::load_from_memory(&read_page(book, 4)?)?;
                let half = cut(scan, CoverPart::Right).to_rgb8();
                assert_eq!(half.dimensions(), (400, 600));
                assert!(half.pixels().all(|pixel| *pixel == RED));
            }
            assert_eq!(files(&source)?, before);
        }
    }
    Ok(())
}

#[test]
fn a_folder_can_mix_jpeg_bmp_and_tiff() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let pages = [
        ("1.jpg", encoded(&plain(1), ImageFormat::Jpeg)),
        ("2.bmp", encoded(&plain(2), ImageFormat::Bmp)),
        ("3.TIF", encoded(&plain(3), ImageFormat::Tiff)),
        ("10.jpg", encoded(&plain(10), ImageFormat::Jpeg)),
    ];
    let mixed = folder(tmp.path().join("Mixed"), &pages)?;
    fs::write(mixed.join("11.avif"), b"another format")?;
    let foreign = folder(
        tmp.path().join("Foreign"),
        &[("1.heic", b"another format".to_vec())],
    )?;
    let before = files(tmp.path())?;
    let mut lib = Library::default();
    let found = search(&[mixed, foreign], &lib)?;
    assert_eq!(found.books.len(), 1);
    assert_eq!(
        (found.books[0].gallery.pages, found.books[0].damaged),
        (4, 1)
    );
    let unread: Vec<_> = found.unread.iter().map(|file| file.name.as_str()).collect();
    assert_eq!(unread, ["Foreign"]);
    begin(&mut lib, found.books.iter().map(chosen).collect(), false);
    go_on(&mut lib, tmp.path(), 10);
    for (at, (name, data)) in pages.iter().enumerate() {
        assert_eq!(&read_page(&lib.entries[0], at + 1)?, data, "{name}");
    }
    assert_eq!(files(tmp.path())?, before);
    Ok(())
}

#[test]
fn a_large_uncompressed_scan_is_a_page_like_any_other() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let large = encoded(
        &png(RgbImage::from_pixel(4000, 3500, BLUE)),
        ImageFormat::Bmp,
    );
    assert!(large.len() > 40_000_000);
    let source = folder(tmp.path().join("Large"), &[("1.bmp", large.clone())])?;
    let mut lib = Library::default();
    let found = search(&[source], &lib)?;
    begin(&mut lib, found.books.iter().map(chosen).collect(), true);
    go_on(&mut lib, &tmp.path().join("Koma"), 10);
    assert!(lib.imports.is_empty());
    assert!(read_page(&lib.entries[0], 1)? == large);
    Ok(())
}

#[test]
fn a_tiff_with_several_pages_is_pointed_out() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let single = encoded(&plain(7), ImageFormat::Tiff);
    assert!(single.starts_with(b"II"));
    let start = u32::from_le_bytes(single[4..8].try_into()?) as usize;
    let fields = u16::from_le_bytes(single[start..start + 2].try_into()?) as usize;
    let next = start + 2 + 12 * fields;
    let mut double = single.clone();
    double.resize(single.len().next_multiple_of(2), 0);
    let second = double.len() as u32;
    double.extend_from_slice(&single[start..next + 4]);
    double[next..next + 4].copy_from_slice(&second.to_le_bytes());
    let source = folder(
        tmp.path().join("Fax"),
        &[("1.tif", single), ("2.tif", double)],
    )?;
    let found = search(&[source], &Library::default())?;
    assert_eq!(found.books[0].gallery.pages, 2);
    let unread: Vec<_> = found.unread.iter().map(|file| file.name.as_str()).collect();
    assert_eq!(unread, ["2.tif"]);
    Ok(())
}

#[test]
fn an_older_library_book_gains_its_bmp_pages_and_a_cover() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let source = folder(
        tmp.path().join("Tidal"),
        &[
            ("1.png", blank_page()),
            ("2.bmp", encoded(&full_picture(), ImageFormat::Bmp)),
        ],
    )?;
    let mut old = search(&[source], &Library::default())?.books[0]
        .gallery
        .clone();
    old.pages = 1;
    let mut lib = Library {
        entries: vec![old.clone()],
        ..Library::default()
    };
    let (pages, pick) = recount(&old)?;
    assert_eq!((pages, pick.page), (2, 2));
    lib.refresh_local(
        &old.url,
        pages,
        LocalBook::default(),
        CoverChoice::page(pick.page),
    );
    assert_eq!(lib.covers[&old.url], CoverChoice::page(2));
    assert_eq!(
        pixels(&read_page(&lib.entries[0], 2)?),
        pixels(&full_picture())
    );
    Ok(())
}

#[test]
fn a_jpeg_that_is_cut_short_after_the_cover_counts_as_damaged() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let whole = encoded(&full_picture(), ImageFormat::Jpeg);
    let mut short = whole.clone();
    short.truncate(whole.len() / 2);
    let mut emptied = whole.clone();
    let half = whole.len() / 2;
    emptied[half..].fill(0);
    let pages = [
        ("1.jpg", whole.clone()),
        ("2.jpg", short),
        ("3.jpg", emptied),
        ("4.jpg", whole.clone()),
    ];
    let loose = folder(tmp.path().join("Loose"), &pages)?;
    let packed = archive(tmp.path().join("Packed.cbz"), &pages)?;
    let found = search(&[loose, packed], &Library::default())?;
    assert_eq!(found.books.len(), 2);
    for book in &found.books {
        assert_eq!((book.gallery.pages, book.damaged), (2, 2));
        assert_eq!(book.pick.page, 1);
    }
    Ok(())
}
