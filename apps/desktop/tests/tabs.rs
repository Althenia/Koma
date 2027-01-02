#![cfg(any(windows, target_os = "macos"))]
//! Provider tabs: each ExHentai or nhentai tab keeps its own search, page and
//! history, answers land only in the tab that asked, and the strip survives a
//! relaunch without its results.
use koma_desktop::catalog::{
    CLOSED_TABS, Catalog, KEPT_TABS, Move, Page, Request, Search, SourceState, Step, TabTitle,
};
use koma_domain::*;
use koma_provider::{Feed, Paging};

fn gallery(site: Site, id: u64) -> Gallery {
    let token = if site == Site::Nh { "" } else { "abcdef0123/" };
    Gallery {
        site,
        url: format!("https://{}/g/{id}/{token}", site.host()),
        title: format!("Book {id}"),
        cover: String::new(),
        pages: 30,
        tags: vec![],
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

fn loaded(step: Step) -> Request {
    match step {
        Step::Load(request) => *request,
        other => panic!("expected a request, got {other:?}"),
    }
}

fn words(site: Site, text: &str) -> Search {
    let mut search = Search::new(site);
    search.query.text = text.into();
    search
}

fn tagged(site: Site, tag: Tag) -> Search {
    let mut search = Search::new(site);
    search.query.add(tag, false);
    search
}

fn ids(c: &Catalog, site: Site) -> Vec<u64> {
    c.tabs(site).iter().map(|tab| tab.id()).collect()
}

fn texts(c: &Catalog, site: Site) -> Vec<String> {
    c.tabs(site)
        .iter()
        .map(|tab| tab.list().search.query.text.clone())
        .collect()
}

fn shown(c: &Catalog, site: Site) -> Vec<String> {
    c.items(site).iter().map(|g| g.url.clone()).collect()
}

/// A tab with one answered page, made the active tab.
fn answered(c: &mut Catalog, site: Site, text: &str, id: u64) -> u64 {
    let tab = c.open_tab(site, words(site, text), true);
    let request = c.begin(site);
    assert_eq!(request.tab(), tab);
    assert!(c.finish(request, Ok(answer(site, id, Some("next=9")))));
    tab
}

#[test]
fn each_site_starts_with_one_empty_tab() {
    let c = Catalog::default();
    for site in [Site::Ex, Site::Nh] {
        assert_eq!(c.tabs(site).len(), 1);
        assert_eq!(c.active_tab(site), 0);
        assert_eq!(c.list(site).search, Search::new(site));
        assert_eq!(c.tabs(site)[0].title(), TabTitle::Feed(Feed::Newest));
    }
    assert_ne!(c.tabs(Site::Ex)[0].id(), c.tabs(Site::Nh)[0].id());
}

#[test]
fn a_followed_tag_opens_beside_the_current_tab_and_leaves_it_untouched() {
    let site = Site::Ex;
    let mut c = Catalog::default();
    c.list_mut(site).search = words(site, "first");
    let first = c.begin(site);
    c.finish(first, Ok(answer(site, 1, Some("next=1"))));
    let next = loaded(c.turn(site, Move::Next, -40.));
    c.finish(next, Ok(answer(site, 2, None)));
    let original = c.tabs(site)[0].id();

    let tag = Tag::new("artist", "sky");
    let opened = c.open_tab(site, tagged(site, tag.clone()), true);
    assert_eq!(ids(&c, site), [original, opened]);
    assert_eq!(c.active_tab(site), 1);
    assert_eq!(c.list(site).state(), &SourceState::Idle);
    assert!(c.items(site).is_empty());
    assert_eq!(c.list(site).search.query.chips, [(tag.clone(), false)]);
    assert_eq!(
        c.tabs(site)[1].title(),
        TabTitle::Query(&c.tabs(site)[1].list().search.query)
    );
    let tagged_request = c.wake(site).expect("a new tab asks for its first page");
    assert_eq!(tagged_request.tab(), opened);
    c.finish(tagged_request, Ok(answer(site, 50, None)));

    assert!(c.select_tab(site, 0));
    assert_eq!(c.wake(site), None, "switching back must not ask again");
    assert_eq!(c.list(site).search.query.text, "first");
    assert_eq!(shown(&c, site), [gallery(site, 2).url]);
    assert!(c.list(site).has_trail());
    assert_eq!(c.turn(site, Move::Previous, 0.), Step::Restored(-40.));
    assert_eq!(shown(&c, site), [gallery(site, 1).url]);
    assert!(c.select_tab(site, 1));
    assert_eq!(shown(&c, site), [gallery(site, 50).url]);
    assert!(!c.select_tab(site, 1), "the active tab is already shown");
    assert!(!c.select_tab(site, 7));
}

#[test]
fn background_tabs_line_up_after_the_current_tab_in_the_order_they_were_opened() {
    let site = Site::Nh;
    let mut c = Catalog::default();
    let home = c.tabs(site)[0].id();
    let end = c.open_tab(site, words(site, "end"), false);
    assert_eq!(c.active_tab(site), 0);
    let one = c.open_tab(site, words(site, "one"), false);
    let two = c.open_tab(site, words(site, "two"), false);
    assert_eq!(ids(&c, site), [home, end, one, two]);
    c.select_tab(site, 0);
    let three = c.open_tab(site, words(site, "three"), false);
    let four = c.open_tab(site, words(site, "four"), false);
    assert_eq!(ids(&c, site), [home, three, four, end, one, two]);
    let focused = c.open_tab(site, words(site, "focused"), true);
    assert_eq!(ids(&c, site), [home, focused, three, four, end, one, two]);
    assert_eq!(c.active_tab(site), 1);
    assert_eq!(
        c.tabs(Site::Ex).len(),
        1,
        "the other site keeps its own strip"
    );
}

#[test]
fn a_new_empty_tab_goes_to_the_end_of_the_strip() {
    let site = Site::Ex;
    let mut c = Catalog::default();
    let first = c.active_id(site);
    let b = c.open_tab(site, words(site, "b"), true);
    let behind = c.open_tab(site, words(site, "c"), false);
    assert!(c.select_tab(site, 0));
    let blank = c.new_tab(site);
    assert_eq!(ids(&c, site), [first, b, behind, blank]);
    assert_eq!(c.active_tab(site), 3);
    assert!(c.list(site).search.query.text.is_empty());
}

#[test]
fn a_background_tab_loads_without_disturbing_the_shown_tab() {
    let site = Site::Ex;
    let mut c = Catalog::default();
    let shown_tab = answered(&mut c, site, "shown", 1);
    let hidden = c.open_tab(site, words(site, "hidden"), false);
    let request = c.begin_tab(site, hidden).expect("an idle tab starts");
    assert_eq!(request.tab(), hidden);
    assert_eq!(request.search.query.text, "hidden");
    assert_eq!(c.tabs(site)[c.active_tab(site)].id(), shown_tab);
    assert_eq!(c.list(site).state(), &SourceState::Ready);
    assert!(c.finish(request, Ok(answer(site, 7, None))));
    assert_eq!(shown(&c, site), [gallery(site, 1).url]);
    let at = c.tab_index(site, hidden).unwrap();
    assert_eq!(
        c.tabs(site)[at].list().page().unwrap().rows,
        [gallery(site, 7)]
    );
    assert_eq!(c.begin_tab(site, 999), None);
}

#[test]
fn answers_land_only_in_the_tab_that_asked() {
    let site = Site::Ex;
    let mut c = Catalog::default();
    c.list_mut(site).search = words(site, "a");
    let a = c.tabs(site)[0].id();
    let for_a = c.begin(site);
    let b = c.open_tab(site, words(site, "b"), true);
    let for_b = c.begin(site);
    assert_ne!(for_a, for_b);

    assert!(c.finish(for_a.clone(), Ok(answer(site, 1, None))));
    assert!(c.list(site).loading(), "B still waits for its own answer");
    assert!(c.items(site).is_empty());
    assert!(
        !c.finish(for_a, Ok(answer(site, 2, None))),
        "an answer lands once"
    );
    assert!(c.finish(for_b, Ok(answer(site, 3, None))));
    assert_eq!(shown(&c, site), [gallery(site, 3).url]);
    c.select_tab(site, c.tab_index(site, a).unwrap());
    assert_eq!(shown(&c, site), [gallery(site, 1).url]);

    // A newer request in the same tab replaces the older one.
    let older = c.refresh(site);
    let newer = c.refresh(site);
    assert!(!c.finish(older, Ok(answer(site, 4, None))));
    assert!(c.finish(newer, Ok(answer(site, 5, None))));

    // A closed tab, and a last tab that was reset, accept nothing late.
    let late_b = {
        c.select_tab(site, c.tab_index(site, b).unwrap());
        c.refresh(site)
    };
    c.close_tab(site, c.tab_index(site, b).unwrap());
    assert!(!c.finish(late_b, Ok(answer(site, 6, None))));
    assert_eq!(shown(&c, site), [gallery(site, 5).url]);
    let late_a = c.refresh(site);
    c.close_tab(site, 0);
    assert_eq!(c.tabs(site).len(), 1);
    assert!(!c.finish(late_a, Ok(answer(site, 8, None))));
    assert!(c.items(site).is_empty());
    assert_eq!(c.list(site).search, Search::new(site));
}

#[test]
fn closing_picks_the_neighbor_and_the_last_tab_resets_instead() {
    let site = Site::Ex;
    let mut c = Catalog::default();
    c.list_mut(site).search = words(site, "a");
    for text in ["b", "c", "d"] {
        c.open_tab(site, words(site, text), true);
    }
    assert_eq!(texts(&c, site), ["a", "b", "c", "d"]);
    c.select_tab(site, 1);
    assert!(c.close_tab(site, 1));
    assert_eq!(texts(&c, site), ["a", "c", "d"]);
    assert_eq!(c.list(site).search.query.text, "c", "the tab to the right");
    c.select_tab(site, 2);
    c.close_tab(site, 2);
    assert_eq!(
        c.list(site).search.query.text,
        "c",
        "the last tab falls back left"
    );
    c.close_tab(site, 0);
    assert_eq!(texts(&c, site), ["c"]);
    assert_eq!(c.active_tab(site), 0);
    let before = c.tabs(site)[0].id();
    assert!(!c.close_tab(site, 0), "the only tab is reset, not removed");
    assert_eq!(c.tabs(site).len(), 1);
    assert_ne!(c.tabs(site)[0].id(), before);
    assert_eq!(c.list(site).search, Search::new(site));
    assert!(!c.close_tab(site, 5));
    assert_eq!(c.tabs(site).len(), 1);
}

#[test]
fn closing_a_tab_left_of_the_active_one_keeps_the_same_tab_active() {
    let site = Site::Nh;
    let mut c = Catalog::default();
    c.list_mut(site).search = words(site, "a");
    c.open_tab(site, words(site, "b"), true);
    c.open_tab(site, words(site, "c"), true);
    c.close_tab(site, 0);
    assert_eq!(texts(&c, site), ["b", "c"]);
    assert_eq!(c.list(site).search.query.text, "c");
}

#[test]
fn a_reopened_tab_returns_to_its_place_search_and_page() {
    let site = Site::Ex;
    let mut c = Catalog::default();
    c.list_mut(site).search = words(site, "a");
    answered(&mut c, site, "b", 10);
    let next = loaded(c.turn(site, Move::Next, 0.));
    assert_eq!(next.cursor.as_deref(), Some("next=9"));
    c.finish(next, Ok(answer(site, 11, None)));
    c.list_mut(site).search.filters.order = SearchOrder::Popular;
    c.open_tab(site, words(site, "c"), true);
    c.close_tab(site, 1);
    c.close_tab(site, 1);
    assert_eq!(texts(&c, site), ["a"]);

    assert!(c.reopen_tab(site).is_some());
    assert_eq!(texts(&c, site), ["a", "c"]);
    assert_eq!(c.active_tab(site), 1);
    assert!(c.reopen_tab(site).is_some());
    assert_eq!(texts(&c, site), ["a", "b", "c"]);
    assert_eq!(c.active_tab(site), 1);
    assert_eq!(c.list(site).state(), &SourceState::Idle);
    assert_eq!(c.list(site).search.filters.order, SearchOrder::Popular);
    let again = c.wake(site).expect("a reopened tab loads its page again");
    assert_eq!(again.cursor.as_deref(), Some("next=9"));
    assert_eq!(again.search.query.text, "b");
    assert!(c.finish(again, Ok(answer(site, 11, None))));
    assert_eq!(shown(&c, site), [gallery(site, 11).url]);
    assert_eq!(c.reopen_tab(site), None, "nothing else was closed");
}

#[test]
fn a_reset_last_tab_can_be_reopened() {
    let site = Site::Nh;
    let mut c = Catalog::default();
    c.list_mut(site).search = words(site, "only");
    c.close_tab(site, 0);
    assert_eq!(c.list(site).search, Search::new(site));
    c.reopen_tab(site);
    assert_eq!(texts(&c, site), ["", "only"]);
    assert_eq!(c.active_tab(site), 1);
}

#[test]
fn closed_tabs_are_remembered_up_to_a_limit() {
    let site = Site::Ex;
    let mut c = Catalog::default();
    for n in 0..CLOSED_TABS + 5 {
        c.open_tab(site, words(site, &n.to_string()), true);
        c.close_tab(site, c.active_tab(site));
    }
    let mut reopened = 0;
    while c.reopen_tab(site).is_some() {
        reopened += 1;
    }
    assert_eq!(reopened, CLOSED_TABS);
    assert_eq!(
        c.list(site).search.query.text,
        "5",
        "the oldest closed tabs are forgotten first"
    );
}

#[test]
fn tabs_reorder_and_keep_the_same_tab_active() {
    let site = Site::Ex;
    let mut c = Catalog::default();
    c.list_mut(site).search = words(site, "a");
    c.open_tab(site, words(site, "b"), true);
    c.open_tab(site, words(site, "c"), true);
    c.select_tab(site, 1);
    assert!(c.move_tab(site, 0, 2));
    assert_eq!(texts(&c, site), ["b", "c", "a"]);
    assert_eq!(c.list(site).search.query.text, "b");
    assert!(c.move_tab(site, 0, 1));
    assert_eq!(texts(&c, site), ["c", "b", "a"]);
    assert_eq!(c.active_tab(site), 1);
    assert!(!c.move_tab(site, 1, 1));
    assert!(!c.move_tab(site, 0, 3));
    assert!(!c.move_tab(site, 4, 0));
    assert_eq!(texts(&c, site), ["c", "b", "a"]);
}

#[test]
fn next_and_previous_wrap_around_the_strip() {
    let site = Site::Nh;
    let mut c = Catalog::default();
    assert!(!c.cycle_tab(site, true), "one tab has nowhere to go");
    c.list_mut(site).search = words(site, "a");
    c.open_tab(site, words(site, "b"), true);
    c.open_tab(site, words(site, "c"), true);
    assert!(c.cycle_tab(site, true));
    assert_eq!(c.list(site).search.query.text, "a");
    assert!(c.cycle_tab(site, false));
    assert_eq!(c.list(site).search.query.text, "c");
    assert!(c.cycle_tab(site, false));
    assert_eq!(c.list(site).search.query.text, "b");
}

#[test]
fn tab_titles_follow_the_search() {
    let site = Site::Ex;
    let mut c = Catalog::default();
    let mut search = Search::new(site);
    search.feed = Feed::Popular;
    c.open_tab(site, search, true);
    assert_eq!(c.tabs(site)[1].title(), TabTitle::Feed(Feed::Popular));
    let mut picture = Search::new(site);
    picture.filters.hash = "0123abcd".into();
    c.open_tab(site, picture, true);
    assert_eq!(c.tabs(site)[2].title(), TabTitle::Picture);
    c.open_tab(site, words(site, "  "), true);
    assert_eq!(c.tabs(site)[3].title(), TabTitle::Feed(Feed::Newest));
    c.open_tab(site, words(site, "sky"), true);
    let query = &c.tabs(site)[4].list().search.query;
    assert_eq!(c.tabs(site)[4].title(), TabTitle::Query(query));
    let related = Search {
        feed: Feed::Related(5),
        ..Search::new(Site::Nh)
    };
    c.open_tab(Site::Nh, related, true);
    assert_eq!(
        c.tabs(Site::Nh)[1].title(),
        TabTitle::Feed(Feed::Related(5))
    );
}

#[test]
fn only_recent_tabs_keep_their_results_in_memory() {
    let site = Site::Ex;
    let mut c = Catalog::default();
    let mut opened = vec![];
    for n in 0..KEPT_TABS as u64 + 4 {
        opened.push(answered(&mut c, site, &format!("t{n}"), n + 1));
    }
    let resident = c.tabs(site).iter().filter(|tab| tab.resident()).count();
    assert_eq!(resident, KEPT_TABS);
    assert!(c.tabs(site)[c.active_tab(site)].resident());

    // The first answered tab was used longest ago; it asks for the same page again.
    let at = c.tab_index(site, opened[0]).unwrap();
    assert!(!c.tabs(site)[at].resident());
    assert_eq!(c.tabs(site)[at].list().search.query.text, "t0");
    c.select_tab(site, at);
    let again = c.wake(site).expect("a forgotten page is read again");
    assert_eq!(again.tab(), opened[0]);
    assert!(c.finish(again, Ok(answer(site, 1, None))));
    let resident = c.tabs(site).iter().filter(|tab| tab.resident()).count();
    assert_eq!(resident, KEPT_TABS);
}

#[test]
fn a_tab_forgotten_while_loading_drops_its_late_answer_and_asks_again() {
    let site = Site::Nh;
    let mut c = Catalog::default();
    let first = c.tabs(site)[0].id();
    let slow = c.begin(site);
    for n in 0..KEPT_TABS as u64 {
        answered(&mut c, site, &format!("t{n}"), n + 1);
    }
    let at = c.tab_index(site, first).unwrap();
    assert!(!c.tabs(site)[at].resident());
    assert!(!c.finish(slow, Ok(answer(site, 90, None))));
    c.select_tab(site, at);
    assert!(c.wake(site).is_some());
}

#[test]
fn tabs_survive_a_relaunch_without_their_results() -> anyhow::Result<()> {
    let site = Site::Ex;
    let mut c = Catalog::default();
    c.list_mut(site).search = words(site, "a");
    answered(&mut c, site, "b", 10);
    let next = loaded(c.turn(site, Move::Next, 0.));
    c.finish(next, Ok(answer(site, 11, None)));
    c.list_mut(site).search.filters.order = SearchOrder::Popular;
    let request = c.resize(site, 50);
    c.finish(request, Ok(answer(site, 12, Some("next=3"))));
    let next = loaded(c.turn(site, Move::Next, 0.));
    c.finish(next, Ok(answer(site, 13, None)));
    let mut favorites = Search::new(site);
    favorites.feed = Feed::Favorites;
    favorites.filters.favorite_category = Some(3);
    c.open_tab(site, favorites.clone(), true);
    c.open_tab(Site::Nh, tagged(Site::Nh, Tag::new("tag", "cat")), true);
    c.move_tab(site, 2, 0);
    c.select_tab(site, 2);

    let mut prefs = DiscoveryPreferences::default();
    prefs.set_tabs(site, c.saved_tabs(site));
    prefs.set_tabs(Site::Nh, c.saved_tabs(Site::Nh));
    let json = serde_json::to_string(&prefs)?;
    let restored: DiscoveryPreferences = serde_json::from_str(&json)?;
    let mut back = Catalog::new(&restored);

    assert_eq!(texts(&back, site), ["", "a", "b"]);
    assert_eq!(back.tabs(site)[0].list().search.feed, Feed::Favorites);
    assert_eq!(back.tabs(site)[0].list().search.filters, favorites.filters);
    assert_eq!(back.active_tab(site), 2);
    assert_eq!(back.list(site).search.filters.order, SearchOrder::Popular);
    assert_eq!(back.list(site).state(), &SourceState::Idle);
    assert!(back.items(site).is_empty());
    assert_eq!(back.list(site).page_size(), 50);
    let page = back
        .wake(site)
        .expect("the active tab reads its page again");
    assert_eq!(page.cursor.as_deref(), Some("next=3"));
    assert_eq!(page.size, 50);
    assert_eq!(page.tab(), back.tabs(site)[2].id());
    assert_eq!(texts(&back, Site::Nh), ["", ""]);
    assert_eq!(back.active_tab(Site::Nh), 1);
    assert_eq!(
        back.list(Site::Nh).search.query.chips,
        [(Tag::new("tag", "cat"), false)]
    );
    Ok(())
}

#[test]
fn saved_tabs_that_do_not_fit_fall_back_safely() -> anyhow::Result<()> {
    let old: DiscoveryPreferences = serde_json::from_str(r#"{"ex_books":50}"#)?;
    let c = Catalog::new(&old);
    assert_eq!(c.tabs(Site::Ex).len(), 1);
    assert_eq!(c.list(Site::Ex).page_size(), 50);

    let odd: DiscoveryPreferences = serde_json::from_str(
        r#"{"ex_tabs":{"active":9,"tabs":[{"size":7,"query":{"text":"x","chips":[]}},{"feed":{"Related":4}}]}}"#,
    )?;
    let c = Catalog::new(&odd);
    assert_eq!(texts(&c, Site::Ex), ["x", ""]);
    assert_eq!(c.active_tab(Site::Ex), 1);
    assert_eq!(c.list(Site::Ex).search.feed, Feed::Related(4));
    assert_eq!(c.tabs(Site::Ex)[0].list().page_size(), 25);
    for tab in c.tabs(Site::Ex) {
        assert_eq!(tab.list().search.query.source, Some(Site::Ex));
    }
    Ok(())
}

#[test]
fn forgetting_a_site_clears_every_tab_but_keeps_their_searches() {
    let site = Site::Ex;
    let mut c = Catalog::default();
    c.list_mut(site).search = words(site, "a");
    let request = c.begin(site);
    c.finish(request, Ok(answer(site, 1, None)));
    answered(&mut c, site, "b", 2);
    c.forget_tabs(site);
    assert_eq!(texts(&c, site), ["a", "b"]);
    assert!(c.tabs(site).iter().all(|tab| tab.list().page().is_none()));
    c.select_tab(site, 0);
    assert!(c.wake(site).is_some());
}

fn rust_sources(folder: &std::path::Path, found: &mut Vec<std::path::PathBuf>) {
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            rust_sources(&path, found);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            found.push(path);
        }
    }
}

/// Closing a tab with motion on starts its closing animation from the click. GPUI's
/// `Window::request_animation_frame` reads the view being drawn and panics outside
/// a draw, so no handler may call it; frames are asked for with `on_next_frame`.
#[test]
fn no_code_asks_gpui_for_a_frame_outside_a_draw() {
    let mut files = Vec::new();
    rust_sources(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut files,
    );
    assert!(files.len() > 10, "{} source files", files.len());
    let mut calls = Vec::new();
    for file in files {
        let source = std::fs::read_to_string(&file).unwrap();
        for (line, text) in source.lines().enumerate() {
            let code = text.split("//").next().unwrap_or_default();
            if code.contains(".request_animation_frame(") {
                calls.push(format!("{}:{}", file.display(), line + 1));
            }
        }
    }
    assert!(
        calls.is_empty(),
        "request_animation_frame called at {calls:?}"
    );
}
