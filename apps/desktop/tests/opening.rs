#![cfg(any(windows, target_os = "macos"))]

use koma_desktop::{profile::Profile, start};
use koma_domain::{CardTags, Library, Site, TransferState};
use serde_json::{Value, json};
use std::{fs, path::Path};

const COPY: &str = "library-before-0.4.json";

fn path(folder: &Path, name: &str) -> String {
    folder.join(name).to_str().unwrap().to_owned()
}

fn gallery(site: &str, url: &str, title: &str, pages: usize) -> Value {
    json!({
        "site": site, "url": url, "title": title, "cover": "", "pages": pages,
        "tags": [{"kind": "artist", "name": "mio"}]
    })
}

fn koma_0_3(downloads: &Path) -> Value {
    let rain = "https://e-hentai.org/g/11/aaaaaaaaaa/";
    let dawn = "https://exhentai.org/g/12/bbbbbbbbbb/";
    let sea = "https://nhentai.net/g/13/";
    let archive = path(downloads, "e-hentai.org-14-site.original.zip");
    let own = path(downloads, "My scans");
    json!({
        "schema": 1,
        "dark": true,
        "manual_theme": true,
        "show_tags": false,
        "forum_links": "Eh",
        "layout": "Flat",
        "startup": 5,
        "directory": downloads.to_str().unwrap(),
        "scan_roots": [downloads.to_str().unwrap()],
        "entries": [
            gallery("Eh", rain, "Rain", 40),
            gallery("Ex", dawn, "Dawn", 20),
            gallery("Nh", sea, "Sea", 30),
            gallery("Local", &archive, "Harbor", 9),
            gallery("Local", &own, "My scans", 12)
        ],
        "favorites": [rain, sea, archive],
        "later": [dawn],
        "history": [archive, rain, own],
        "progress": {rain: 31, archive.as_str(): 6, own.as_str(): 3},
        "searches": [{"text": "rain", "chips": [], "source": "Eh"}],
        "transfers": [{
            "gallery": gallery("Eh", "https://e-hentai.org/g/15/cccccccccc/", "Snow", 50),
            "folder": downloads.to_str().unwrap(),
            "state": "Completed", "done": 50, "png": false, "group": "Winter",
            "priority": false, "ticket": 4, "recovering": false
        }],
        "transfer_options": {
            "groups": ["Winter"],
            "archives": [{
                "source": gallery("Eh", "https://e-hentai.org/g/14/dddddddddd/", "Harbor", 9),
                "book": gallery("Local", &archive, "Harbor", 9),
                "group": "Winter"
            }]
        }
    })
}

fn open(file: &Path, folder: &Path) -> Library {
    let mut lib = Profile::load(file).unwrap();
    let moved = start::adopt(start::downloaded(&lib), folder);
    if !moved.is_empty() {
        lib.rename_files(&moved);
    }
    lib
}

fn names(folder: &Path) -> Vec<String> {
    let mut names: Vec<_> = fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

#[test]
fn a_koma_0_3_profile_opens_complete_and_a_second_start_changes_nothing() {
    let home = tempfile::tempdir().unwrap();
    let file = home.path().join("library.json");
    let downloads = home.path().join("Downloads");
    fs::create_dir_all(downloads.join("My scans")).unwrap();
    for name in ["e-hentai.org-14-site.original.zip", "e-hentai.org-15.zip"] {
        fs::write(downloads.join(name), name).unwrap();
    }
    let old = koma_0_3(&downloads).to_string();
    fs::write(&file, &old).unwrap();

    let lib = open(&file, &downloads);
    let rain = "https://exhentai.org/g/11/aaaaaaaaaa/".to_owned();
    let dawn = "https://exhentai.org/g/12/bbbbbbbbbb/".to_owned();
    let sea = "https://nhentai.net/g/13/".to_owned();
    let archive = path(&downloads, "exhentai.org-14-site.original.zip");
    let own = path(&downloads, "My scans");
    let titles: Vec<_> = lib.entries.iter().map(|book| book.title.as_str()).collect();
    assert_eq!(titles, ["Rain", "Dawn", "Sea", "Harbor", "My scans"]);
    assert_eq!(lib.entries[0].site, Site::Ex);
    assert_eq!(lib.favorites, [rain.clone(), sea, archive.clone()]);
    assert_eq!(lib.later, [dawn]);
    assert_eq!(lib.history, [archive.clone(), rain.clone(), own.clone()]);
    assert_eq!(lib.progress[&rain], 31);
    assert_eq!(lib.progress[&archive], 6);
    assert_eq!(lib.progress[&own], 3);
    assert_eq!(lib.searches[0].source, Some(Site::Ex));
    assert_eq!(lib.scan_roots, [downloads.to_str().unwrap()]);
    assert_eq!(lib.directory, downloads.to_str().unwrap());
    assert_eq!(lib.startup, 5);
    assert_eq!(lib.card_tags, CardTags::None);
    assert!(lib.dark && lib.manual_theme);
    let job = &lib.transfers[0];
    assert_eq!(job.gallery.url, "https://exhentai.org/g/15/cccccccccc/");
    assert_eq!((&job.state, job.done), (&TransferState::Completed, 50));
    assert_eq!(job.group, "Winter");
    let options = &lib.transfer_options;
    assert_eq!(options.groups, ["Winter"]);
    assert_eq!(options.archives[0].book.url, archive);
    assert_eq!(options.archives[0].source.site, Site::Ex);
    let files = names(&downloads);
    assert_eq!(
        files,
        [
            "My scans",
            "exhentai.org-14-site.original.zip",
            "exhentai.org-15.zip"
        ]
    );

    Profile::save(&file, &lib).unwrap();
    assert_eq!(fs::read_to_string(home.path().join(COPY)).unwrap(), old);
    let first: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    let again = open(&file, &downloads);
    assert_eq!(serde_json::to_value(&again).unwrap(), first);
    Profile::save(&file, &again).unwrap();
    assert_eq!(names(&downloads), files);
    assert_eq!(names(home.path()), ["Downloads", COPY, "library.json"]);
}

#[test]
fn files_renamed_before_an_interrupted_start_are_found_by_the_next() {
    let home = tempfile::tempdir().unwrap();
    let file = home.path().join("library.json");
    let downloads = home.path().join("Downloads");
    fs::create_dir_all(&downloads).unwrap();
    let new = path(&downloads, "exhentai.org-14-site.original.zip");
    fs::write(&new, "book").unwrap();
    fs::write(&file, koma_0_3(&downloads).to_string()).unwrap();
    let lib = open(&file, &downloads);
    assert_eq!(lib.progress[&new], 6);
    assert!(lib.favorites.contains(&new));
}

#[test]
fn a_missing_download_folder_leaves_every_book_in_the_library() {
    let home = tempfile::tempdir().unwrap();
    let file = home.path().join("library.json");
    let downloads = home.path().join("Unplugged");
    fs::write(&file, koma_0_3(&downloads).to_string()).unwrap();
    let lib = open(&file, &downloads);
    assert_eq!(lib.entries.len(), 5);
    assert_eq!(
        lib.entries[3].url,
        path(&downloads, "e-hentai.org-14-site.original.zip")
    );
    assert!(!downloads.exists());
}

#[test]
fn a_profile_that_cannot_be_moved_stays_as_it_is() {
    let home = tempfile::tempdir().unwrap();
    let file = home.path().join("library.json");
    let mut damaged = koma_0_3(home.path());
    damaged["entries"] = json!("lost");
    let damaged = damaged.to_string();
    fs::write(&file, &damaged).unwrap();
    assert!(Profile::load(&file).is_err());
    assert!(Profile::save(&file, &Library::default()).is_err());
    assert_eq!(fs::read_to_string(&file).unwrap(), damaged);
    assert_eq!(names(home.path()), ["library.json"]);
}

#[test]
fn an_older_kept_copy_is_never_written_over() {
    let home = tempfile::tempdir().unwrap();
    let file = home.path().join("library.json");
    fs::write(home.path().join(COPY), "kept first").unwrap();
    let old = koma_0_3(home.path()).to_string();
    fs::write(&file, &old).unwrap();
    let lib = Profile::load(&file).unwrap();
    Profile::save(&file, &lib).unwrap();
    Profile::save(&file, &lib).unwrap();
    let read = |name: &str| fs::read_to_string(home.path().join(name)).unwrap();
    assert_eq!(read(COPY), "kept first");
    assert_eq!(read("library-before-0.4-2.json"), old);
    assert_eq!(names(home.path()).len(), 3);
}

#[test]
fn a_copy_that_cannot_be_kept_stops_the_save() {
    let home = tempfile::tempdir().unwrap();
    let file = home.path().join("library.json");
    fs::create_dir(home.path().join(COPY)).unwrap();
    let old = koma_0_3(home.path()).to_string();
    fs::write(&file, &old).unwrap();
    let lib = Profile::load(&file).unwrap();
    assert!(Profile::save(&file, &lib).is_err());
    assert_eq!(fs::read_to_string(&file).unwrap(), old);
}
