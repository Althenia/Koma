use koma_desktop::profile::Profile;
use koma_domain::{
    Gallery, Layout, Library, LibraryView, LocalOrder, Query, Site, SortOrder, Tag, toggle,
};

fn book(n: usize) -> Gallery {
    Gallery {
        url: format!("local-{n}"),
        site: Site::Local,
        cover: String::new(),
        pages: 12,
        title: format!("Book {n:02}"),
        tags: vec![],
    }
}

#[test]
fn one_entry_independent_flags_history_and_removal_leave_the_archive_alone() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("library.json");
    let archive = folder.path().join("kept.zip");
    std::fs::write(&archive, b"PK").unwrap();
    let mut lib = Library::default();
    let mut a = book(1);
    a.url = archive.to_str().unwrap().into();
    let b = book(2);
    lib.keep(&a);
    lib.keep(&a);
    assert_eq!(lib.entries.len(), 1);
    assert!(lib.history.is_empty());
    toggle(&mut lib.favorites, a.url.clone());
    toggle(&mut lib.later, a.url.clone());
    toggle(&mut lib.favorites, a.url.clone());
    assert_eq!(lib.later, std::slice::from_ref(&a.url));
    assert!(lib.favorites.is_empty());
    toggle(&mut lib.favorites, a.url.clone());
    lib.read(&a, 3);
    lib.read(&b, 4);
    lib.read(&a, 7);
    Profile::save(&path, &lib).unwrap();
    let mut saved = Profile::load(&path).unwrap();
    assert_eq!(saved.history, [a.url.clone(), b.url.clone()]);
    assert_eq!(saved.progress[&a.url], 7);
    saved.forget_history(&a.url);
    assert_eq!(saved.history, std::slice::from_ref(&b.url));
    saved.clear_history();
    assert!(saved.history.is_empty());
    assert_eq!(saved.entries.len(), 2);
    assert_eq!(saved.progress[&a.url], 7);
    assert_eq!(saved.favorites, std::slice::from_ref(&a.url));
    assert_eq!(saved.later, std::slice::from_ref(&a.url));
    saved.read(&a, 8);
    saved.remove(&a.url);
    assert_eq!(saved.entries.len(), 1);
    assert_eq!(saved.progress.len(), 1);
    assert_eq!(saved.progress[&b.url], 4);
    assert!(saved.favorites.is_empty() && saved.later.is_empty() && saved.history.is_empty());
    assert_eq!(std::fs::read(archive).unwrap(), b"PK");
}

#[test]
fn history_retries_a_missing_record_in_place_and_clamps_after_removal() {
    let mut lib = Library::default();
    for n in 0..51 {
        lib.read(&book(n), 3);
    }
    lib.history.push(book(50).url);
    lib.entries.remove(0);
    let q = Query::default();
    let first = lib.history_page(&q, 0);
    assert_eq!(
        (first.pages, first.items.len(), first.unavailable),
        (2, 50, 0)
    );
    let last = lib.history_page(&q, 1);
    assert_eq!(last.unavailable, 1);
    assert!(last.items.is_empty());
    lib.keep(&book(0));
    let retry = lib.history_page(&q, 1);
    assert_eq!(retry.unavailable, 0);
    assert_eq!(retry.items.len(), 1);
    assert_eq!(lib.entries[retry.items[0]].title, "Book 00");
    assert_eq!(lib.history_page(&q, 1).items, retry.items);
    lib.forget_history(&book(0).url);
    assert_eq!(lib.history_page(&q, 1).page, 0);
    lib.sort = SortOrder::TitleAsc;
    let filtered = lib.history_page(
        &Query {
            text: "Book 03".into(),
            ..Default::default()
        },
        1,
    );
    assert_eq!(filtered.items.len(), 1);
    assert_eq!(lib.entries[filtered.items[0]].title, "Book 03");
}

#[test]
fn local_groups_follow_order_and_filter_without_mixing_remote_books() {
    let mut lib = Library::default();
    for (n, group) in ["amber", "blue", "blue", "amber", "blue", "cyan"]
        .into_iter()
        .enumerate()
    {
        let mut g = book(n);
        g.tags = vec![
            Tag::new("group", group),
            Tag::new("language", "English"),
            Tag::new("artist", "Pine"),
        ];
        if n == 3 {
            g.site = Site::Nh;
        }
        lib.keep(&g);
    }
    let mut q = Query::default();
    let groups = |lib: &Library, q: &Query| {
        lib.local_groups(q)
            .into_iter()
            .map(|g| (g.name, g.count))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        groups(&lib, &q),
        [("cyan".into(), 1), ("blue".into(), 3), ("amber".into(), 1)]
    );
    lib.shelf_options.local_order = LocalOrder::Name;
    assert_eq!(groups(&lib, &q)[0].0, "amber");
    lib.shelf_options.local_order = LocalOrder::MostBooks;
    assert_eq!(groups(&lib, &q)[0].0, "blue");
    q.text = "book pine".into();
    q.add(Tag::new("language", "English"), false);
    q.add(Tag::new("group", "blue"), true);
    q.source = Some(Site::Local);
    assert_eq!(groups(&lib, &q).len(), 2);
    assert_eq!(
        lib.filtered(LibraryView::Library, &q, SortOrder::Recent)
            .len(),
        2
    );
    q.source = Some(Site::Nh);
    assert!(groups(&lib, &q).is_empty());
    assert_eq!(
        lib.filtered(LibraryView::Library, &Query::default(), SortOrder::Recent)
            .len(),
        6
    );
}

#[test]
fn aspect_split_and_shelf_overrides_restore_without_moving_the_reader() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("library.json");
    let mut lib = Library::default();
    lib.read(&book(2), 7);
    lib.layout = Layout::List;
    lib.layouts.insert(2, Layout::Waterfall);
    let options = &mut lib.shelf_options;
    options.follow_aspect = true;
    options.wide_split = true;
    options.tall_split = false;
    options.split_percent = 45;
    options.waterfall_columns = 5;
    options.return_top = true;
    options.prefetch = true;
    Profile::save(&path, &lib).unwrap();
    let mut saved = Profile::load(&path).unwrap();
    let options = &saved.shelf_options;
    assert_eq!(options.split_width(1032., true), Some(450.));
    assert_eq!(options.split_width(1032., false), None);
    assert_eq!(options.split_width(552., true), None);
    assert_eq!(options.split_width(1032., true), Some(450.));
    assert_eq!(options.columns(8), 5);
    assert_eq!(options.columns(2), 2);
    assert!(options.return_top && options.prefetch);
    assert_eq!(saved.view_mode(2), Layout::Waterfall);
    assert_eq!(saved.view_mode(4), Layout::List);
    saved.layouts.remove(&2);
    assert_eq!(saved.view_mode(2), Layout::List);
    assert_eq!(saved.progress[&book(2).url], 7);
}

#[test]
fn sorting_history_keeps_matching_books_and_never_reorders_saved_history() {
    let mut lib = Library::default();
    for (n, (title, pages)) in [("Zebra", 20), ("Apple", 10), ("apple", 10), ("Apple", 10)]
        .into_iter()
        .enumerate()
    {
        let mut entry = book(n);
        entry.title = title.into();
        entry.pages = pages;
        lib.read(&entry, 1);
    }
    let original = lib.history.clone();
    let all = Query::default();
    lib.sort = SortOrder::TitleAsc;
    assert_eq!(lib.history_page(&all, 0).items, [3, 2, 1, 0]);
    lib.sort = SortOrder::PagesDesc;
    assert_eq!(lib.history_page(&all, 0).items, [0, 3, 1, 2]);
    lib.sort = SortOrder::Recent;
    let missing = Query {
        text: "missing".into(),
        ..Default::default()
    };
    assert!(lib.history_page(&missing, 0).items.is_empty());
    assert_eq!(lib.history_page(&all, 0).items, [3, 2, 1, 0]);
    assert_eq!(lib.history, original);
}

#[test]
fn shelf_bar_hides_only_in_the_chosen_direction_and_restores_after_restart() {
    use koma_domain::{ShelfBar, ShelfScroll};
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("library.json");
    std::fs::write(&path, br#"{"tab_order":[5,2,0]}"#).unwrap();
    let mut library = Profile::load(&path).unwrap();
    assert_eq!(library.shelf_options.bar, ShelfBar::Off);
    for (bar, initially, down, up) in [
        (ShelfBar::Off, false, false, false),
        (ShelfBar::Always, true, true, true),
        (ShelfBar::HideDown, true, false, true),
        (ShelfBar::HideUp, true, true, false),
    ] {
        library.shelf_options.bar = bar;
        Profile::save(&path, &library).unwrap();
        let saved = Profile::load(&path).unwrap();
        assert_eq!(saved.tab_order, [5, 2, 0]);
        let mode = saved.shelf_options.bar;
        assert_eq!(mode, bar);
        assert_eq!(mode.visible_after(None), initially);
        assert_eq!(mode.visible_after(Some(ShelfScroll::Down)), down);
        assert_eq!(mode.visible_after(Some(ShelfScroll::Up)), up);
        assert_eq!(mode.visible_after(Some(ShelfScroll::Down)), down);
        assert_eq!(mode.visible_after(None), initially);
    }
}
