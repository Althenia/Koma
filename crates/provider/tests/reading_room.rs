use anyhow::{Result, bail};
use image::{DynamicImage, ImageFormat};
use koma_domain::{
    Gallery, Library, LibraryView, Query, Site, SortOrder, Tag, interleave_results,
    rank_suggestions, spread_pages, step_page,
};
use koma_provider::{account, archive_from_pages, archive_path, read_page};
use serde_json::json;
use std::{fs, io::Cursor};

fn book(n: usize) -> Gallery {
    Gallery {
        site: Site::Eh,
        url: format!("https://e-hentai.org/g/{n}/abc/"),
        title: format!("雲と汽車 {n}"),
        cover: String::new(),
        pages: 2,
        tags: vec![Tag::new("artist", "Mio Arai")],
    }
}

fn page() -> Result<Vec<u8>> {
    let mut out = Cursor::new(Vec::new());
    DynamicImage::new_rgb8(32, 24).write_to(&mut out, ImageFormat::Png)?;
    Ok(out.into_inner())
}

#[test]
fn one_forum_login_serves_both_gallery_hosts_and_never_nh() {
    let forum = json!({"cookie":"ipb_member_id=42; ipb_pass_hash=example; igneous=sample"});
    let nh = json!({"access_token":"example"});
    for host in [Site::Eh, Site::Ex] {
        assert_eq!(
            account::header(host, &forum),
            Some((
                "Cookie",
                "ipb_member_id=42; ipb_pass_hash=example; igneous=sample".into()
            ))
        );
        assert!(account::header(host, &nh).is_none());
    }
    assert!(account::header(Site::Nh, &forum).is_none());
    assert_eq!(
        account::header(Site::Nh, &nh),
        Some(("Authorization", "User example".into()))
    );
}

#[test]
fn malformed_credentials_are_not_request_headers() {
    for bad in [
        "",
        "other=1",
        "ipb_member_id=1; ipb_pass_hash=a\r\nX-Test: no",
    ] {
        for host in [Site::Eh, Site::Ex] {
            assert!(account::header(host, &json!({"cookie":bad})).is_none());
        }
    }
    for bad in ["", "\n", "bad\r\nX-Test: no"] {
        assert!(account::header(Site::Nh, &json!({"access_token":bad})).is_none());
    }
}

#[test]
fn most_recent_means_added_read_or_shelved_not_provider_order() -> Result<()> {
    let mut l = Library::default();
    for id in [2, 1, 3] {
        l.keep(&book(id));
    }
    for id in [3, 2, 1] {
        l.read(&book(id), 1);
    }
    l.favorites = vec![book(3).url, book(1).url];
    l.later = vec![book(1).url, book(2).url];
    let l: Library = serde_json::from_slice(&serde_json::to_vec(&l)?)?;
    for (view, order) in [
        (LibraryView::Library, vec![3, 1, 2]),
        (LibraryView::History, vec![1, 2, 3]),
        (LibraryView::Favorites, vec![1, 3]),
        (LibraryView::Later, vec![2, 1]),
    ] {
        let urls = l
            .filtered(view, &Query::default(), SortOrder::Recent)
            .into_iter()
            .map(|g| g.url.clone())
            .collect::<Vec<_>>();
        assert_eq!(
            urls,
            order.iter().map(|i| book(*i).url).collect::<Vec<_>>(),
            "{view:?}"
        );
    }
    Ok(())
}

#[test]
fn suggestions_deduplicate_by_namespace_and_query_can_span_title_and_artist() {
    let mut q = Query {
        text: "arai".into(),
        ..Query::default()
    };
    let tags = [
        Tag::new("artist", "mio arai"),
        Tag::new("artist", "MIO ARAI"),
        Tag::new("group", "mio arai"),
    ];
    assert_eq!(rank_suggestions(&tags, &q, 8).len(), 2);
    q.text = "雲と汽車 arai".into();
    assert!(book(3).matches_query(&q));
    q.text = "雲と汽車 nowhere".into();
    assert!(!book(3).matches_query(&q));
}

#[test]
fn overlapping_pages_do_not_repeat_a_gallery() {
    let found = interleave_results(&[(Site::Eh, vec![book(1), book(2), book(2), book(3)])]);
    assert_eq!(
        found.iter().map(|g| g.url.clone()).collect::<Vec<_>>(),
        [book(1).url, book(2).url, book(3).url]
    );
}

#[test]
fn progress_never_escapes_the_book_or_advances_for_missing_metadata() {
    let mut l = Library::default();
    let mut g = book(1);
    l.read(&g, 900);
    assert_eq!(l.progress[&g.url], 2);
    l.read(&g, 0);
    assert_eq!(l.progress[&g.url], 1);
    g.pages = 0;
    l.read(&g, 80);
    assert_eq!(l.progress[&g.url], 1);
    assert_eq!(step_page(1, 5, -1, true, false), 1);
    assert_eq!(step_page(3, 5, -1, true, true), 5);
    assert_eq!(spread_pages(5, 5, true), [5]);
    assert!(spread_pages(1, 0, false).is_empty());
}

#[test]
fn timeout_and_cancellation_leave_no_partial_or_completed_archive() -> Result<()> {
    let dir = tempfile::tempdir()?;
    for case in 1..=2 {
        let g = book(case);
        let r = archive_from_pages(
            &g,
            dir.path(),
            false,
            |n| {
                if case == 1 && n == 2 {
                    bail!("timed out");
                }
                page()
            },
            |n| {
                if case == 2 && n == 2 {
                    bail!("cancelled");
                }
                Ok(())
            },
        );
        assert!(r.is_err());
        assert_eq!(fs::read_dir(dir.path())?.count(), 0);
        archive_from_pages(&g, dir.path(), false, |_| page(), |_| Ok(()))?;
        assert_eq!(read_page(&g, 0, dir.path())?, page()?);
        fs::remove_file(archive_path(&g, dir.path())?)?;
    }
    Ok(())
}

#[test]
fn broken_pixel_stream_is_not_a_completed_book() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let g = book(4);
    let mut bytes = page()?;
    bytes.truncate(42);
    assert!(image::load_from_memory(&bytes).is_err());
    assert!(archive_from_pages(&g, dir.path(), false, |_| Ok(bytes.clone()), |_| Ok(())).is_err());
    assert_eq!(fs::read_dir(dir.path())?.count(), 0);
    Ok(())
}

#[test]
fn a_finished_archive_appearing_mid_download_is_not_replaced() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let g = book(9);
    let target = archive_path(&g, dir.path())?;
    let result = archive_from_pages(
        &g,
        dir.path(),
        false,
        |n| {
            if n == 2 {
                fs::write(&target, b"already here")?;
            }
            page()
        },
        |_| Ok(()),
    );
    assert!(result.is_err());
    assert_eq!(fs::read(target)?, b"already here");
    assert_eq!(fs::read_dir(dir.path())?.count(), 1);
    Ok(())
}
