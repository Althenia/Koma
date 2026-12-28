use koma_desktop::catalog::{Catalog, SourceState, jump_index, ranked_hints};
use koma_domain::*;

fn gallery(n: u64, token: &str) -> Gallery {
    Gallery {
        site: Site::Eh,
        url: format!("https://e-hentai.org/g/{n}/{token}/"),
        title: "Same title".into(),
        cover: String::new(),
        pages: 2,
        tags: vec![],
    }
}

#[test]
fn actual_auth_message_opens_account_recovery_but_denied_and_proxy_errors_do_not() {
    let mut c = Catalog::default();
    let req = c
        .begin(&Query {
            source: Some(Site::Ex),
            ..Default::default()
        })
        .pop()
        .unwrap();
    c.finish(req, Err("Sign in to ExHentai".into()));
    assert_eq!(c.state(Site::Ex), Some(&SourceState::SignIn));
    for reason in [
        "ExHentai access denied. Check your sign-in.",
        "Proxy connection failed. Check the address and proxy sign-in.",
    ] {
        let req = c.retry(Site::Ex).unwrap();
        c.finish(req, Err(reason.into()));
        assert_eq!(c.state(Site::Ex), Some(&SourceState::Failed(reason.into())));
    }
}

#[test]
fn grouping_uses_gallery_id_and_cursor_cycles_end_without_discarding_rows() {
    let mut c = Catalog::default();
    let req = c
        .begin(&Query {
            source: Some(Site::Eh),
            ..Default::default()
        })
        .pop()
        .unwrap();
    c.finish_counted(
        req,
        Ok((vec![gallery(1, "abc")], Some("A".into()))),
        Some(ResultCount::Approximate(300)),
    );
    let second = c.more(Site::Eh).unwrap();
    c.finish(
        second,
        Ok((vec![gallery(1, "new"), gallery(2, "def")], Some("B".into()))),
    );
    assert_eq!(c.count(Site::Eh), Some(ResultCount::Approximate(300)));
    let third = c.more(Site::Eh).unwrap();
    c.finish_counted(
        third,
        Ok((vec![gallery(3, "ghi")], Some("A".into()))),
        Some(ResultCount::Exact(3)),
    );
    assert_eq!(c.items().len(), 3);
    assert_eq!(c.count(Site::Eh), Some(ResultCount::Exact(3)));
    assert!(!c.has_more(Site::Eh));
    for bad in ["0", "4", "", "x", "-1", "1.2"] {
        assert!(jump_index(bad, 3).is_err());
    }
    assert_eq!(jump_index(" 3 ", 3), Ok(2));
    assert_eq!(jump_index("1", 3), Ok(0));
    assert!(jump_index("1", 0).is_err());
    c.reset();
    assert_eq!(c.count(Site::Eh), None);
}

#[test]
fn same_spelling_is_not_evidence_of_a_shared_provider_tag() {
    let a = Tag::new("artist", "Sky");
    let mut q = Query {
        text: "artist:sky".into(),
        ..Default::default()
    };
    let hits = vec![
        (Site::Nh, a.clone()),
        (Site::Eh, a.clone()),
        (Site::Eh, Tag::new("group", "Sky")),
        (Site::Eh, Tag::new("local", "Sky")),
    ];
    let hints = ranked_hints(&q, &hits, &[], &[], false);
    assert_eq!(hints.len(), 2);
    assert_ne!(hints[0].0, hints[1].0);
    q.source = Some(Site::Nh);
    assert_eq!(
        ranked_hints(&q, &hits, &[], &[], false),
        [(Some(Site::Nh), a.clone())]
    );
    q.add(a, true);
    assert!(ranked_hints(&q, &hits, &[], &[], false).is_empty());
    let q = Query {
        text: "-full colour".into(),
        ..Default::default()
    };
    let t = Tag::new("tag", "full color");
    assert_eq!(
        ranked_hints(
            &q,
            &[(Site::Nh, t.clone()), (Site::Ex, t.clone())],
            &[],
            &[],
            false
        ),
        [(None, t)]
    );
}

#[test]
fn histories_and_inheritance_reopen_without_replaying_private_terms() {
    let mut lib = Library::default();
    let mut q = Query {
        text: "sea".into(),
        source: Some(Site::Eh),
        ..Default::default()
    };
    q.add(Tag::new("language", "japanese"), true);
    let t = Tag::new("artist", "Sky");
    let filters = Advanced {
        min_pages: Some(20),
        ..Default::default()
    };
    for (mode, words, chips, min) in [
        (Inherit::All, "sea", 2, Some(20)),
        (Inherit::Filters, "", 1, Some(20)),
        (Inherit::None, "", 1, None),
    ] {
        let (next, a) = mode.follow(&q, &filters, Site::Eh, t.clone());
        assert_eq!(
            (next.text.as_str(), next.chips.len(), a.min_pages),
            (words, chips, min)
        );
        assert_eq!(next.source, Some(Site::Eh));
    }
    let private = Advanced {
        scope: SearchScope::Notes,
        ..Default::default()
    };
    let (next, a) = Inherit::All.follow(&q, &private, Site::Nh, t);
    assert!(next.text.is_empty());
    assert_eq!(a, Advanced::default());
    assert!(
        lib.store_quick(
            None,
            QuickSearch {
                name: "name".into(),
                query: q.clone(),
                filters: private,
                feed: QuickFeed::Favorites,
                ..Default::default()
            }
        )
        .is_err()
    );
    lib.searches.push(q.clone());
    lib.record_query(&q);
    lib.discovery.hide_history = true;
    lib.discovery.translate_history = true;
    lib.discovery.inherit = Inherit::Filters;
    let mut restored: Library =
        serde_json::from_str(&serde_json::to_string(&lib).unwrap()).unwrap();
    assert!(restored.discovery.hide_history && restored.discovery.translate_history);
    assert_eq!(restored.discovery.inherit, Inherit::Filters);
    assert_eq!(restored.search_history.as_slice(), std::slice::from_ref(&q));
    restored.clear_recent_searches();
    assert!(restored.search_history.is_empty());
    assert_eq!(restored.searches, [q]);
}

#[test]
fn switching_tabs_restores_ranges_and_does_not_reuse_request_ids() {
    let mut c = Catalog::default();
    let q = Query {
        source: Some(Site::Eh),
        text: "first".into(),
        ..Default::default()
    };
    let a = c.begin(&q).pop().unwrap();
    c.finish(a, Ok((vec![gallery(1, "a")], Some("cursor".into()))));
    let first = c.suspend().unwrap();
    let late = c
        .begin(&Query {
            text: "second".into(),
            ..q
        })
        .pop()
        .unwrap();
    assert!(c.resume(first).is_empty());
    let b = c.more(Site::Eh).unwrap();
    assert!(!c.finish(late, Ok((vec![gallery(4, "d")], None))));
    c.finish(b, Ok((vec![gallery(2, "b"), gallery(3, "c")], None)));
    assert_eq!(
        c.ranges(Site::Eh).map(|(r, _)| r).collect::<Vec<_>>(),
        [0..1, 1..3]
    );
}

#[test]
fn pending_pages_restart_only_on_their_original_tab() {
    let mut catalog = Catalog::default();
    let first = catalog
        .begin(&Query {
            source: Some(Site::Eh),
            ..Default::default()
        })
        .pop()
        .unwrap();
    catalog.finish(
        first,
        Ok((vec![gallery(1, "abc")], Some("continue".into()))),
    );
    let old = catalog.more(Site::Eh).unwrap();
    let suspended = catalog.suspend().unwrap();
    let retry = catalog.resume(suspended).pop().unwrap();
    assert_eq!(retry.cursor.as_deref(), Some("continue"));
    assert!(!catalog.finish(old, Ok((vec![gallery(3, "wrong")], None))));
    assert!(catalog.finish(retry, Ok((vec![gallery(2, "def")], None))));
    assert_eq!(catalog.items().len(), 2);
}

#[test]
fn remote_jump_uses_provider_bounds_and_retries_without_losing_the_previous_slice() {
    use koma_desktop::catalog::PageInfo;
    let mut c = Catalog::default();
    let mut jobs = c.begin(&Query::default());
    let mut nh = jobs.pop().unwrap();
    c.finish(jobs.remove(0), Ok((vec![gallery(1, "abc")], None)));
    let book = |id: u32| Gallery {
        site: Site::Nh,
        url: format!("https://nhentai.net/g/{id}/"),
        ..gallery(2, "def")
    };
    nh.page = Some(Box::new(PageInfo {
        numbered: Some((1, 5)),
        range: Some((1, 25)),
        ..Default::default()
    }));
    c.finish(nh, Ok((vec![book(4)], Some("2".into()))));
    for bad in ["0", "-1", "6", "5&next=1", "1.0"] {
        assert!(c.jump(Site::Nh, bad).is_err());
    }
    let req = c.jump(Site::Nh, "5").unwrap();
    assert_eq!(req.cursor.as_deref(), Some("5"));
    assert!(c.jump(Site::Nh, "2").is_err());
    c.finish(req.clone(), Err("timeout".into()));
    assert_eq!(c.items().len(), 2);
    let mut retry = c.retry(Site::Nh).unwrap();
    assert_eq!(retry.cursor.as_deref(), Some("5"));
    assert!(!c.finish(req, Ok((vec![], None))));
    retry.page = Some(Box::new(PageInfo {
        numbered: Some((5, 5)),
        range: Some((101, 103)),
        ..Default::default()
    }));
    c.finish(retry, Ok((vec![book(112)], None)));
    let key = c.take_arrival().unwrap();
    assert_eq!(c.page(Site::Nh).unwrap().range, Some((101, 103)));
    assert_eq!(c.items()[1].url, "https://nhentai.net/g/112/");
    assert_eq!(c.items()[0].site, Site::Eh);
    let pending = c.jump(Site::Nh, "3").unwrap();
    assert_eq!(c.back(Site::Nh), Some(key));
    assert!(!c.finish(pending, Ok((vec![book(90)], None))));
    assert_eq!(c.page(Site::Nh).unwrap().range, Some((1, 25)));
    assert_eq!(c.items()[1].url, "https://nhentai.net/g/4/");
    assert_eq!(c.more(Site::Nh).unwrap().cursor.as_deref(), Some("2"));
}

#[test]
fn boards_only_follow_advertised_pages_and_failed_jumps_can_be_abandoned() {
    use koma_desktop::catalog::PageInfo;
    let mut c = Catalog::default();
    let mut req = c
        .begin(&Query {
            source: Some(Site::Eh),
            ..Default::default()
        })
        .pop()
        .unwrap();
    req.page = Some(Box::new(PageInfo {
        ranks: vec![2, 5],
        ..Default::default()
    }));
    c.finish(req, Ok((vec![gallery(1, "abc")], Some("1".into()))));
    assert!(c.jump(Site::Eh, "4").is_err());
    let req = c.jump(Site::Eh, "5").unwrap();
    assert_eq!(req.cursor.as_deref(), Some("4"));
    c.finish(req, Ok((vec![], None)));
    assert!(matches!(c.state(Site::Eh), Some(SourceState::Failed(_))));
    assert!(c.cancel_jump(Site::Eh));
    assert!(c.has_more(Site::Eh));
    assert_eq!(c.items().len(), 1);
}

#[test]
fn category_menu_keeps_the_query_and_advanced_draft_but_retires_stale_pages() {
    for source in [None, Some(Site::Eh), Some(Site::Ex), Some(Site::Nh)] {
        let query = Query {
            source,
            text: "Coast".into(),
            chips: vec![(Tag::new("language", "english"), false)],
        };
        let mut filters = Advanced {
            min_pages: Some(10),
            ..Default::default()
        };
        let mut draft = Advanced {
            max_pages: Some(90),
            ..filters.clone()
        };
        let mut catalog = Catalog::default();
        let mut jobs = catalog.begin(&query);
        let first = jobs.remove(0);
        let site = first.site;
        let mut book = gallery(1, "abc");
        book.site = site;
        book.url = format!("https://{}/g/1/", site.host());
        assert!(catalog.finish(first, Ok((vec![book.clone()], Some("page2".into())))));
        let pending = catalog.more(site).unwrap();
        assert!(!catalog.select_category(&mut filters, &mut draft, None));
        assert_eq!(catalog.items().len(), 1);
        assert!(catalog.select_category(&mut filters, &mut draft, Some(4)));
        assert_eq!((filters.excluded, draft.excluded), (1019, 1019));
        assert!(catalog.items().is_empty());
        assert!(!catalog.finish(pending, Ok((vec![book.clone()], None))));
        for old in jobs {
            assert!(!catalog.finish(old, Err("late".into())));
        }
        assert!(!catalog.has_more(site));
        assert_eq!(catalog.state(site), None);
        assert!(catalog.select_category(&mut filters, &mut draft, Some(512)));
        assert_eq!((filters.excluded, draft.excluded), (507, 507));
        let saved = serde_json::to_string(&(query.clone(), filters.clone())).unwrap();
        let (restored, applied): (Query, Advanced) = serde_json::from_str(&saved).unwrap();
        assert_eq!(restored, query);
        assert_eq!(applied, filters);
        let fresh = catalog.begin(&restored);
        assert_eq!(fresh.len(), if source.is_some() { 1 } else { 3 });
        assert_eq!(fresh[0].site, site);
        assert!(catalog.finish(fresh[0].clone(), Ok((vec![book], Some("page2".into())))));
        assert_eq!(catalog.more(site).unwrap().cursor.as_deref(), Some("page2"));
        assert!(catalog.select_category(&mut filters, &mut draft, Some(4)));
        assert_eq!(filters.excluded, 511);
        assert!(catalog.select_category(&mut filters, &mut draft, Some(512)));
        assert_eq!((filters.excluded, draft.excluded), (0, 0));
        assert!(catalog.select_category(&mut filters, &mut draft, Some(2)));
        assert!(catalog.select_category(&mut filters, &mut draft, None));
        assert_eq!((filters.excluded, draft.excluded), (0, 0));
        for bit in [2, 4, 8, 16, 512, 256, 32, 64, 128, 1] {
            assert!(catalog.select_category(&mut filters, &mut draft, Some(bit)));
        }
        assert_eq!((filters.excluded, draft.excluded), (0, 0));
        assert_eq!(filters.min_pages, Some(10));
        assert_eq!(filters.max_pages, None);
        assert_eq!(draft.max_pages, Some(90));
    }
}

#[test]
fn category_only_search_can_advance_through_empty_provider_pages() {
    let mut catalog = Catalog::default();
    let mut filters = Advanced::default();
    let mut draft = filters.clone();
    assert!(catalog.select_category(&mut filters, &mut draft, Some(4)));
    for site in [Site::Nh, Site::Ex] {
        let q = Query {
            source: Some(site),
            ..Default::default()
        };
        let first = catalog.begin(&q).pop().unwrap();
        assert_eq!(first.site, site);
        assert!(catalog.finish(first, Ok((vec![], Some("2".into())))));
        assert!(!catalog.no_hits());
        assert!(catalog.has_more(site));
        let mut page = catalog.more(site).unwrap();
        assert_eq!(page.cursor.as_deref(), Some("2"));
        let mut book = gallery(2, "b");
        book.site = site;
        book.url = format!("https://{}/g/2/", site.host());
        page.page = Some(Box::new(koma_desktop::catalog::PageInfo {
            numbered: (site == Site::Nh).then_some((2, 5)),
            by_date: site == Site::Ex,
            ..Default::default()
        }));
        assert!(catalog.finish(page, Ok((vec![book], Some("3".into())))));
        let mut jump = catalog
            .jump(site, if site == Site::Nh { "4" } else { "2025-01-01" })
            .unwrap();
        jump.page = Some(Box::new(koma_desktop::catalog::PageInfo {
            numbered: (site == Site::Nh).then_some((4, 5)),
            by_date: site == Site::Ex,
            ..Default::default()
        }));
        assert!(catalog.finish(jump, Ok((vec![], Some("5".into())))));
        assert!(catalog.has_more(site));
        assert_eq!(catalog.more(site).unwrap().cursor.as_deref(), Some("5"));
        assert!(catalog.back(site).is_some());
        assert_eq!(catalog.items().len(), 1);
        assert_eq!(filters.excluded, 1019);
    }
}
