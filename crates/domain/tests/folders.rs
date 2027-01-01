use koma_domain::*;
use std::collections::HashMap;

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

/// Six books: two local ones in the imported folder "blue", one local without a folder, three from sites.
fn library() -> Library {
    let mut lib = Library::default();
    for (n, site, tags) in [
        (0, Site::Local, vec![("group", "blue"), ("tag", "rain")]),
        (1, Site::Local, vec![("group", "blue"), ("tag", "snow")]),
        (2, Site::Local, vec![("tag", "rain"), ("tag", "snow")]),
        (3, Site::Nh, vec![("tag", "rain"), ("artist", "ito haru")]),
        (4, Site::Ex, vec![("tag", "snow")]),
        (5, Site::Ex, vec![]),
    ] {
        lib.keep(&book(n, site, &tags));
    }
    lib
}

fn url(n: usize) -> String {
    format!("book-{n}")
}

fn shelf(lib: &Library, query: &Query, narrow: &Narrow) -> Vec<String> {
    lib.shelf(
        LibraryView::Library,
        query,
        narrow,
        SortOrder::Recent,
        &|_| true,
    )
    .into_iter()
    .map(|index| lib.entries[index].url.clone())
    .collect()
}

fn in_folder(lib: &Library, name: &str) -> Vec<String> {
    let narrow = Narrow {
        folder: Some(FolderId::Own(name.into())),
        ..Narrow::default()
    };
    shelf(lib, &Query::default(), &narrow)
}

fn folders(lib: &Library) -> Vec<(String, bool, usize)> {
    lib.facets(
        LibraryView::Library,
        &Query::default(),
        &Narrow::default(),
        &|_| true,
    )
    .folders
    .into_iter()
    .map(|folder| (folder.name, folder.own, folder.books))
    .collect()
}

#[test]
fn a_new_folder_takes_the_trimmed_name_and_shows_before_imported_folders() {
    let mut lib = library();
    assert_eq!(
        lib.create_folder("  Summer reads  "),
        Ok("Summer reads".into())
    );
    assert_eq!(lib.own_folders.len(), 1);
    assert_eq!(lib.own_folders[0].name, "Summer reads");
    assert!(lib.own_folders[0].books.is_empty());
    assert_eq!(
        folders(&lib),
        [
            ("Summer reads".to_owned(), true, 0),
            (String::new(), false, 1),
            ("blue".to_owned(), false, 2),
        ]
    );
    assert!(in_folder(&lib, "Summer reads").is_empty());
    assert_eq!(lib.entries.len(), 6);
}

#[test]
fn a_folder_needs_a_name_that_no_other_folder_has() {
    let mut lib = library();
    lib.create_folder("Summer").unwrap();
    let before = lib.own_folders.clone();
    for name in ["", "   ", "summer", " SUMMER ", "Blue", &"x".repeat(81)] {
        assert!(lib.create_folder(name).is_err(), "{name:?}");
    }
    assert_eq!(lib.own_folders, before);
    assert_eq!(lib.create_folder(&"x".repeat(80)), Ok("x".repeat(80)));
    assert_eq!(lib.own_folders.len(), 2);
}

#[test]
fn renaming_keeps_the_books_and_refuses_a_taken_or_empty_name() {
    let mut lib = library();
    lib.create_folder("Summer").unwrap();
    lib.create_folder("Winter").unwrap();
    lib.file_book(&url(3), "Summer").unwrap();
    assert!(lib.rename_folder("Summer", "winter").is_err());
    assert!(lib.rename_folder("Summer", " ").is_err());
    assert!(lib.rename_folder("Missing", "Spring").is_err());
    assert_eq!(in_folder(&lib, "Summer"), [url(3)]);
    assert_eq!(lib.rename_folder("Summer", " Autumn "), Ok("Autumn".into()));
    assert_eq!(in_folder(&lib, "Autumn"), [url(3)]);
    assert!(in_folder(&lib, "Summer").is_empty());
    assert_eq!(lib.rename_folder("Autumn", "AUTUMN"), Ok("AUTUMN".into()));
    assert_eq!(lib.folder_of(&url(3)), Some("AUTUMN"));
}

#[test]
fn removing_a_folder_keeps_its_books_in_the_library_and_on_their_shelves() {
    let mut lib = library();
    lib.create_folder("Summer").unwrap();
    lib.file_book(&url(3), "Summer").unwrap();
    lib.file_book(&url(0), "Summer").unwrap();
    toggle(&mut lib.favorites, url(3));
    lib.read(&lib.entries[0].clone(), 4);
    assert!(lib.remove_folder("Summer"));
    assert!(!lib.remove_folder("Summer"));
    assert!(lib.own_folders.is_empty());
    assert_eq!(lib.entries.len(), 6);
    assert_eq!(lib.favorites, [url(3)]);
    assert_eq!(lib.progress[&url(0)], 4);
    assert_eq!(lib.folder_of(&url(3)), None);
    assert!(in_folder(&lib, "Summer").is_empty());
    assert_eq!(shelf(&lib, &Query::default(), &Narrow::default()).len(), 6);
    let imported = Narrow {
        folder: Some("blue".into()),
        ..Narrow::default()
    };
    assert_eq!(shelf(&lib, &Query::default(), &imported), [url(1), url(0)]);
}

#[test]
fn filing_a_book_puts_it_in_one_folder_and_moving_it_takes_it_out_of_the_last() {
    let mut lib = library();
    lib.create_folder("Summer").unwrap();
    lib.create_folder("Winter").unwrap();
    assert_eq!(lib.file_book(&url(4), "Summer"), Ok(true));
    assert_eq!(lib.file_book(&url(4), "Summer"), Ok(false));
    assert_eq!(lib.file_book(&url(2), "summer"), Ok(true));
    assert_eq!(in_folder(&lib, "Summer"), [url(4), url(2)]);
    assert_eq!(lib.file_book(&url(4), "Winter"), Ok(true));
    assert_eq!(in_folder(&lib, "Summer"), [url(2)]);
    assert_eq!(in_folder(&lib, "Winter"), [url(4)]);
    assert_eq!(lib.folder_of(&url(4)), Some("Winter"));
    let counts: HashMap<_, _> = folders(&lib)
        .into_iter()
        .map(|(name, own, books)| ((name, own), books))
        .collect();
    assert_eq!(counts[&("Summer".to_owned(), true)], 1);
    assert_eq!(counts[&("Winter".to_owned(), true)], 1);
    assert_eq!(counts[&("blue".to_owned(), false)], 2);
}

#[test]
fn a_book_can_leave_its_folder_and_stays_in_the_library() {
    let mut lib = library();
    lib.create_folder("Summer").unwrap();
    lib.file_book(&url(1), "Summer").unwrap();
    assert_eq!(lib.unfile_book(&url(1)), Some("Summer".into()));
    assert_eq!(lib.unfile_book(&url(1)), None);
    assert!(in_folder(&lib, "Summer").is_empty());
    assert!(lib.entries.iter().any(|g| g.url == url(1)));
    assert_eq!(lib.own_folders.len(), 1);
}

#[test]
fn filing_refuses_a_missing_folder_or_a_book_outside_the_library_and_changes_nothing() {
    let mut lib = library();
    lib.create_folder("Summer").unwrap();
    let before = lib.own_folders.clone();
    assert!(lib.file_book("not-kept", "Summer").is_err());
    assert!(lib.file_book(&url(1), "Missing").is_err());
    assert_eq!(lib.own_folders, before);
}

#[test]
fn a_book_removed_from_the_library_leaves_its_folder_and_a_renamed_file_keeps_it() {
    let mut lib = library();
    lib.create_folder("Summer").unwrap();
    lib.file_book(&url(0), "Summer").unwrap();
    lib.file_book(&url(1), "Summer").unwrap();
    lib.remove(&url(0));
    assert_eq!(lib.own_folders[0].books, [url(1)]);
    let moved = HashMap::from([(url(1), "book-1-moved".to_owned())]);
    lib.rename_files(&moved);
    assert_eq!(lib.folder_of("book-1-moved"), Some("Summer"));
    assert_eq!(in_folder(&lib, "Summer"), ["book-1-moved"]);
}

#[test]
fn tags_are_included_and_excluded_together_and_inside_a_folder() {
    let mut lib = library();
    let rain = Tag::new("tag", "rain");
    let snow = Tag::new("tag", "snow");
    let mut query = Query::default();
    query.add(rain.clone(), false);
    let all = Narrow::default();
    assert_eq!(shelf(&lib, &query, &all), [url(3), url(2), url(0)]);
    query.add(snow.clone(), true);
    assert_eq!(shelf(&lib, &query, &all), [url(3), url(0)]);
    let mut without = Query::default();
    without.add(rain.clone(), true);
    assert_eq!(shelf(&lib, &without, &all), [url(5), url(4), url(1)]);
    lib.create_folder("Summer").unwrap();
    lib.file_book(&url(0), "Summer").unwrap();
    lib.file_book(&url(1), "Summer").unwrap();
    let summer = Narrow {
        folder: Some(FolderId::Own("Summer".into())),
        ..Narrow::default()
    };
    assert_eq!(shelf(&lib, &query, &summer), [url(0)]);
    let facets = lib.facets(LibraryView::Library, &query, &all, &|_| true);
    let summer_count = facets.folders.iter().find(|f| f.own).unwrap().books;
    assert_eq!(summer_count, 1);
}

#[test]
fn no_book_fits_the_tags_until_they_are_cleared() {
    let lib = library();
    let mut query = Query::default();
    query.add(Tag::new("tag", "rain"), false);
    query.add(Tag::new("tag", "rain"), true);
    query.add(Tag::new("artist", "nobody"), false);
    let narrow = Narrow::default();
    assert!(shelf(&lib, &query, &narrow).is_empty());
    let facets = lib.facets(LibraryView::Library, &query, &narrow, &|_| true);
    assert_eq!(facets.held, 6);
    assert!(
        facets
            .tags
            .iter()
            .any(|(tag, count)| tag.name == "nobody" && *count == 0)
    );
    query.chips.clear();
    assert_eq!(shelf(&lib, &query, &narrow).len(), 6);
}

#[test]
fn every_tag_on_the_shelf_is_offered_with_how_many_books_carry_it() {
    let mut lib = Library::default();
    for n in 0..40 {
        let name = format!("tag {n:02}");
        let tags: Vec<_> = (0..=n % 3).map(|_| ("tag", name.as_str())).collect();
        lib.keep(&book(n, Site::Ex, &tags));
        if n < 5 {
            lib.keep(&book(100 + n, Site::Ex, &[("tag", "tag 00")]));
        }
    }
    let facets = lib.facets(
        LibraryView::Library,
        &Query::default(),
        &Narrow::default(),
        &|_| true,
    );
    assert_eq!(facets.tags.len(), 40);
    assert_eq!(facets.tags[0], (Tag::new("tag", "tag 00"), 6));
    let mut query = Query::default();
    query.add(Tag::new("tag", "tag 07"), false);
    for (tag, count) in &lib
        .facets(LibraryView::Library, &query, &Narrow::default(), &|_| true)
        .tags
    {
        let mut more = query.clone();
        if !more.chips.iter().any(|(chip, _)| chip == tag) {
            more.add(tag.clone(), false);
        }
        assert_eq!(
            shelf(&lib, &more, &Narrow::default()).len(),
            *count,
            "{tag:?}"
        );
    }
}

#[test]
fn a_backup_brings_folders_back_and_a_backup_without_them_leaves_them_alone() {
    let real = |n: u32| Gallery {
        url: format!("https://nhentai.net/g/{n}/"),
        site: Site::Nh,
        cover: String::new(),
        pages: 10,
        title: format!("Book {n}"),
        tags: vec![],
    };
    let kept = |books: &[u32]| {
        let mut lib = Library::default();
        for n in books {
            lib.keep(&real(*n));
        }
        lib
    };
    let link = |n: u32| real(n).url;
    let dir = tempfile::tempdir().unwrap();
    let folder = SnapshotFolder::open(dir.path()).unwrap();
    let mut before = kept(&[1, 2, 3]);
    before.toggle_bookmark(&real(2), 7);
    before.create_folder("Summer").unwrap();
    before.create_folder("Empty").unwrap();
    before.file_book(&link(1), "Summer").unwrap();
    before.file_book(&link(2), "Summer").unwrap();
    let backup = folder.read(&folder.back_up(&before).unwrap()).unwrap();
    let mut lib = Library::default();
    let review = backup.review(&lib, &RecordType::ALL).unwrap();
    backup
        .merge(&mut lib, &RecordType::ALL, &review, Resolution::KeepLocal)
        .unwrap();
    assert_eq!(lib.own_folders, before.own_folders);
    assert_eq!(lib.bookmarks, before.bookmarks);
    assert_eq!(in_folder(&lib, "Summer"), [link(2), link(1)]);

    let mut mine = kept(&[1, 2, 3]);
    mine.create_folder("Mine").unwrap();
    mine.file_book(&link(3), "Mine").unwrap();
    let plain = folder
        .read(&folder.back_up(&kept(&[1, 2, 3])).unwrap())
        .unwrap();
    let review = plain.review(&mine, &RecordType::ALL).unwrap();
    plain
        .merge(
            &mut mine,
            &RecordType::ALL,
            &review,
            Resolution::UseIncoming,
        )
        .unwrap();
    assert_eq!(in_folder(&mine, "Mine"), [link(3)]);
}
