use koma_restore::*;
use std::fs;
use std::path::Path;

fn page(book: &str, i: u32) -> PageId {
    PageId::new(book, i, format!("{:03}.png", i + 1))
}

fn key(book: &str, i: u32, seed: u64) -> VariantKey {
    VariantKey::new(
        &format!("src-{book}-{i}"),
        &page(book, i),
        &Recipe::auto().with_seed(seed),
        None,
        &Revisions::default(),
    )
}

/// A noisy picture so PNG files have distinct, realistic sizes.
fn picture(seed: u64, layout: Layout) -> Raster {
    let mut rng = synth::Rng::new(seed);
    let mut r = Raster::new(64, 48, layout);
    for v in r.data.iter_mut() {
        *v = rng.int(0, 256) as u8;
    }
    r
}

fn bytes_on_disk(dir: &Path) -> u64 {
    fs::read_dir(dir.join("variants"))
        .unwrap()
        .flatten()
        .map(|e| e.metadata().unwrap().len())
        .sum()
}

#[test]
fn commits_read_back_exactly_in_every_layout() {
    let dir = tempfile::tempdir().unwrap();
    let (mut s, _) = Store::open(dir.path()).unwrap();
    for (i, layout) in [Layout::Gray, Layout::GrayAlpha, Layout::Rgb, Layout::Rgba]
        .into_iter()
        .enumerate()
    {
        let pic = picture(i as u64, layout);
        let e = s
            .commit(&key("b", i as u32, 0), &pic, Kind::Preview)
            .unwrap();
        assert_eq!((e.width, e.height, e.layout), (64, 48, layout));
        assert_eq!(s.read(&e.id).unwrap(), pic);
        assert_eq!(e.bytes, fs::metadata(s.path(&e.id)).unwrap().len());
    }
    assert!(
        fs::read_dir(dir.path().join("tmp"))
            .unwrap()
            .next()
            .is_none(),
        "no temporary files left"
    );
}

#[test]
fn committing_the_same_key_again_keeps_one_file_and_can_upgrade_it() {
    let dir = tempfile::tempdir().unwrap();
    let (mut s, _) = Store::open(dir.path()).unwrap();
    let k = key("b", 0, 0);
    let a = s
        .commit(&k, &picture(1, Layout::Gray), Kind::Preview)
        .unwrap();
    let b = s
        .commit(&k, &picture(1, Layout::Gray), Kind::Accepted)
        .unwrap();
    assert_eq!(a.id, b.id);
    assert_eq!(b.kind, Kind::Accepted);
    assert_eq!(s.usage().files, 1);
}

#[test]
fn empty_or_broken_results_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let (mut s, _) = Store::open(dir.path()).unwrap();
    let mut bad = picture(1, Layout::Rgb);
    bad.data.pop();
    assert!(s.commit(&key("b", 0, 0), &bad, Kind::Preview).is_err());
    assert!(
        s.commit(
            &key("b", 0, 0),
            &Raster::new(0, 0, Layout::Gray),
            Kind::Preview
        )
        .is_err()
    );
    assert_eq!(s.usage().files, 0);
}

#[test]
fn the_disk_limit_evicts_oldest_previews_and_reports_exact_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let (mut s, _) = Store::open(dir.path()).unwrap();
    let keep = s
        .commit(&key("b", 0, 0), &picture(10, Layout::Rgb), Kind::Accepted)
        .unwrap();
    let mut previews = Vec::new();
    for i in 1..6 {
        previews.push(
            s.commit(
                &key("b", i, 0),
                &picture(10 + i as u64, Layout::Rgb),
                Kind::Preview,
            )
            .unwrap(),
        );
    }
    // Reading the first preview makes it recently used.
    s.read(&previews[0].id).unwrap();
    let before = bytes_on_disk(dir.path());
    let limit = keep.bytes + previews[0].bytes + previews[4].bytes;
    let reclaim = s.set_limit(Some(limit)).unwrap();
    let after = bytes_on_disk(dir.path());
    assert_eq!(
        reclaim.bytes,
        before - after,
        "reported bytes match what left the disk"
    );
    assert_eq!(reclaim.files, 3);
    assert!(
        s.get(&keep.id).is_some(),
        "accepted results are never evicted"
    );
    assert!(s.get(&previews[0].id).is_some() && s.get(&previews[4].id).is_some());
    assert!(s.usage().total() <= limit);

    // Accepted results stay even when they alone exceed the limit.
    let r = s.set_limit(Some(1)).unwrap();
    assert_eq!(r.files, 2);
    assert_eq!(
        s.usage(),
        Usage {
            accepted: keep.bytes,
            previews: 0,
            files: 1
        }
    );
}

#[test]
fn clearing_previews_and_reverting_a_book_report_reclaimed_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let (mut s, _) = Store::open(dir.path()).unwrap();
    let a = s
        .commit(&key("one", 0, 0), &picture(1, Layout::Gray), Kind::Accepted)
        .unwrap();
    let b = s
        .commit(&key("one", 1, 0), &picture(2, Layout::Gray), Kind::Preview)
        .unwrap();
    let c = s
        .commit(&key("two", 0, 0), &picture(3, Layout::Gray), Kind::Preview)
        .unwrap();
    assert_eq!(
        s.clear_previews().unwrap(),
        Reclaim {
            files: 2,
            bytes: b.bytes + c.bytes
        }
    );
    assert_eq!(
        s.revert_book("one").unwrap(),
        Reclaim {
            files: 1,
            bytes: a.bytes
        }
    );
    assert_eq!(
        s.revert_book("one").unwrap(),
        Reclaim::default(),
        "repeating is harmless"
    );
    assert_eq!(bytes_on_disk(dir.path()), 0);
}

#[test]
fn opening_repairs_interrupted_writes_and_damaged_files() {
    let dir = tempfile::tempdir().unwrap();
    let (good, broken) = {
        let (mut s, _) = Store::open(dir.path()).unwrap();
        let good = s
            .commit(&key("b", 0, 0), &picture(1, Layout::Rgb), Kind::Accepted)
            .unwrap();
        let broken = s
            .commit(&key("b", 1, 0), &picture(2, Layout::Rgb), Kind::Preview)
            .unwrap();
        (good, broken)
    };
    fs::write(dir.path().join("tmp").join("half.png"), b"partial").unwrap();
    fs::write(dir.path().join("variants").join("unknown.png"), b"orphan").unwrap();
    let f = fs::OpenOptions::new()
        .write(true)
        .open(
            dir.path()
                .join("variants")
                .join(format!("{}.png", broken.id)),
        )
        .unwrap();
    f.set_len(10).unwrap();

    let (mut s, opened) = Store::open(dir.path()).unwrap();
    assert_eq!(
        (opened.temporary, opened.dropped, opened.orphans),
        (1, 1, 1)
    );
    assert_eq!(opened.reclaimed.bytes, 7 + 6 + 10);
    assert!(s.get(&broken.id).is_none());
    assert_eq!(s.read(&good.id).unwrap(), picture(1, Layout::Rgb));
}

#[test]
fn a_damaged_result_is_reported_not_shown() {
    let dir = tempfile::tempdir().unwrap();
    let (mut s, _) = Store::open(dir.path()).unwrap();
    let e = s
        .commit(&key("b", 0, 0), &picture(1, Layout::Gray), Kind::Preview)
        .unwrap();
    let mut bytes = fs::read(s.path(&e.id)).unwrap();
    let n = bytes.len();
    bytes[n / 2] ^= 0xff;
    fs::write(s.path(&e.id), bytes).unwrap();
    assert!(matches!(s.read(&e.id), Err(Error::Corrupt(_))));
}

#[test]
fn originals_stay_byte_for_byte_and_changed_sources_drop_their_results() {
    let dir = tempfile::tempdir().unwrap();
    let library = dir.path().join("library");
    fs::create_dir_all(&library).unwrap();
    let original = picture(5, Layout::Rgb).encode_png().unwrap();
    fs::write(library.join("001.png"), &original).unwrap();
    let before = digest(&fs::read(library.join("001.png")).unwrap());

    let (mut s, _) = Store::open(&dir.path().join("restore")).unwrap();
    let source = digest(&original);
    let k = VariantKey::new(
        &source,
        &page("b", 0),
        &Recipe::auto(),
        None,
        &Revisions::default(),
    );
    let e = s
        .commit(&k, &picture(6, Layout::Rgb), Kind::Accepted)
        .unwrap();
    s.accept(&e.id).unwrap();
    s.revert_book("b").unwrap();
    assert_eq!(digest(&fs::read(library.join("001.png")).unwrap()), before);
    assert_eq!(
        fs::read_dir(&library).unwrap().count(),
        1,
        "nothing written beside originals"
    );

    let e = s
        .commit(&k, &picture(6, Layout::Rgb), Kind::Preview)
        .unwrap();
    assert_eq!(
        s.drop_changed_source(&page("b", 0), &source).unwrap(),
        Reclaim::default()
    );
    let r = s.drop_changed_source(&page("b", 0), "new-digest").unwrap();
    assert_eq!(
        r,
        Reclaim {
            files: 1,
            bytes: e.bytes
        }
    );
}

#[test]
fn the_accepted_result_of_a_page_is_found() {
    let dir = tempfile::tempdir().unwrap();
    let (mut s, _) = Store::open(dir.path()).unwrap();
    s.commit(&key("b", 0, 1), &picture(1, Layout::Gray), Kind::Preview)
        .unwrap();
    assert!(s.accepted(&page("b", 0)).is_none());
    let e = s
        .commit(&key("b", 0, 2), &picture(2, Layout::Gray), Kind::Preview)
        .unwrap();
    s.accept(&e.id).unwrap();
    assert_eq!(s.accepted(&page("b", 0)).unwrap().id, e.id);
    s.unaccept(&e.id).unwrap();
    assert!(s.accepted(&page("b", 0)).is_none());
}
