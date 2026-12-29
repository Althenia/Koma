#![cfg(any(windows, target_os = "macos"))]

use koma_desktop::{stand_in::sites, update::GitHub};
use std::ffi::OsString;

fn given(arguments: &[&str]) -> Vec<OsString> {
    arguments.iter().map(OsString::from).collect()
}

#[test]
fn without_stand_in_sites_koma_asks_the_real_ones() {
    for arguments in [vec![], given(&["-g", "https://nhentai.net/g/1/"])] {
        assert_eq!(sites(arguments.clone()), Ok((None, arguments)));
    }
}

#[cfg(debug_assertions)]
#[test]
fn a_debug_build_takes_sites_on_this_computer() {
    for host in ["127.0.0.1", "localhost"] {
        let (address, rest) = sites(given(&[
            "--sites",
            &format!("http://{host}:8080/"),
            "--update-failed",
        ]))
        .unwrap();
        assert_eq!(address, Some(format!("http://{host}:8080")));
        assert_eq!(rest, given(&["--update-failed"]));
    }
}

#[cfg(debug_assertions)]
#[test]
fn sites_and_releases_work_together_in_either_order() {
    let (one, two) = (
        ["--sites", "http://127.0.0.1:8080"],
        ["--releases", "http://127.0.0.1:9090"],
    );
    for arguments in [[one, two], [two, one]] {
        let (address, rest) = sites(given(&arguments.concat())).unwrap();
        assert_eq!(address.as_deref(), Some("http://127.0.0.1:8080"));
        let (github, rest) = GitHub::chosen(rest).unwrap();
        assert_eq!(github, GitHub::at("http://127.0.0.1:9090"));
        assert_eq!(rest, given(&[]));
    }
}

#[cfg(debug_assertions)]
#[test]
fn a_debug_build_refuses_foreign_sites() {
    for url in [
        "https://exhentai.org",
        "https://127.0.0.1:8080",
        "http://example.com:8080",
        "http://127.0.0.1.example.com",
        "http://127.0.0.1@example.com",
        "http://localhost:80@example.com/",
        "http://192.168.1.2:8080",
        "http://localhost:",
        "",
    ] {
        let error = sites(given(&["--sites", url])).unwrap_err();
        assert!(error.contains("127.0.0.1 or localhost"), "{url}: {error}");
    }
    assert!(sites(given(&["--sites"])).is_err());
    assert!(sites(given(&["--sites", "--releases", "http://127.0.0.1:9090"])).is_err());
}

#[cfg(not(debug_assertions))]
#[test]
fn a_release_build_does_not_know_the_sites_flag() {
    let arguments = given(&["--sites", "http://127.0.0.1:8080"]);
    let (address, rest) = sites(arguments.clone()).unwrap();
    assert_eq!(address, None);
    assert_eq!(rest, arguments);
    let folder = tempfile::tempdir().unwrap();
    let error = koma_desktop::instance::launch(folder.path(), rest)
        .err()
        .expect("an unknown flag");
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
    assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 0);
}
