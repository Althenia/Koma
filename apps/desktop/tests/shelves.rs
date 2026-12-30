use koma_desktop::profile::Profile;
use koma_domain::{
    CardTags, Gallery, Layout, Library, LibraryView, LocalOrder, Narrow, Query, ShelfBar,
    ShelfScroll, Site, SortOrder, toggle,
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
    assert_eq!(saved.opened, lib.opened);
    assert_eq!(saved.opened.len(), 2);
    saved.forget_history(&a.url);
    assert_eq!(saved.history, std::slice::from_ref(&b.url));
    assert!(!saved.opened.contains_key(&a.url));
    assert_eq!(saved.progress[&a.url], 7);
    saved.clear_history();
    assert!(saved.history.is_empty() && saved.opened.is_empty());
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
    assert!(saved.opened.is_empty());
    assert_eq!(std::fs::read(archive).unwrap(), b"PK");
}

#[test]
fn view_choices_and_shelf_overrides_restore_after_a_restart() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("library.json");
    let mut lib = Library::default();
    lib.read(&book(2), 7);
    lib.layout = Layout::List;
    lib.layouts.insert(2, Layout::Waterfall);
    lib.card_tags = CardTags::All;
    lib.whole_covers = true;
    let options = &mut lib.shelf_options;
    options.beside = true;
    options.waterfall_columns = 5;
    options.return_top = false;
    options.prefetch = true;
    options.local_order = LocalOrder::MostBooks;
    options.site_order = SortOrder::PagesDesc;
    Profile::save(&path, &lib).unwrap();
    let mut saved = Profile::load(&path).unwrap();
    let options = &saved.shelf_options;
    assert!(options.beside && options.prefetch && !options.return_top);
    assert_eq!(options.columns(8), 5);
    assert_eq!(options.columns(2), 2);
    assert_eq!(options.local_order, LocalOrder::MostBooks);
    assert_eq!(options.site_order, SortOrder::PagesDesc);
    assert_eq!(saved.card_tags, CardTags::All);
    assert!(saved.whole_covers);
    assert_eq!(saved.view_mode(2), Layout::Waterfall);
    assert_eq!(saved.view_mode(4), Layout::List);
    saved.layouts.remove(&2);
    assert_eq!(saved.view_mode(2), Layout::List);
    assert_eq!(saved.progress[&book(2).url], 7);
}

#[test]
fn a_library_from_the_last_version_keeps_its_views_and_split() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("library.json");
    std::fs::write(
        &path,
        br#"{"layout":"Flat","layouts":{"2":"Gallery","4":"List","5":"Grid"},"shelf_options":{"split":true,"bar":"Always","split_percent":40,"follow_aspect":true,"tall_split":true,"wide_split":false},"maintenance":{"gallery_limit":100}}"#,
    )
    .unwrap();
    let lib = Profile::load(&path).unwrap();
    assert_eq!(lib.view_mode(0), Layout::List);
    assert_eq!(lib.view_mode(2), Layout::Covers);
    assert_eq!(lib.view_mode(4), Layout::Detailed);
    assert_eq!(lib.view_mode(5), Layout::Gallery);
    assert!(lib.shelf_options.beside);
    assert_eq!(lib.shelf_options.bar, ShelfBar::Always);
    assert_eq!(lib.maintenance.gallery_limit, Some(100));
    assert_eq!(lib.shelf_options.list_width((1600., 900.)), None);
    assert_eq!(lib.shelf_options.list_width((1200., 1600.)), Some(480.));
}

#[test]
fn a_book_beside_the_list_follows_the_window_and_keeps_both_sides_usable() {
    let mut options = Library::default().shelf_options;
    assert_eq!(options.list_width((1440., 900.)), None);
    options.beside = true;
    assert_eq!(options.list_width((1440., 900.)), Some(648.));
    assert_eq!(options.list_width((1199., 900.)), None);
    for (percent, width) in [(0, 416.), (25, 416.), (60, 720.), (75, 784.), (100, 784.)] {
        options.split_percent = percent;
        assert_eq!(options.list_width((1200., 900.)), Some(width), "{percent}");
    }
    options.split_percent = 45;
    options.follow_aspect = true;
    assert_eq!(options.list_width((1440., 900.)), Some(648.));
    assert_eq!(options.list_width((900., 1440.)), None);
    options.tall_split = true;
    assert_eq!(options.list_width((900., 1440.)), Some(416.));
    options.wide_split = false;
    assert_eq!(options.list_width((1440., 900.)), None);
}

#[test]
fn sorting_keeps_every_book_and_never_reorders_saved_history() {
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
    let shelf = |query: &Query, order| {
        lib.shelf(
            LibraryView::History,
            query,
            &Narrow::default(),
            order,
            &|_| false,
        )
    };
    let all = Query::default();
    assert_eq!(shelf(&all, SortOrder::Recent), [3, 2, 1, 0]);
    assert_eq!(shelf(&all, SortOrder::Opened), [3, 2, 1, 0]);
    assert_eq!(shelf(&all, SortOrder::TitleAsc), [3, 2, 1, 0]);
    assert_eq!(shelf(&all, SortOrder::PagesDesc), [0, 3, 1, 2]);
    let missing = Query {
        text: "missing".into(),
        ..Default::default()
    };
    assert!(shelf(&missing, SortOrder::Recent).is_empty());
    assert_eq!(lib.history, original);
}

#[test]
fn the_top_bar_hides_only_in_the_chosen_direction_and_restores_after_a_restart() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("library.json");
    std::fs::write(&path, br#"{"tab_order":[5,2,0]}"#).unwrap();
    let mut lib = Profile::load(&path).unwrap();
    assert_eq!(lib.shelf_options.bar, ShelfBar::Off);
    for (name, bar, down, up) in [
        ("Off", ShelfBar::Off, true, true),
        ("Always", ShelfBar::Always, true, true),
        ("HideDown", ShelfBar::HideDown, false, true),
        ("HideUp", ShelfBar::HideUp, true, false),
    ] {
        let old = format!(r#"{{"shelf_options":{{"bar":"{name}"}}}}"#);
        std::fs::write(&path, old).unwrap();
        assert_eq!(Profile::load(&path).unwrap().shelf_options.bar, bar);
        lib.shelf_options.bar = bar;
        Profile::save(&path, &lib).unwrap();
        let mode = Profile::load(&path).unwrap().shelf_options.bar;
        assert_eq!(mode, bar);
        assert!(mode.visible_after(None));
        assert_eq!(mode.visible_after(Some(ShelfScroll::Down)), down);
        assert_eq!(mode.visible_after(Some(ShelfScroll::Up)), up);
    }
}

#[test]
fn folders_survive_a_restart_and_a_library_from_before_folders_loads_unchanged() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("library.json");
    let old = br#"{"schema":2,"entries":[{"url":"local-1","site":"Local","cover":"","pages":12,"title":"Book 01","tags":[{"kind":"group","name":"blue"}]}],"favorites":["local-1"]}"#;
    std::fs::write(&path, old).unwrap();
    let mut lib = Profile::load(&path).unwrap();
    assert!(lib.own_folders.is_empty());
    assert_eq!(lib.entries.len(), 1);
    assert_eq!(lib.favorites, ["local-1"]);
    let saved = |lib: &Library| {
        Profile::save(&path, lib).unwrap();
        Profile::load(&path).unwrap()
    };
    lib.create_folder("Summer").unwrap();
    lib.create_folder("Later this year").unwrap();
    lib.file_book("local-1", "Summer").unwrap();
    let mut back = saved(&lib);
    assert_eq!(back.own_folders, lib.own_folders);
    assert_eq!(back.folder_of("local-1"), Some("Summer"));
    back.rename_folder("Summer", "Autumn").unwrap();
    back.remove_folder("Later this year");
    let back = saved(&back);
    assert_eq!(back.own_folders.len(), 1);
    assert_eq!(back.folder_of("local-1"), Some("Autumn"));
    assert_eq!(back.entries.len(), 1);
}
