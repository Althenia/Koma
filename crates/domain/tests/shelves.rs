use koma_domain::*;

const DAY: i64 = 86_400;
const NOON: i64 = 1_798_545_600;

fn book(n: usize, site: Site, tags: &[(&str, &str)]) -> Gallery {
    Gallery {
        url: format!("book-{n}"),
        site,
        cover: String::new(),
        pages: 10,
        title: format!("Book {n:02}"),
        tags: tags
            .iter()
            .map(|(kind, name)| Tag::new(kind, name))
            .collect(),
    }
}

#[test]
fn bookmarks_survive_reopening_and_keep_the_reading_position_separate() {
    let g = book(1, Site::Local, &[]);
    let mut lib: Library = serde_json::from_str("{}").unwrap();
    for page in [0, 11] {
        lib.toggle_bookmark(&g, page);
    }
    assert!(lib.bookmarks.is_empty() && lib.entries.is_empty());
    lib.read(&g, 4);
    for page in [7, 3, 1, 3] {
        lib.toggle_bookmark(&g, page);
    }
    let mut lib: Library = serde_json::from_slice(&serde_json::to_vec(&lib).unwrap()).unwrap();
    assert_eq!(lib.progress[&g.url], 4);
    lib.reset_progress(&g.url);
    assert_eq!(lib.bookmarks[&g.url], [1, 7]);
    lib.toggle_bookmark(&g, 1);
    lib.toggle_bookmark(&g, 7);
    assert!(!lib.bookmarks.contains_key(&g.url));
    lib.toggle_bookmark(&g, 2);
    lib.remove(&g.url);
    assert!(lib.bookmarks.is_empty());
}

#[test]
fn bookmarks_follow_a_renamed_local_file_and_drop_missing_pages_on_refresh() {
    let mut lib = Library::default();
    let mut book = book(1, Site::Local, &[]);
    book.cover.clone_from(&book.url);
    for p in [1, 3, 10] {
        lib.toggle_bookmark(&book, p);
    }
    lib.rename_files(&[(book.url.clone(), "new".to_owned())].into());
    assert!(!lib.bookmarks.contains_key(&book.url));
    assert_eq!(lib.bookmarks["new"], [1, 3, 10]);
    lib.refresh_local("new", 3, LocalBook::default(), CoverChoice::page(1));
    assert_eq!(lib.bookmarks["new"], [1, 3]);
}

fn library() -> Library {
    let mut lib = Library::default();
    for (n, site, tags) in [
        (
            0,
            Site::Local,
            vec![("group", "amber"), ("language", "english")],
        ),
        (
            1,
            Site::Local,
            vec![("group", "blue"), ("language", "japanese"), ("tag", "rain")],
        ),
        (
            2,
            Site::Local,
            vec![("group", "blue"), ("language", "english"), ("tag", "rain")],
        ),
        (
            3,
            Site::Nh,
            vec![("group", "blue"), ("language", "english")],
        ),
        (4, Site::Ex, vec![("language", "english"), ("tag", "rain")]),
        (5, Site::Local, vec![]),
    ] {
        lib.keep(&book(n, site, &tags));
    }
    lib
}

fn shelf(lib: &Library, view: LibraryView, query: &Query, narrow: &Narrow) -> Vec<usize> {
    lib.shelf(view, query, narrow, SortOrder::Recent, &|g| {
        g.site == Site::Local
    })
}

fn facets(lib: &Library, query: &Query, narrow: &Narrow) -> Facets {
    lib.facets(LibraryView::Library, query, narrow, &|g| {
        g.site == Site::Local
    })
}

#[test]
fn each_filter_narrows_the_library_and_they_combine() {
    let mut lib = library();
    let entries = lib.entries.clone();
    lib.read(&entries[1], 4);
    lib.read(&entries[2], 10);
    let all = Query::default();
    let narrow = |change: fn(&mut Narrow)| {
        let mut narrow = Narrow::default();
        change(&mut narrow);
        shelf(&lib, LibraryView::Library, &all, &narrow)
    };
    assert_eq!(narrow(|_| ()), [5, 4, 3, 2, 1, 0]);
    assert_eq!(narrow(|n| n.languages = vec!["japanese".into()]), [1]);
    assert_eq!(
        narrow(|n| n.languages = vec!["japanese".into(), "english".into()]),
        [4, 3, 2, 1, 0]
    );
    assert_eq!(narrow(|n| n.state = ReadState::Unread), [5, 4, 3, 0]);
    assert_eq!(narrow(|n| n.state = ReadState::Finished), [2]);
    assert_eq!(narrow(|n| n.state = ReadState::Downloaded), [5, 2, 1, 0]);
    assert_eq!(narrow(|n| n.folder = Some("blue".into())), [2, 1]);
    assert_eq!(narrow(|n| n.folder = Some(String::new().into())), [5]);
    assert_eq!(
        narrow(|n| {
            n.folder = Some("blue".into());
            n.state = ReadState::Finished;
        }),
        [2]
    );
    assert!(narrow(|n| n.languages = vec!["thai".into()]).is_empty());
}

#[test]
fn every_count_is_what_choosing_that_filter_would_show() {
    let mut lib = library();
    let entries = lib.entries.clone();
    lib.read(&entries[1], 4);
    lib.read(&entries[2], 10);
    toggle(&mut lib.favorites, entries[4].url.clone());
    let query = Query {
        chips: vec![(Tag::new("tag", "rain"), false)],
        ..Default::default()
    };
    let narrow = Narrow {
        languages: vec!["english".into()],
        ..Default::default()
    };
    let facets = facets(&lib, &query, &narrow);
    for (language, count) in &facets.languages {
        let chosen = Narrow {
            languages: vec![language.clone()],
            ..narrow.clone()
        };
        assert_eq!(
            shelf(&lib, LibraryView::Library, &query, &chosen).len(),
            *count,
            "{language}"
        );
    }
    for (state, count) in ReadState::ALL.into_iter().zip(facets.states) {
        let chosen = Narrow {
            state,
            ..narrow.clone()
        };
        assert_eq!(
            shelf(&lib, LibraryView::Library, &query, &chosen).len(),
            count,
            "{state:?}"
        );
    }
    for (site, count) in &facets.sources {
        let chosen = Query {
            source: Some(*site),
            ..query.clone()
        };
        assert_eq!(
            shelf(&lib, LibraryView::Library, &chosen, &narrow).len(),
            *count,
            "{site:?}"
        );
    }
    for view in [
        LibraryView::Reading,
        LibraryView::Library,
        LibraryView::History,
        LibraryView::Favorites,
        LibraryView::Later,
    ] {
        assert_eq!(
            shelf(&lib, view, &query, &narrow).len(),
            facets.shelves[view as usize]
        );
    }
    assert_eq!(facets.held, 6);
}

#[test]
fn a_chosen_filter_stays_listed_when_nothing_fits_it() {
    let lib = library();
    let query = Query {
        text: "nothing has this name".into(),
        chips: vec![(Tag::new("tag", "rain"), true)],
        source: Some(Site::Nh),
    };
    let narrow = Narrow {
        languages: vec!["japanese".into()],
        ..Default::default()
    };
    let facets = facets(&lib, &query, &narrow);
    assert_eq!(facets.languages, [("japanese".to_owned(), 0)]);
    assert_eq!(facets.sources, [(Site::Nh, 0)]);
    assert_eq!(facets.tags, [(Tag::new("tag", "rain"), 0)]);
    assert_eq!(facets.held, 6);
    assert!(self::facets(&Library::default(), &Query::default(), &Narrow::default()).held == 0);
}

#[test]
fn folders_hold_only_books_on_this_device_in_the_chosen_order() {
    let mut lib = library();
    let entries = lib.entries.clone();
    lib.read(&entries[1], 4);
    let names = |lib: &Library| -> Vec<(String, usize, usize)> {
        facets(lib, &Query::default(), &Narrow::default())
            .folders
            .into_iter()
            .map(|folder| (folder.name, folder.books, folder.unread))
            .collect()
    };
    let (none, blue, amber) = (
        (String::new(), 1, 1),
        ("blue".to_owned(), 2, 1),
        ("amber".to_owned(), 1, 1),
    );
    assert_eq!(names(&lib), [none.clone(), blue.clone(), amber.clone()]);
    lib.shelf_options.local_order = LocalOrder::Name;
    assert_eq!(names(&lib), [none.clone(), amber.clone(), blue.clone()]);
    lib.shelf_options.local_order = LocalOrder::MostBooks;
    assert_eq!(names(&lib), [blue, none, amber]);
}

#[test]
fn a_folder_shows_at_most_three_covers_newest_first() {
    let mut lib = Library::default();
    for n in 0..5 {
        lib.keep(&book(n, Site::Local, &[("group", "blue")]));
    }
    let folders = facets(&lib, &Query::default(), &Narrow::default()).folders;
    assert_eq!(folders[0].books, 5);
    assert_eq!(folders[0].covers, [4, 3, 2]);
}

#[test]
fn reading_keeps_the_last_book_and_drops_other_finished_ones() {
    let mut lib = library();
    let entries = lib.entries.clone();
    lib.read(&entries[0], 10);
    lib.read(&entries[1], 5);
    lib.read(&entries[2], 10);
    let (all, any) = (Query::default(), Narrow::default());
    assert_eq!(shelf(&lib, LibraryView::Reading, &all, &any), [2, 1]);
    assert_eq!(shelf(&lib, LibraryView::History, &all, &any), [2, 1, 0]);
}

#[test]
fn history_counts_books_that_left_the_library() {
    let mut lib = library();
    let entries = lib.entries.clone();
    lib.read(&entries[0], 2);
    lib.read(&entries[1], 2);
    assert_eq!(lib.missing_history(), 0);
    lib.entries.remove(0);
    lib.history.push(entries[0].url.clone());
    assert_eq!(lib.missing_history(), 1);
    lib.keep(&entries[0]);
    assert_eq!(lib.missing_history(), 0);
}

#[test]
fn days_are_named_from_the_calendar_not_from_elapsed_hours() {
    let of = |at| Day::of(Some(at), NOON, true);
    assert_eq!(of(NOON), Day::Today);
    assert_eq!(of(NOON + 60), Day::Today);
    assert_eq!(of(NOON - DAY / 2), Day::Today);
    assert_eq!(of(NOON - DAY / 2 - 1), Day::Yesterday);
    assert_eq!(of(NOON - DAY - DAY / 2), Day::Yesterday);
    assert_eq!(
        of(NOON - 2 * DAY),
        Day::Date {
            day: 27,
            month: 12,
            year: None
        }
    );
    assert_eq!(
        of(NOON - 365 * DAY),
        Day::Date {
            day: 29,
            month: 12,
            year: Some(2025)
        }
    );
    assert_eq!(Day::of(None, NOON, true), Day::Earlier);
    assert_eq!(Day::of(Some(i64::MAX), NOON, true), Day::Earlier);
}

#[test]
fn a_book_with_a_new_address_keeps_its_latest_reading_date() {
    let mut lib = Library::default();
    lib.opened.insert("old".into(), 20);
    lib.opened.insert("new".into(), 10);
    lib.move_opened("old", "new");
    lib.move_opened("absent", "new");
    assert_eq!(lib.opened.len(), 1);
    assert_eq!(lib.opened["new"], 20);
}

#[test]
fn history_lists_every_opened_book_once_newest_first_and_takes_back_a_returning_one() {
    let mut lib = Library::default();
    let books: Vec<_> = (0..130).map(|n| book(n, Site::Local, &[])).collect();
    for opened in &books {
        lib.read(opened, 2);
    }
    lib.read(&books[0], 3);
    let shown = |lib: &Library| {
        shelf(
            lib,
            LibraryView::History,
            &Query::default(),
            &Narrow::default(),
        )
        .into_iter()
        .map(|index| lib.entries[index].url.clone())
        .collect::<Vec<_>>()
    };
    let newest_first: Vec<_> = std::iter::once(0)
        .chain((1..130).rev())
        .map(|n| books[n].url.clone())
        .collect();
    assert_eq!(shown(&lib), newest_first);
    lib.entries.retain(|entry| entry.url != books[7].url);
    assert_eq!(shown(&lib).len(), 129);
    assert_eq!(lib.missing_history(), 1);
    lib.keep(&books[7]);
    assert_eq!(shown(&lib), newest_first);
    assert_eq!(lib.missing_history(), 0);
}

#[test]
fn resetting_one_book_forgets_its_place_and_history_and_nothing_else() {
    let mut lib = library();
    let (first, second) = (lib.entries[0].clone(), lib.entries[1].clone());
    lib.read(&first, 4);
    lib.read(&second, 6);
    toggle(&mut lib.favorites, first.url.clone());
    toggle(&mut lib.later, first.url.clone());
    let held = lib.entries.len();
    for _ in 0..2 {
        lib.reset_progress(&first.url);
        assert_eq!(lib.history, std::slice::from_ref(&second.url));
        assert!(!lib.progress.contains_key(&first.url));
        assert!(!lib.opened.contains_key(&first.url));
        assert_eq!(lib.progress[&second.url], 6);
        assert_eq!(lib.entries.len(), held);
        assert_eq!(lib.favorites, std::slice::from_ref(&first.url));
        assert_eq!(lib.later, std::slice::from_ref(&first.url));
    }
}

#[test]
fn clearing_history_keeps_books_places_and_shelves() {
    let mut lib = library();
    let first = lib.entries[0].clone();
    lib.clear_history();
    assert!(lib.history.is_empty());
    lib.read(&first, 4);
    toggle(&mut lib.favorites, first.url.clone());
    toggle(&mut lib.later, first.url.clone());
    let held = lib.entries.len();
    lib.clear_history();
    assert!(lib.history.is_empty() && lib.opened.is_empty());
    assert_eq!(lib.entries.len(), held);
    assert_eq!(lib.progress[&first.url], 4);
    assert_eq!(lib.favorites, std::slice::from_ref(&first.url));
    assert_eq!(lib.later, std::slice::from_ref(&first.url));
    lib.read(&first, 5);
    assert_eq!(lib.history, std::slice::from_ref(&first.url));
}
