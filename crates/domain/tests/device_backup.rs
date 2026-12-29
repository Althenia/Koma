use koma_domain::*;
use std::fs;

const JOINED: &str = "/books/The Secret: Night";

fn joined() -> Gallery {
    Gallery {
        site: Site::Local,
        url: JOINED.into(),
        title: "The Secret: Night".into(),
        cover: JOINED.into(),
        pages: 12,
        tags: vec![],
    }
}

fn chapters(names: &[&str]) -> LocalBook {
    LocalBook {
        folders: names.iter().map(|name| (*name).to_owned()).collect(),
        left_out: vec!["Chapter 1/credits.png".into()],
    }
}

fn library() -> Library {
    let mut lib = Library::default();
    lib.read(&joined(), 5);
    lib.favorites.push(JOINED.into());
    lib.covers.insert(
        JOINED.into(),
        CoverChoice {
            page: 3,
            part: CoverPart::Left,
        },
    );
    lib.local_books
        .insert(JOINED.into(), chapters(&["Chapter 1", "Chapter 2"]));
    lib.remember_root(
        "/books",
        Looked {
            at: 1000,
            unread: 2,
        },
    );
    lib.picture_limit = 500_000_000;
    lib.imports
        .push(ImportJob::new("Manga".into(), vec![], 0, false));
    lib
}

fn restore(lib: &mut Library, backup: &Snapshot, resolution: Resolution) {
    let review = backup.review(lib, &RecordType::ALL).unwrap();
    backup
        .merge(lib, &RecordType::ALL, &review, resolution)
        .unwrap();
}

#[test]
fn a_backup_on_this_device_brings_local_books_back_as_they_were() {
    let dir = tempfile::tempdir().unwrap();
    let folder = SnapshotFolder::open(dir.path()).unwrap();
    let before = library();
    let code = folder.back_up(&before).unwrap();
    let backup = folder.read(&code).unwrap();
    let mut lib = Library::default();
    restore(&mut lib, &backup, Resolution::KeepLocal);
    assert_eq!(
        serde_json::json!(lib.entries),
        serde_json::json!([joined()])
    );
    assert_eq!(lib.progress[JOINED], 5);
    assert_eq!(lib.favorites, [JOINED]);
    assert_eq!(lib.covers, before.covers);
    assert_eq!(lib.local_books, before.local_books);
    assert_eq!(lib.looked, before.looked);
    assert_eq!(lib.scan_roots, ["/books"]);
    assert_eq!(lib.picture_limit, 500_000_000);
    assert!(lib.imports.is_empty());
}

#[test]
fn what_is_here_already_stays_unless_the_backup_is_chosen() {
    let dir = tempfile::tempdir().unwrap();
    let folder = SnapshotFolder::open(dir.path()).unwrap();
    let backup = folder.read(&folder.back_up(&library()).unwrap()).unwrap();
    let mut lib = library();
    lib.covers.insert(JOINED.into(), CoverChoice::page(7));
    lib.local_books
        .insert(JOINED.into(), chapters(&["Chapter 2"]));
    lib.picture_limit = 900_000_000;
    restore(&mut lib, &backup, Resolution::KeepLocal);
    assert_eq!(lib.covers[JOINED], CoverChoice::page(7));
    assert_eq!(lib.local_books[JOINED], chapters(&["Chapter 2"]));
    assert_eq!(lib.picture_limit, 900_000_000);
    restore(&mut lib, &backup, Resolution::UseIncoming);
    assert_eq!(lib.covers[JOINED].page, 3);
    assert_eq!(lib.picture_limit, 500_000_000);
    assert_eq!(lib.entries.len(), 1);
}

#[test]
fn a_shared_snapshot_never_names_files_of_this_device() {
    let dir = tempfile::tempdir().unwrap();
    let folder = SnapshotFolder::open(dir.path()).unwrap();
    let code = folder.publish(&library(), &RecordType::ALL).unwrap();
    let raw = fs::read_to_string(dir.path().join(format!("{code}.koma.json"))).unwrap();
    assert!(!raw.contains("/books") && !raw.contains("Secret"));
}

#[test]
fn a_backup_that_points_outside_its_book_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let folder = SnapshotFolder::open(dir.path()).unwrap();
    let mut lib = library();
    lib.local_books
        .insert(JOINED.into(), chapters(&["../elsewhere"]));
    assert!(folder.back_up(&lib).is_err());
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
}
