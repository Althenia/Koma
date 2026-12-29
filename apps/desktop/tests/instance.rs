#![cfg(any(windows, target_os = "macos"))]

use koma_desktop::instance::launch;
use std::{
    ffi::OsString,
    fs,
    process::Command,
    sync::{Arc, Barrier},
    thread,
};

const BOOK: &str = "https://nhentai.net/g/123/";

fn second_process(root: &std::path::Path) {
    let result = launch(
        root,
        [OsString::from(
            "--gallery=https://nhentai.net/g/123/?p=4#page",
        )],
    );
    if std::env::current_exe().unwrap().file_name().unwrap() == "other.exe" {
        assert!(result.is_err());
    } else {
        assert!(matches!(result, Ok(None)));
    }
}

#[test]
fn h09_same_user_process_forwards_one_validated_link_but_other_executables_cannot() {
    let working = std::env::current_dir().unwrap();
    if working
        .file_name()
        .is_some_and(|s| s.to_string_lossy().starts_with("koma-h09-"))
    {
        return second_process(&working);
    }
    let tmp = tempfile::Builder::new()
        .prefix("koma-h09-")
        .tempdir()
        .unwrap();
    let root = tmp.path();
    let primary = launch(root, []).unwrap().unwrap();
    let incoming = primary.incoming();
    let executable = std::env::current_exe().unwrap();
    let other = root.join("other.exe");
    fs::copy(&executable, &other).unwrap();
    for file in [&other, &executable] {
        let result = Command::new(file)
            .current_dir(root)
            .args([
                "--exact",
                "h09_same_user_process_forwards_one_validated_link_but_other_executables_cannot",
            ])
            .status()
            .unwrap();
        assert!(result.success());
    }
    assert_eq!(incoming.try_recv(), Ok(Some(BOOK.into())));
    assert!(incoming.is_empty());
    assert!(launch(root, []).unwrap().is_none());
    assert_eq!(incoming.try_recv(), Ok(None));
    assert_eq!(fs::read_dir(root).unwrap().count(), 1);
}

#[test]
fn h09_invalid_arguments_cannot_start_or_inject_a_route() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let rejected = || {
        for args in [
            vec!["--gallery"],
            vec!["--gallery="],
            vec!["--delete"],
            vec![BOOK],
            vec!["-g", BOOK, "-g", BOOK],
            vec!["--gallery", "https://user@nhentai.net/g/3/"],
            vec!["-g", "http://nhentai.net/g/3/"],
            vec!["-g", "https://nhentai.net/g/3/\n--delete"],
            vec!["--gallery=file:///book"],
        ] {
            assert!(launch(root, args.into_iter().map(OsString::from)).is_err());
        }
    };
    rejected();
    let primary = launch(root, ["-g", BOOK].map(OsString::from))
        .unwrap()
        .unwrap();
    let incoming = primary.incoming();
    rejected();
    assert_eq!(incoming.try_recv(), Ok(Some(BOOK.into())));
    assert!(incoming.is_empty());
    assert_eq!(fs::read_dir(root).unwrap().count(), 0);
}

#[test]
fn h09_simultaneous_launches_elect_one_writer_and_release_it_after_shutdown() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("本");
    let start = Arc::new(Barrier::new(6));
    let workers: Vec<_> = (1..=6)
        .map(|id| {
            let start = start.clone();
            let root = root.clone();
            thread::spawn(move || {
                start.wait();
                launch(
                    &root,
                    [
                        OsString::from("--gallery"),
                        format!("https://nhentai.net/g/{id}/").into(),
                    ],
                )
                .unwrap()
            })
        })
        .collect();
    let owners: Vec<_> = workers
        .into_iter()
        .filter_map(|w| w.join().unwrap())
        .collect();
    assert_eq!(owners.len(), 1);
    let messages = owners[0].incoming();
    let mut links = Vec::new();
    while let Ok(link) = messages.try_recv() {
        links.push(link.unwrap());
    }
    links.sort();
    assert_eq!(
        links,
        (1..=6)
            .map(|id| format!("https://nhentai.net/g/{id}/"))
            .collect::<Vec<_>>()
    );
    let separate = launch(tmp.path(), []).unwrap().unwrap();
    assert!(launch(&root.join("."), []).unwrap().is_none());
    assert_eq!(messages.try_recv(), Ok(None));
    assert!(separate.incoming().is_empty());
    drop(owners);
    assert!(messages.is_closed());
    assert!(launch(&root, []).unwrap().is_some());
}

#[test]
fn h09_open_with_koma_translates_only_single_canonical_provider_links() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let scheme = "koma-gallery://nhentai.net/g/123/2/";
    assert_eq!(
        koma_desktop::instance::share_address("https://nhentai.net/g/123/2/?ignored=yes#page")
            .unwrap(),
        scheme
    );
    assert_eq!(
        koma_desktop::instance::open_address(scheme).unwrap(),
        "https://nhentai.net/g/123/2/"
    );
    let primary = launch(root, ["--open-shared", scheme].map(OsString::from))
        .unwrap()
        .unwrap();
    let incoming = primary.incoming();
    assert_eq!(
        incoming.try_recv(),
        Ok(Some("https://nhentai.net/g/123/2/".into()))
    );
    for args in [
        vec!["--open-shared"],
        vec!["--open-shared", BOOK],
        vec!["--open-shared", scheme, BOOK],
        vec!["--open-shared", "koma-gallery://another.example/g/123/"],
        vec![
            "--open-shared",
            "koma-gallery://nhentai.net/g/123/?redirect=other",
        ],
        vec!["--open-shared", "koma-gallery://nhentai.net/../g/123/"],
        vec![
            "--open-shared",
            "koma-gallery://nhentai.net/g/123/\" --version-file data",
        ],
        vec!["--open-shared", "koma-gallery://user@nhentai.net/g/123/"],
        vec!["--open-shared", "koma-gallery://e-hentai.org/home.php"],
        vec![
            "--open-shared",
            "koma-gallery://exhentai.org:123/g/9/abcd123456/",
        ],
    ] {
        assert!(launch(root, args.into_iter().map(OsString::from)).is_err());
    }
    for domain in ["e-hentai.org", "exhentai.org"] {
        let share = format!("koma-gallery://{domain}/g/9/abcd123456/");
        assert!(
            launch(root, ["--open-shared", &share].map(OsString::from))
                .unwrap()
                .is_none()
        );
        assert_eq!(
            incoming.try_recv(),
            Ok(Some("https://exhentai.org/g/9/abcd123456/".into()))
        );
    }
    assert!(incoming.is_empty());
    assert_eq!(fs::read_dir(root).unwrap().count(), 0);
}
