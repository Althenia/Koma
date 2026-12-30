use anyhow::Result;
use image::{DynamicImage, ImageFormat, Rgb, RgbImage};
use koma_domain::{
    Gallery, Library, ReaderFit, ReaderOptions, ReadingMode, Site, Tag, page_at, page_size,
};
use koma_provider::{archive_from_pages, archive_path, read_page};
use std::{fs, io::Cursor};

fn book(id: usize) -> Gallery {
    Gallery {
        url: format!("https://nhentai.net/g/{id}/"),
        site: Site::Nh,
        title: format!("Volume {id}"),
        cover: String::new(),
        pages: 5,
        tags: vec![],
    }
}

#[test]
fn directions_survive_a_restart_and_never_move_the_anchor() -> Result<()> {
    use ReadingMode::*;
    let mut lib: Library = serde_json::from_str(r#"{"rtl":true,"spread":true,"fit":"Width"}"#)?;
    let g = book(7);
    lib.read(&g, 2);
    assert_eq!(lib.reading_mode(false), SpreadRtl);
    assert_eq!(lib.fit, ReaderFit::Width);
    for (mode, pages, right) in [
        (Vertical, vec![2], 3),
        (Horizontal, vec![2], 3),
        (HorizontalRtl, vec![2], 1),
        (Single, vec![2], 3),
        (SingleRtl, vec![2], 1),
        (Width, vec![2], 3),
        (WidthRtl, vec![2], 1),
        (Spread, vec![2, 3], 4),
        (SpreadRtl, vec![3, 2], 1),
    ] {
        lib.select_mode(mode, false);
        lib = serde_json::from_slice(&serde_json::to_vec(&lib)?)?;
        assert_eq!(lib.reading_mode(true), mode);
        assert_eq!(lib.progress[&g.url], 2);
        assert_eq!(mode.pages(2, 5, false, |_| false), pages);
        assert_eq!(mode.turn(2, 5, 1, false, |_| false), right);
    }
    lib.reader.by_orientation = true;
    lib.select_mode(Vertical, true);
    lib.select_mode(Spread, false);
    assert_eq!(lib.reading_mode(true), Vertical);
    assert_eq!(lib.reading_mode(false), Spread);
    assert_eq!(lib.progress[&g.url], 2);
    Ok(())
}

#[test]
fn spreads_have_no_phantom_page_and_a_solo_cover_is_reversible() {
    use ReadingMode::*;
    for (mode, step) in [(Spread, 1), (SpreadRtl, -1)] {
        for (count, solo, anchors) in [
            (5, false, vec![1, 3, 5]),
            (6, true, vec![1, 2, 4, 6]),
            (1, true, vec![1]),
            (2, true, vec![1, 2]),
        ] {
            let mut p = 1;
            assert_eq!(mode.turn(p, count, -step, solo, |_| false), 1);
            for &target in &anchors {
                assert_eq!(p, target);
                p = mode.turn(p, count, step, solo, |_| false);
            }
            assert_eq!(p, count);
            assert_eq!(mode.pages(p, count, solo, |_| false), [count]);
            for &target in anchors.iter().rev() {
                assert_eq!(p, target);
                p = mode.turn(p, count, -step, solo, |_| false);
            }
            assert_eq!(p, 1);
        }
        assert_eq!(mode.pages(1, 5, true, |_| false), [1]);
        assert!(mode.pages(1, 0, true, |_| false).is_empty());
        assert_eq!(mode.turn(1, 0, step, true, |_| false), 0);
        assert_eq!(mode.turn(4, 5, step, false, |_| false), 4);
    }
}

#[test]
fn scrubber_reaches_every_page_in_both_directions() {
    for i in 0..=400 {
        assert_eq!(page_at(i as f32 / 400., 401, false), i + 1);
        assert_eq!(page_at(i as f32 / 400., 401, true), 401 - i);
    }
    assert_eq!(page_at(-1., 15, false), 1);
    assert_eq!(page_at(2., 15, false), 15);
    assert_eq!(page_at(0.5, 1, false), 1);
    assert_eq!(page_at(0.5, 0, true), 0);
}

#[test]
fn render_size_fits_tall_pages_and_never_stretches_a_spread() {
    assert_eq!(
        page_size((600, 2400), (960., 600.), ReaderFit::Contain),
        (150., 600.)
    );
    assert_eq!(
        page_size((600, 2400), (960., 600.), ReaderFit::Width),
        (960., 3840.)
    );
    assert_eq!(
        page_size((800, 400), (480., 600.), ReaderFit::Contain),
        (480., 240.)
    );
}

#[test]
fn webtoon_detection_is_opt_in_and_adjacent_books_keep_their_own_position() {
    let mut a = book(1);
    a.tags.push(Tag::new("tag", "webtoon"));
    let b = book(2);
    let mut local = book(3);
    local.site = Site::Local;
    let mut next = book(4);
    next.site = Site::Local;
    let mut lib = Library::default();
    for g in [&a, &local, &b, &next] {
        lib.keep(g);
    }
    lib.read(&b, 4);
    assert!(!lib.reader.webtoon(&a));
    lib.reader.auto_webtoon = true;
    assert!(lib.reader.webtoon(&a));
    assert!(!lib.reader.webtoon(&b));
    assert_eq!(lib.adjacent_book(&a, 1).unwrap().url, b.url);
    assert_eq!(lib.adjacent_book(&next, -1).unwrap().url, local.url);
    assert!(lib.adjacent_book(&local, -1).is_none());
    assert!(lib.adjacent_book(&b, 1).is_none());
    assert_eq!(lib.progress[&b.url], 4);
    assert!(!lib.progress.contains_key(&next.url));
    assert_eq!(ReaderOptions::default().preload(false), 1);
    assert_eq!(ReaderOptions::default().preload(true), 3);
}

#[test]
fn missing_image_then_offline_retry_opens_the_exact_saved_page() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let g = book(42);
    let mut lib = Library::default();
    lib.read(&g, 4);
    let mut reopened: Library = serde_json::from_slice(&serde_json::to_vec(&lib)?)?;
    let p = reopened.progress[&g.url];
    let path = archive_path(&g, dir.path())?;
    fs::write(&path, b"truncated")?;
    assert!(read_page(&g, p, dir.path()).is_err());
    assert_eq!(reopened.progress[&g.url], 4);
    fs::remove_file(path)?;
    archive_from_pages(
        &g,
        dir.path(),
        false,
        |n| {
            let mut bytes = Cursor::new(Vec::new());
            let img = DynamicImage::ImageRgb8(RgbImage::from_pixel(8, 8, Rgb([n as u8, 0, 0])));
            img.write_to(&mut bytes, ImageFormat::Png)?;
            Ok(bytes.into_inner())
        },
        |_| Ok(()),
    )?;
    for target in [p, 1, 5] {
        let bytes = read_page(&g, target, dir.path())?;
        assert_eq!(
            image::load_from_memory(&bytes)?.to_rgb8().get_pixel(0, 0).0[0],
            target as u8
        );
        reopened.read(&g, target);
    }
    assert_eq!(reopened.progress[&g.url], 5);
    assert_eq!(reopened.history, [g.url]);
    Ok(())
}

#[test]
fn refresh_takes_public_tags_from_the_provider_and_private_ones_only_from_the_saved_book() {
    let mut prior = book(4);
    prior.tags = vec![
        Tag::new("artist", "old"),
        Tag::new("local", "reading group"),
    ];
    let mut fresh = book(4);
    fresh.tags = vec![Tag::new("artist", "new"), Tag::new("local", "forged")];
    fresh.restore_local_tags(&prior);
    fresh.restore_local_tags(&prior);
    assert_eq!(
        fresh.tags,
        [
            Tag::new("artist", "new"),
            Tag::new("local", "reading group")
        ]
    );
    let mut other = book(8);
    other.restore_local_tags(&prior);
    assert!(other.tags.is_empty());
}
