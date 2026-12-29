#![cfg(any(windows, target_os = "macos"))]
use koma_desktop::catalog::{
    Catalog, Day, KEPT_PAGES, Move, Page, Search, SourceState, Step, age_days, explain, flip,
    newest_id, ranked_hints, unseen,
};
use koma_desktop::locale::Locale;
use koma_domain::*;
use koma_provider::{Facts, Feed, Paging};
use std::collections::HashMap;

fn gallery(site: Site, id: u64) -> Gallery {
    let token = if site == Site::Nh { "" } else { "abcdef0123/" };
    Gallery {
        site,
        url: format!("https://{}/g/{id}/{token}", site.host()),
        title: "Same title".into(),
        cover: String::new(),
        pages: 30,
        tags: vec![],
    }
}

fn tagged(kind: &str, name: &str) -> Gallery {
    Gallery {
        tags: vec![Tag::new(kind, name)],
        ..gallery(Site::Ex, 1)
    }
}

fn answer(site: Site, id: u64, next: Option<&str>) -> Page {
    Page {
        rows: vec![gallery(site, id)],
        paging: Paging {
            next: next.map(str::to_owned),
            ..Paging::default()
        },
        ..Page::default()
    }
}

fn loaded(step: Step) -> koma_desktop::catalog::Request {
    match step {
        Step::Load(request) => *request,
        other => panic!("expected a request, got {other:?}"),
    }
}

fn shown(catalog: &Catalog, site: Site) -> Vec<String> {
    catalog.items(site).iter().map(|g| g.url.clone()).collect()
}

#[test]
fn a_failed_size_change_keeps_the_visible_page_its_stride_and_its_history() {
    let site = Site::Nh;
    let mut saved = DiscoveryPreferences::default();
    saved.set_books_per_page(site, 50);
    let mut c = Catalog::new(&saved);
    let first = c.begin(site);
    assert_eq!(first.size, 50);
    c.finish(first, Ok(answer(site, 1, Some("2"))));
    let second = loaded(c.turn(site, Move::Next, -33.));
    assert_eq!(second.size, 50);
    c.finish(second, Ok(answer(site, 51, Some("3"))));
    let larger = c.resize(site, 100);
    assert_eq!(larger.cursor, None);
    assert_eq!(c.list(site).page_size(), 100);
    assert_eq!(c.items(site), [gallery(site, 51)]);
    c.finish(larger, Err("timeout".into()));
    let retry = c.retry(site).unwrap();
    assert_eq!(retry.size, 100);
    c.stop(site);
    assert!(!c.finish(retry, Ok(answer(site, 1, None))));
    assert_eq!(c.list(site).page_size(), 50);
    assert_eq!(c.turn(site, Move::Previous, 0.), Step::Restored(-33.));
    let larger = c.resize(site, 100);
    c.finish(larger, Ok(answer(site, 1, Some("2"))));
    assert_eq!(loaded(c.turn(site, Move::Next, 0.)).size, 100);
    assert_eq!(c.list(Site::Ex).page_size(), 25);
}

#[test]
fn an_abandoned_jump_preserves_the_previous_window_and_scroll_position() {
    let site = Site::Nh;
    let mut c = Catalog::default();
    let page = |index| Page {
        rows: vec![gallery(site, u64::from(index))],
        paging: Paging::counted(index, 6),
        ..Default::default()
    };
    let first = c.begin(site);
    assert!(c.finish(first, Ok(page(1))));
    let next = loaded(c.turn(site, Move::Next, -214.));
    assert!(c.finish(next, Ok(page(2))));
    let jump = loaded(c.turn(site, Move::Last, 0.));
    assert!(c.finish(jump, Err("timeout".into())));
    c.dismiss(site);
    assert_eq!(c.turn(site, Move::Previous, 0.), Step::Restored(-214.));
    assert_eq!(c.items(site), page(1).rows);

    let next = loaded(c.turn(site, Move::Next, -67.));
    assert!(c.finish(next, Ok(page(2))));
    let jump = loaded(c.turn(site, Move::Last, 0.));
    assert!(c.finish(jump, Ok(page(6))));
    let previous = loaded(c.turn(site, Move::Previous, 0.));
    assert_eq!(previous.cursor.as_deref(), Some("5"));
}

#[test]
fn a_backward_turn_and_its_refresh_exclude_the_shared_boundary_book() -> anyhow::Result<()> {
    let site = Site::Ex;
    let mut c = Catalog::default();
    let first = c.begin(site);
    let mut page = answer(site, 1, Some("next=25"));
    page.paging.last = Some("prev=1".into());
    assert!(c.finish(first, Ok(page)));
    let last = loaded(c.turn(site, Move::Last, 0.));
    let tail = last.load_with(0, |_| {
        Ok(koma_provider::SearchPage {
            rows: (26..=50).map(|i| gallery(site, i)).collect(),
            paging: Paging {
                previous: Some("prev=26".into()),
                ..Default::default()
            },
            ..Default::default()
        })
    })?;
    assert!(c.finish(last, Ok(tail)));
    let source = |cursor: Option<&str>| {
        assert_eq!(cursor, Some("prev=26"));
        Ok(koma_provider::SearchPage {
            rows: (1..=26).map(|i| gallery(site, i)).collect(),
            paging: Paging {
                next: Some("next=25".into()),
                ..Default::default()
            },
            ..Default::default()
        })
    };
    let previous = loaded(c.turn(site, Move::Previous, 0.));
    let expected: Vec<_> = (1..=25).map(|i| gallery(site, i)).collect();
    let page = previous.load_with(0, source)?;
    assert_eq!(page.rows, expected);
    assert!(c.finish(previous, Ok(page)));
    assert!(!c.list(site).has_previous());
    assert_eq!(c.refresh(site).load_with(0, source)?.rows, expected);
    Ok(())
}

#[test]
fn a_numbered_filtered_window_preserves_slots_without_inventing_a_range() -> anyhow::Result<()> {
    let site = Site::Nh;
    let mut c = Catalog::default();
    let request = c.resize(site, 50);
    let page = request.load_with(0, |cursor| {
        let index = cursor.unwrap_or("1").parse::<u32>()?;
        let g = gallery(site, u64::from(index) * 25);
        let mut paging = Paging::counted(index, 2);
        if index == 2 {
            paging.position = Some((26, 50));
        }
        Ok(koma_provider::SearchPage {
            slots: Some((25, HashMap::from([(g.url.clone(), 24)]))),
            rows: vec![g],
            paging,
            ..Default::default()
        })
    })?;
    assert_eq!(page.rows, [gallery(site, 25), gallery(site, 50)]);
    assert_eq!(page.paging.numbered, Some((1, 1)));
    assert_eq!(page.paging.position, None);
    Ok(())
}

#[test]
fn empty_numbered_results_are_not_a_paging_failure() -> anyhow::Result<()> {
    let mut c = Catalog::default();
    let r = c.begin(Site::Nh);
    let page = r.load_with(0, |_| {
        Ok(koma_provider::SearchPage {
            paging: Paging::counted(1, 1),
            count: Some(ResultCount::Exact(0)),
            ..Default::default()
        })
    })?;
    c.finish(r, Ok(page));
    assert!(c.list(Site::Nh).no_hits());
    Ok(())
}

#[test]
fn numbered_windows_preserve_real_slots_jumps_and_partial_last_pages() -> anyhow::Result<()> {
    for (size, per) in [(25usize, 25u32), (50, 25), (100, 25), (25, 40), (50, 20)] {
        let site = Site::Nh;
        let mut c = Catalog::default();
        let mut calls = vec![];
        let source = |cursor: Option<&str>| -> anyhow::Result<koma_provider::SearchPage> {
            let at = cursor.unwrap_or("1").parse::<u32>()?;
            let start = (at - 1) * per;
            let end = (start + per).min(118);
            let rows = (start + 1..=end)
                .map(|i| gallery(site, u64::from(i)))
                .collect::<Vec<_>>();
            let mut paging = Paging::counted(at, 118u32.div_ceil(per));
            paging.position = Some((u64::from(start + 1), u64::from(end)));
            Ok(koma_provider::SearchPage {
                slots: Some((
                    per,
                    rows.iter()
                        .enumerate()
                        .map(|(i, g)| (g.url.clone(), i as u32))
                        .collect(),
                )),
                count: Some(ResultCount::Exact(118)),
                rows,
                paging,
                ..Default::default()
            })
        };
        let first = c.resize(site, size);
        let page = first.load_with(0, |cursor| {
            calls.push(cursor.unwrap_or("1").to_owned());
            source(cursor)
        })?;
        assert_eq!(calls.len(), size.div_ceil(per as usize));
        let last = 118u32.div_ceil(size as u32);
        assert_eq!(page.paging.numbered, Some((1, last)));
        assert_eq!(page.paging.position, Some((1, size as u64)));
        assert!(c.finish(first, Ok(page)));
        let mut ids = shown(&c, site);
        for at in 2..=last {
            let next = loaded(c.turn(site, Move::Next, -77.));
            let page = next.load_with(0, source)?;
            assert_eq!(page.paging.numbered, Some((at, last)));
            assert!(c.finish(next, Ok(page)));
            ids.extend(shown(&c, site));
        }
        assert_eq!(
            ids,
            (1..=118).map(|i| gallery(site, i).url).collect::<Vec<_>>()
        );
        assert_eq!(c.turn(site, Move::Next, 0.), Step::Stay);
        let first = loaded(c.turn(site, Move::First, 0.));
        let page = first.load_with(0, source)?;
        assert!(c.finish(first, Ok(page)));
        let jump = loaded(c.turn(site, Move::Page(last), 0.));
        let page = jump.load_with(0, source)?;
        assert_eq!(page.rows.last(), Some(&gallery(site, 118)));
        assert_eq!(page.rows.len(), 118 % size);
        assert!(c.finish(jump, Ok(page)));
        let prev = loaded(c.turn(site, Move::Previous, 0.));
        assert_eq!(prev.load_with(0, source)?.rows.len(), size);
    }
    Ok(())
}

#[test]
fn linked_windows_split_at_real_cursors_and_restore_after_a_later_request_fails()
-> anyhow::Result<()> {
    let site = Site::Ex;
    let mut c = Catalog::default();
    let source = |cursor: Option<&str>| -> anyhow::Result<koma_provider::SearchPage> {
        let (start, end, previous, next) = match cursor {
            None | Some("first" | "prev=41") => (1, 40, None, Some("next=40-2")),
            Some("next=40-2" | "prev=81") => (40, 80, Some("prev=41"), Some("next=80")),
            Some("next=80" | "prev=1") => (81, 111, Some("prev=81"), None),
            other => panic!("unexpected provider request: {other:?}"),
        };
        let rows: Vec<_> = (start..=end).map(|id| gallery(site, id)).collect();
        Ok(koma_provider::SearchPage {
            paging: Paging {
                first: previous.map(|_| "first".into()),
                last: next.map(|_| "prev=1".into()),
                previous: previous.map(str::to_owned),
                next: next.map(str::to_owned),
                by_date: true,
                ..Default::default()
            },
            facts: rows
                .iter()
                .map(|g| (g.url.clone(), Facts::default()))
                .collect(),
            rows,
            count: Some(ResultCount::Approximate(111)),
            ..Default::default()
        })
    };
    let first = c.resize(site, 50);
    let mut visits = vec![];
    let page = first.load_with(0, |cursor| {
        visits.push(cursor.map(str::to_owned));
        source(cursor)
    })?;
    assert_eq!(visits, [None, Some("next=40-2".to_owned())]);
    assert_eq!(page.rows.len(), 50);
    assert_eq!(page.facts.len(), 50);
    assert!(c.finish(first, Ok(page)));
    let next = loaded(c.turn(site, Move::Next, -85.));
    let error = next
        .load_with(0, |cursor| {
            if cursor == Some("next=80") {
                anyhow::bail!("timeout");
            }
            source(cursor)
        })
        .unwrap_err();
    assert!(c.finish(next, Err(error.to_string())));
    assert_eq!(c.items(site)[0], gallery(site, 1));
    let retry = c.retry(site).unwrap();
    let page = retry.load_with(0, source)?;
    assert_eq!(
        page.rows,
        (51..=100).map(|id| gallery(site, id)).collect::<Vec<_>>()
    );
    assert!(c.finish(retry, Ok(page)));
    let refresh = c.refresh(site);
    let page = refresh.load_with(0, source)?;
    assert_eq!(page.rows, c.items(site));
    assert!(c.finish(refresh, Ok(page)));
    let next = loaded(c.turn(site, Move::Next, 0.));
    let page = next.load_with(0, source)?;
    assert_eq!(
        page.rows,
        (101..=111).map(|id| gallery(site, id)).collect::<Vec<_>>()
    );
    assert!(c.finish(next, Ok(page)));
    assert_eq!(c.turn(site, Move::Next, 0.), Step::Stay);
    assert_eq!(c.turn(site, Move::Previous, 0.), Step::Restored(0.));
    assert_eq!(c.turn(site, Move::Previous, 0.), Step::Restored(-85.));
    let last = loaded(c.turn(site, Move::Last, 0.));
    let page = last.load_with(0, source)?;
    assert_eq!(
        page.rows,
        (62..=111).map(|id| gallery(site, id)).collect::<Vec<_>>()
    );
    assert!(c.finish(last, Ok(page)));
    let previous = loaded(c.turn(site, Move::Previous, 0.));
    assert_eq!(
        previous.load_with(0, source)?.rows,
        (12..=61).map(|id| gallery(site, id)).collect::<Vec<_>>()
    );
    Ok(())
}

#[test]
fn filters_sift_one_window_not_unbounded_favorites_and_fixed_feeds_stay_single()
-> anyhow::Result<()> {
    let mut c = Catalog::default();
    let site = Site::Ex;
    let search = &mut c.list_mut(site).search;
    search.feed = Feed::Favorites;
    search.filters.max_pages = Some(25);
    let request = c.resize(site, 50);
    let mut calls = 0;
    let page = request.load_with(0, |_| {
        let from = calls * 25;
        calls += 1;
        let mut rows: Vec<_> = (from + 1..=from + 25).map(|id| gallery(site, id)).collect();
        rows[0].pages = 25;
        Ok(koma_provider::SearchPage {
            rows,
            paging: Paging {
                next: Some(format!("next={}", from + 25)),
                ..Default::default()
            },
            ..Default::default()
        })
    })?;
    assert_eq!((calls, page.read, page.rows.len()), (2, Some(50), 2));
    assert_eq!(page.paging.next.as_deref(), Some("next=50"));
    for feed in [Feed::Popular, Feed::RankDay, Feed::Random, Feed::Related(7)] {
        c.list_mut(site).search.show(site, feed);
        let mut calls = 0;
        let page = c.resize(site, 100).load_with(0, |_| {
            calls += 1;
            Ok(koma_provider::SearchPage {
                rows: vec![gallery(site, 1)],
                paging: Paging::counted(1, 15),
                ..Default::default()
            })
        })?;
        assert_eq!(calls, 1);
        assert_eq!(page.paging.numbered, Some((1, 15)));
    }
    Ok(())
}

#[test]
fn each_site_keeps_its_own_search_and_page() {
    let mut c = Catalog::default();
    c.list_mut(Site::Ex).search.query.text = "sea".into();
    c.list_mut(Site::Nh).search.query.text = "rain".into();
    let ex = c.begin(Site::Ex);
    let nh = c.begin(Site::Nh);
    assert_eq!((ex.site, ex.search.query.text.as_str()), (Site::Ex, "sea"));
    assert_eq!((nh.site, nh.search.query.text.as_str()), (Site::Nh, "rain"));
    assert!(c.finish(nh, Ok(answer(Site::Nh, 2, None))));
    assert!(c.list(Site::Ex).loading());
    assert!(c.finish(ex, Err("Request timed out".into())));
    assert_eq!(c.items(Site::Nh).len(), 1);
    assert_eq!(c.list(Site::Nh).state(), &SourceState::Ready);
    assert_eq!(
        c.list(Site::Ex).state(),
        &SourceState::Failed("Request timed out".into())
    );
}

#[test]
fn a_page_loads_on_first_sight_once_and_resumes_after_leaving() {
    let mut c = Catalog::default();
    assert_eq!(c.list(Site::Ex).state(), &SourceState::Idle);
    let first = c.wake(Site::Ex).unwrap();
    assert!(c.wake(Site::Ex).is_none());
    assert_eq!(c.list(Site::Nh).state(), &SourceState::Idle);
    c.cancel(Site::Ex);
    assert!(!c.finish(first, Ok(answer(Site::Ex, 1, None))));
    let again = c.wake(Site::Ex).unwrap();
    assert!(c.finish(again, Ok(answer(Site::Ex, 1, Some("next=1")))));
    assert!(c.wake(Site::Ex).is_none());
    let turned = loaded(c.turn(Site::Ex, Move::Next, -40.));
    c.cancel(Site::Ex);
    assert!(!c.finish(turned, Ok(answer(Site::Ex, 2, None))));
    let resumed = c.wake(Site::Ex).unwrap();
    assert_eq!(resumed.cursor.as_deref(), Some("next=1"));
    assert!(c.finish(resumed, Ok(answer(Site::Ex, 2, None))));
    assert_eq!(c.turn(Site::Ex, Move::Previous, 0.), Step::Restored(-40.));
}

#[test]
fn sign_in_and_missing_access_are_told_apart_from_other_failures() {
    for (error, state) in [
        ("Sign in to ExHentai", SourceState::SignIn),
        ("Session expired. Sign in again.", SourceState::SignIn),
        ("Invalid session. Sign in again.", SourceState::SignIn),
        (
            "ExHentai doesn't open for this account. Check your sign-in.",
            SourceState::NoAccess,
        ),
        (
            "HTTP 403. Access denied. Check your sign-in or provider challenge.",
            SourceState::Failed(
                "HTTP 403. Access denied. Check your sign-in or provider challenge.".into(),
            ),
        ),
        (
            "Proxy connection failed. Check the address and proxy sign-in.",
            SourceState::Failed(
                "Proxy connection failed. Check the address and proxy sign-in.".into(),
            ),
        ),
    ] {
        let mut c = Catalog::default();
        let request = c.begin(Site::Ex);
        c.finish(request, Err(error.into()));
        assert_eq!(c.list(Site::Ex).state(), &state);
        assert!(c.retry(Site::Ex).is_some());
    }
}

#[test]
fn a_changed_search_retires_its_request_and_only_an_answer_can_be_empty() {
    let mut c = Catalog::default();
    let changes: [fn(&mut Search); 3] = [
        |search| search.query.text = "ink".into(),
        |search| search.query.add(Tag::new("language", "japanese"), true),
        |search| *search = Search::new(Site::Nh),
    ];
    for change in changes {
        let old = c.begin(Site::Nh);
        change(&mut c.list_mut(Site::Nh).search);
        let new = c.begin(Site::Nh);
        assert!(!c.finish(old, Ok(answer(Site::Nh, 7, None))));
        assert!(c.items(Site::Nh).is_empty() && !c.list(Site::Nh).no_hits());
        c.cancel(Site::Nh);
        assert!(!c.finish(new, Ok(answer(Site::Nh, 7, None))));
    }
    let old = c.begin(Site::Nh);
    c.forget(Site::Nh);
    assert!(!c.finish(old, Ok(answer(Site::Nh, 7, None))));
    let request = c.begin(Site::Nh);
    assert!(!c.list(Site::Nh).no_hits());
    c.finish(request, Ok(Page::default()));
    assert!(c.list(Site::Nh).no_hits());
}

#[test]
fn a_retry_replaces_the_first_try_and_a_failed_turn_goes_on_from_its_cursor() {
    let mut c = Catalog::default();
    let first = c.begin(Site::Ex);
    c.finish(first.clone(), Err("Sign-in required".into()));
    assert_eq!(c.list(Site::Ex).state(), &SourceState::SignIn);
    let retry = c.retry(Site::Ex).unwrap();
    assert!(!c.finish(first, Ok(answer(Site::Ex, 999, None))));
    assert!(c.finish(retry, Ok(answer(Site::Ex, 9, Some("next=9")))));
    let turned = loaded(c.turn(Site::Ex, Move::Next, -50.));
    c.finish(turned, Err("Request timed out".into()));
    assert_eq!(shown(&c, Site::Ex), [gallery(Site::Ex, 9).url]);
    assert!(!c.list(Site::Ex).no_hits());
    let again = c.retry(Site::Ex).unwrap();
    assert_eq!(again.cursor.as_deref(), Some("next=9"));
    c.finish(again, Ok(answer(Site::Ex, 5, None)));
    assert_eq!(shown(&c, Site::Ex), [gallery(Site::Ex, 5).url]);
    assert_eq!(c.turn(Site::Ex, Move::Previous, 0.), Step::Restored(-50.));
}

#[test]
fn going_back_restores_the_page_and_its_place_without_a_request() {
    let mut c = Catalog::default();
    let request = c.begin(Site::Ex);
    c.finish(request, Ok(answer(Site::Ex, 9, Some("next=9"))));
    assert!(!c.list(Site::Ex).has_previous());
    let next = loaded(c.turn(Site::Ex, Move::Next, -320.));
    assert_eq!(next.cursor.as_deref(), Some("next=9"));
    assert_eq!(c.turn(Site::Ex, Move::Next, 0.), Step::Stay);
    assert_eq!(shown(&c, Site::Ex), [gallery(Site::Ex, 9).url]);
    c.finish(next, Ok(answer(Site::Ex, 5, None)));
    assert_eq!(shown(&c, Site::Ex), [gallery(Site::Ex, 5).url]);
    assert_eq!(c.turn(Site::Ex, Move::Next, 0.), Step::Stay);
    assert_eq!(c.turn(Site::Ex, Move::Previous, 0.), Step::Restored(-320.));
    assert_eq!(shown(&c, Site::Ex), [gallery(Site::Ex, 9).url]);
}

#[test]
fn only_a_few_pages_are_kept_and_older_ones_load_again() {
    let mut c = Catalog::default();
    let request = c.begin(Site::Nh);
    let page = |number: u32| Page {
        rows: vec![gallery(Site::Nh, u64::from(number))],
        paging: Paging {
            previous: (number > 1).then(|| (number - 1).to_string()),
            next: Some((number + 1).to_string()),
            numbered: Some((number, 40)),
            ..Paging::default()
        },
        ..Page::default()
    };
    c.finish(request, Ok(page(1)));
    let last = KEPT_PAGES as u32 + 4;
    for number in 2..=last {
        let request = loaded(c.turn(Site::Nh, Move::Next, 0.));
        c.finish(request, Ok(page(number)));
    }
    for _ in 0..KEPT_PAGES {
        assert!(matches!(
            c.turn(Site::Nh, Move::Previous, 0.),
            Step::Restored(_)
        ));
    }
    let older = loaded(c.turn(Site::Nh, Move::Previous, 0.));
    assert_eq!(older.cursor.as_deref(), Some("3"));
}

#[test]
fn numbered_lists_jump_within_their_bounds_and_a_failed_jump_keeps_the_page() {
    let mut c = Catalog::default();
    let request = c.begin(Site::Nh);
    c.finish(
        request,
        Ok(Page {
            rows: vec![gallery(Site::Nh, 4)],
            paging: Paging {
                next: Some("2".into()),
                last: Some("5".into()),
                numbered: Some((1, 5)),
                ..Paging::default()
            },
            ..Page::default()
        }),
    );
    for number in [0, 1, 6] {
        assert_eq!(c.turn(Site::Nh, Move::Page(number), 0.), Step::Stay);
    }
    assert_eq!(
        c.turn(Site::Nh, Move::Date("2025-01-01".into()), 0.),
        Step::Stay
    );
    let jump = loaded(c.turn(Site::Nh, Move::Page(4), 0.));
    assert_eq!(jump.cursor.as_deref(), Some("4"));
    c.finish(jump.clone(), Err("timeout".into()));
    assert_eq!(shown(&c, Site::Nh), [gallery(Site::Nh, 4).url]);
    let retry = c.retry(Site::Nh).unwrap();
    assert_eq!(retry.cursor.as_deref(), Some("4"));
    assert!(!c.finish(jump, Ok(Page::default())));
    c.finish(retry, Err("timeout".into()));
    c.dismiss(Site::Nh);
    assert_eq!(c.list(Site::Nh).state(), &SourceState::Ready);
    let last = loaded(c.turn(Site::Nh, Move::Last, 0.));
    assert_eq!(last.cursor.as_deref(), Some("5"));
}

#[test]
fn a_date_jump_uses_the_cursor_the_site_gave() {
    let mut c = Catalog::default();
    let request = c.begin(Site::Ex);
    c.finish(
        request,
        Ok(Page {
            rows: vec![gallery(Site::Ex, 7)],
            paging: Paging {
                next: Some("next=7".into()),
                by_date: true,
                ..Paging::default()
            },
            ..Page::default()
        }),
    );
    assert_eq!(
        c.turn(Site::Ex, Move::Date("not a date".into()), 0.),
        Step::Stay
    );
    let jump = loaded(c.turn(Site::Ex, Move::Date("2025-01-01".into()), 0.));
    assert_eq!(jump.cursor.as_deref(), Some("next=7&seek=2025-01-01"));
}

#[test]
fn stopping_keeps_the_page_or_says_so() {
    let mut c = Catalog::default();
    let request = c.begin(Site::Ex);
    c.stop(Site::Ex);
    assert_eq!(c.list(Site::Ex).state(), &SourceState::Stopped);
    assert!(c.wake(Site::Ex).is_none());
    assert!(!c.finish(request, Ok(answer(Site::Ex, 1, None))));
    let request = c.retry(Site::Ex).unwrap();
    c.finish(request, Ok(answer(Site::Ex, 1, Some("next=1"))));
    loaded(c.turn(Site::Ex, Move::Next, 0.));
    c.stop(Site::Ex);
    assert_eq!(c.list(Site::Ex).state(), &SourceState::Ready);
    assert_eq!(c.items(Site::Ex).len(), 1);
}

#[test]
fn an_empty_page_with_more_behind_it_is_not_an_empty_search() {
    let mut c = Catalog::default();
    let request = c.begin(Site::Ex);
    let mut page = answer(Site::Ex, 1, Some("next=1"));
    page.rows.clear();
    c.finish(request, Ok(page));
    assert!(!c.list(Site::Ex).no_hits());
    let request = loaded(c.turn(Site::Ex, Move::Next, 0.));
    c.finish(request, Ok(Page::default()));
    assert!(c.list(Site::Ex).no_hits());
}

#[test]
fn a_page_shows_each_book_once_and_never_points_at_itself() {
    let mut c = Catalog::default();
    let request = c.begin(Site::Ex);
    c.finish(request, Ok(answer(Site::Ex, 1, Some("next=1"))));
    let request = loaded(c.turn(Site::Ex, Move::Next, 0.));
    let mut page = answer(Site::Ex, 2, Some("next=1"));
    page.rows.push(gallery(Site::Ex, 2));
    page.rows.push(gallery(Site::Nh, 3));
    c.finish(request, Ok(page));
    assert_eq!(shown(&c, Site::Ex), [gallery(Site::Ex, 2).url]);
    assert!(!c.list(Site::Ex).has_next());
}

#[test]
fn nhentai_drops_old_kind_masks_not_real_tags_or_the_favorites_feed() {
    for feed in [Feed::Favorites, Feed::Newest] {
        let mut search = Search::new(Site::Nh);
        search.feed = feed;
        search
            .query
            .add(Tag::new("category", "illustration"), false);
        search.filters.min_pages = Some(8);
        search.filters.excluded = 1019;
        assert_eq!(search.sent(Site::Nh).filters.excluded, 0);
        search.settle(Site::Nh);
        assert_eq!(search.feed, feed);
        assert_eq!(search.filters.excluded, 0);
        assert_eq!(search.filters.min_pages, Some(8));
        assert_eq!(
            search.query.chips,
            [(Tag::new("category", "illustration"), false)]
        );
        assert!(search.keeps(&gallery(Site::Nh, 3), Facts::default(), 0));
    }
}

#[test]
fn a_list_takes_only_what_its_site_can_search() {
    let mut search = Search::new(Site::Ex);
    search.query.text = "sea".into();
    search.filters.rating = Some(4);
    search.filters.torrent = true;
    search.show(Site::Ex, Feed::Watched);
    assert_eq!(search.query.text, "sea");
    assert!(search.filters.torrent);
    search.show(Site::Ex, Feed::Popular);
    assert!(search.query.is_empty());
    assert_eq!(search.filters, Advanced::default());
    search.filters.rating = Some(3);
    search.settle(Site::Ex);
    assert_eq!(search.feed, Feed::Newest);
    assert_eq!(search.filters.rating, Some(3));
    search.show(Site::Ex, Feed::Favorites);
    search.filters.max_pages = Some(25);
    search.settle(Site::Ex);
    assert_eq!(search.feed, Feed::Favorites);
    search.filters.torrent = true;
    search.settle(Site::Ex);
    assert_eq!(search.feed, Feed::Newest);
}

#[test]
fn favorites_filter_the_loaded_page_by_what_it_carries() {
    let now = 100 * 86_400;
    let known = Facts {
        rating: Some(410),
        added: Some(now - 3 * 86_400),
        favorites: Some(1200),
    };
    let asks = |change: fn(&mut Advanced)| {
        let mut search = Search::new(Site::Ex);
        search.feed = Feed::Favorites;
        change(&mut search.filters);
        search
    };
    let book = tagged("category", "manga");
    type Change = fn(&mut Advanced);
    let cases: [(bool, Change); 11] = [
        (true, |a| a.rating = Some(4)),
        (false, |a| a.rating = Some(5)),
        (true, |a| a.newer = "7d".into()),
        (false, |a| a.newer = "1d".into()),
        (false, |a| a.older = "7d".into()),
        (true, |a| a.min_favorites = Some(1000)),
        (false, |a| a.min_favorites = Some(5000)),
        (true, |a| a.max_pages = Some(30)),
        (false, |a| a.max_pages = Some(29)),
        (true, |a| a.toggle_category(4)),
        (false, |a| a.toggle_category(2)),
    ];
    for (fits, change) in cases {
        let search = asks(change);
        assert_eq!(
            search.keeps(&book, known, now),
            fits,
            "{:?}",
            search.filters
        );
        assert!(search.sifts(Site::Ex));
        assert_eq!(search.asked(Site::Ex), Advanced::default());
    }
    let rated = asks(|a| a.rating = Some(3));
    assert!(!rated.keeps(&book, Facts::default(), now));
    let plain = asks(|_| {});
    assert!(plain.keeps(&book, Facts::default(), now) && !plain.sifts(Site::Ex));
    let mut newest = rated;
    newest.feed = Feed::Newest;
    assert!(newest.keeps(&book, Facts::default(), now));
    assert_eq!(newest.asked(Site::Ex).rating, Some(3));
}

#[test]
fn nhentai_favorites_search_one_language_on_the_site_and_several_on_the_page() {
    let mut c = Catalog::default();
    let search = &mut c.list_mut(Site::Nh).search;
    search.show(Site::Nh, Feed::Favorites);
    search.filters.toggle_language("english");
    let request = c.begin(Site::Nh);
    assert!(
        request
            .search
            .query
            .chips
            .contains(&(Tag::new("language", "english"), false))
    );
    assert!(!request.search.sifts(Site::Nh));
    assert!(c.list(Site::Nh).search.query.chips.is_empty());
    assert!(c.list(Site::Nh).search.filters.has_language("english"));
    c.list_mut(Site::Nh)
        .search
        .filters
        .toggle_language("japanese");
    let request = c.begin(Site::Nh);
    assert!(request.search.query.chips.is_empty());
    assert!(request.search.sifts(Site::Nh));
    assert!(!request.search.asked(Site::Nh).has_language_filter());
    let keeps = |name: &str| {
        request
            .search
            .keeps(&tagged("language", name), Facts::default(), 0)
    };
    assert!(keeps("japanese") && !keeps("chinese"));
}

#[test]
fn facts_and_counts_belong_to_the_page_on_screen() {
    let mut c = Catalog::default();
    let g = gallery(Site::Ex, 3);
    let facts = Facts {
        rating: Some(470),
        ..Facts::default()
    };
    let request = c.begin(Site::Ex);
    let mut page = answer(Site::Ex, 3, Some("next=3"));
    page.facts = HashMap::from([(g.url.clone(), facts)]);
    c.finish(request, Ok(page));
    assert_eq!(c.facts(&g), Some(facts));
    let request = loaded(c.turn(Site::Ex, Move::Next, 0.));
    c.finish(request, Ok(answer(Site::Ex, 2, None)));
    assert_eq!(c.facts(&g), None);
}

#[test]
fn a_parked_search_returns_with_its_page_and_ignores_late_answers() {
    let mut c = Catalog::default();
    c.list_mut(Site::Ex).search.query.text = "first".into();
    let request = c.begin(Site::Ex);
    c.finish(request, Ok(answer(Site::Ex, 1, Some("next=1"))));
    let parked = c.suspend(Site::Ex);
    c.list_mut(Site::Ex).search.query.text = "second".into();
    let late = c.begin(Site::Ex);
    c.resume(Site::Ex, parked);
    assert!(!c.finish(late, Ok(answer(Site::Ex, 4, None))));
    assert_eq!(c.list(Site::Ex).search.query.text, "first");
    assert_eq!(shown(&c, Site::Ex), [gallery(Site::Ex, 1).url]);
    let next = loaded(c.turn(Site::Ex, Move::Next, 0.));
    assert_eq!(next.cursor.as_deref(), Some("next=1"));
}

#[test]
fn new_books_are_those_after_the_last_one_seen() {
    let rows = [9, 7, 5].map(|id| gallery(Site::Ex, id));
    assert_eq!(newest_id(&rows), Some(9));
    assert_eq!(unseen(&rows, Some(5)), 2);
    assert_eq!(unseen(&rows, Some(9)), 0);
    assert_eq!(unseen(&rows, None), 0);
    assert_eq!(newest_id(&[]), None);
}

#[test]
fn days_follow_the_calendar() {
    let day = |year, month, day| Day { year, month, day };
    assert_eq!(Day::at(0), day(1970, 1, 1));
    assert_eq!(Day::at(951_782_400), day(2000, 2, 29));
    assert_eq!(day(2000, 2, 29).number() * 86_400, 951_782_400);
    assert_eq!(day(2024, 2, 1).month_days(), 29);
    assert_eq!(day(2026, 2, 1).month_days(), 28);
    assert_eq!(day(2026, 1, 31).step_month(-1), day(2025, 12, 1));
    assert_eq!(day(2026, 12, 28).weekday(), 0);
    assert_eq!(day(2026, 3, 4).iso(), "2026-03-04");
    assert_eq!(age_days("7d"), Some(7));
    for bad in ["", "d", "0d", "-1d", "7", "7y"] {
        assert_eq!(age_days(bad), None, "{bad}");
    }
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
        (Site::Ex, a.clone()),
        (Site::Ex, Tag::new("group", "Sky")),
        (Site::Ex, Tag::new("local", "Sky")),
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
        source: Some(Site::Ex),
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
        let (next, a) = mode.follow(&q, &filters, Site::Ex, t.clone());
        assert_eq!(
            (next.text.as_str(), next.chips.len(), a.min_pages),
            (words, chips, min)
        );
        assert_eq!(next.source, Some(Site::Ex));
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
fn a_refresh_during_a_new_search_asks_for_that_search_from_its_start() {
    let mut c = Catalog::default();
    let first = c.begin(Site::Ex);
    c.finish(first, Ok(answer(Site::Ex, 9, Some("next=9"))));
    let turned = loaded(c.turn(Site::Ex, Move::Next, -70.));
    let again = c.refresh(Site::Ex);
    assert_eq!(again.cursor.as_deref(), Some("next=9"));
    assert!(!c.finish(turned, Ok(answer(Site::Ex, 8, None))));
    assert!(c.finish(again, Ok(answer(Site::Ex, 8, None))));
    assert_eq!(c.refresh(Site::Ex).cursor.as_deref(), Some("next=9"));
    c.list_mut(Site::Ex).search.query.text = "sea".into();
    c.begin(Site::Ex);
    let fresh = c.refresh(Site::Ex);
    assert_eq!(fresh.cursor, None);
    assert_eq!(fresh.search.query.text, "sea");
}

#[test]
fn a_tag_turns_between_with_and_without_and_stays_in_the_search() {
    let (rain, night) = (Tag::new("other", "rain"), Tag::new("other", "night"));
    let mut query = Query::default();
    query.add(rain.clone(), false);
    query.add(night.clone(), true);
    flip(&mut query, &rain);
    assert_eq!(query.chips, [(rain.clone(), true), (night.clone(), true)]);
    flip(&mut query, &rain);
    flip(&mut query, &Tag::new("other", "snow"));
    assert_eq!(query.chips, [(rain, false), (night, true)]);
}

fn dated(site: Site, id: u64) -> Page {
    let mut page = answer(site, id, Some("next=9"));
    page.paging.by_date = true;
    page
}

#[test]
fn exhentai_goes_to_a_gallery_number_or_a_share_of_the_newest_one() {
    let mut c = Catalog::default();
    let gallery = Move::Gallery(500);
    assert_eq!(c.turn(Site::Ex, gallery.clone(), 0.), Step::Stay);
    let first = c.begin(Site::Ex);
    c.finish(first, Ok(dated(Site::Ex, 1000)));
    let list = c.list(Site::Ex);
    assert_eq!(list.moves(" 500 "), std::slice::from_ref(&gallery));
    assert_eq!(list.moves("25%"), [Move::Percent(25)]);
    for typed in ["", "0", "-3", "101%", "%", "night 5"] {
        assert!(list.moves(typed).is_empty(), "{typed}");
    }
    let quarter = loaded(c.turn(Site::Ex, Move::Percent(25), 0.));
    assert_eq!(quarter.cursor.as_deref(), Some("next=751"));
    c.finish(quarter, Ok(dated(Site::Ex, 750)));
    let half = loaded(c.turn(Site::Ex, Move::Percent(50), 0.));
    assert_eq!(half.cursor.as_deref(), Some("next=501"));
    c.finish(half, Ok(dated(Site::Ex, 500)));
    let jump = loaded(c.turn(Site::Ex, gallery.clone(), 0.));
    assert_eq!(jump.cursor.as_deref(), Some("next=501"));
    c.list_mut(Site::Ex).search.feed = Feed::Favorites;
    let favorites = c.begin(Site::Ex);
    c.finish(favorites, Ok(dated(Site::Ex, 1000)));
    assert!(c.list(Site::Ex).moves("500").is_empty());
    assert_eq!(c.turn(Site::Ex, gallery, 0.), Step::Stay);
    assert_eq!(c.turn(Site::Ex, Move::Percent(50), 0.), Step::Stay);
}

#[test]
fn a_numbered_list_goes_to_a_page_or_a_share_of_its_pages() {
    let mut c = Catalog::default();
    let mut page = answer(Site::Nh, 1, Some("21"));
    page.paging.numbered = Some((20, 40));
    let first = c.begin(Site::Nh);
    c.finish(first, Ok(page));
    assert_eq!(c.list(Site::Nh).moves("40"), [Move::Page(40)]);
    assert!(c.list(Site::Nh).moves("41").is_empty());
    assert_eq!(c.turn(Site::Nh, Move::Gallery(5), 0.), Step::Stay);
    assert_eq!(c.turn(Site::Nh, Move::Percent(50), 0.), Step::Stay);
    let start = loaded(c.turn(Site::Nh, Move::Percent(0), 0.));
    assert_eq!(start.cursor.as_deref(), Some("1"));
    c.stop(Site::Nh);
    let later = loaded(c.turn(Site::Nh, Move::Percent(75), 0.));
    assert_eq!(later.cursor.as_deref(), Some("30"));
}

#[test]
fn the_inspected_query_shows_what_is_sent_and_nothing_private() {
    let mut c = Catalog::default();
    assert_eq!(c.sent(Site::Ex), Ok(vec![]));
    let search = &mut c.list_mut(Site::Ex).search;
    search.query.text = "sea".into();
    search.filters.rating = Some(4);
    let first = c.begin(Site::Ex);
    c.finish(first, Ok(answer(Site::Ex, 9, Some("next=9"))));
    let next = loaded(c.turn(Site::Ex, Move::Next, 0.));
    c.finish(next, Ok(answer(Site::Ex, 8, None)));
    assert_eq!(
        c.sent(Site::Ex),
        Ok(vec![
            "f_search=sea".into(),
            "f_srdd=4".into(),
            "next=9".into()
        ])
    );
    let search = &mut c.list_mut(Site::Ex).search;
    search.query.add(Tag::new("local", "secret shelf"), false);
    assert!(!c.sent(Site::Ex).unwrap_err().contains("secret"));
    let search = &mut c.list_mut(Site::Ex).search;
    *search = Search::new(Site::Ex);
    search.feed = Feed::Favorites;
    search.query.text = "my own words".into();
    search.filters.scope = SearchScope::Notes;
    assert!(!c.sent(Site::Ex).unwrap_err().contains("words"));
}

#[test]
fn site_errors_are_whole_sentences_in_the_readers_words() {
    let unreadable = "The site sent an answer that Koma can't read. Try again later.";
    let refused =
        "The site refused access. Check your sign-in, or open the site in a browser once.";
    for (error, said) in [
        ("Invalid server list", unreadable),
        ("Provider response unavailable", unreadable),
        ("Invalid provider response. Check access.", unreadable),
        ("Missing gallery metadata", unreadable),
        (
            "HTTP 503. Provider request failed.",
            "The site answered with error 503.",
        ),
        (
            "HTTP 403. Access denied. Check your sign-in or provider challenge.",
            refused,
        ),
        (
            "HTTP 503. Retry in 40 seconds.",
            "The site asks Koma to wait. Try again in 40 seconds.",
        ),
        ("Request timed out", "Request timed out."),
        (
            "Connection timed out. Retry.",
            "Connection timed out. Retry.",
        ),
    ] {
        assert_eq!(explain(error, Locale::English), said);
        for locale in Locale::ALL {
            let said = explain(error, locale);
            assert!(said.ends_with(['.', '。']), "{}: {said}", locale.code());
            assert!(!said.ends_with("..") && !said.contains(".。"), "{said}");
        }
    }
    assert_eq!(
        explain("Invalid server list", Locale::from_code("ru")),
        "Сайт прислал ответ, который Koma не может прочитать. Повторите попытку позже."
    );
}

#[test]
fn the_first_search_of_a_page_keeps_its_list_and_its_private_notes() {
    let mut search = Search::new(Site::Ex);
    search.show(Site::Ex, Feed::Favorites);
    search.filters.scope = SearchScope::Notes;
    search.query = Query::default();
    search.settle(Site::Ex);
    assert_eq!(search.feed, Feed::Favorites);
    assert_eq!(search.filters.scope, SearchScope::Notes);
    assert_eq!(search.query.source, Some(Site::Ex));
}
