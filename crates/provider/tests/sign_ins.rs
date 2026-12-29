#![cfg(target_os = "macos")]

use koma_provider::vault::{Fault, SignIns, read, replace};
use std::{
    fs::{self, Permissions},
    os::unix::fs::PermissionsExt,
};

const SITE: &str = "site exhentai.org";
const PROXY: &str = "proxy proxy.example.com:8443";

fn kept(store: &SignIns, name: &str) -> Option<String> {
    store.get(name).unwrap().map(|secret| secret.to_string())
}

#[test]
fn each_sign_in_is_kept_and_removed_on_its_own() {
    let folder = tempfile::tempdir().unwrap();
    let store = SignIns::at(&folder.path().join("Koma"));
    assert_eq!(kept(&store, SITE), None);
    store.set(SITE, None).unwrap();
    assert!(!folder.path().join("Koma").exists());

    store.set(SITE, Some("first")).unwrap();
    store.set(PROXY, Some("name:pass")).unwrap();
    store.set(SITE, Some("second")).unwrap();
    let reopened = SignIns::at(&folder.path().join("Koma"));
    assert_eq!(kept(&reopened, SITE).as_deref(), Some("second"));
    assert_eq!(kept(&reopened, PROXY).as_deref(), Some("name:pass"));

    reopened.set(SITE, None).unwrap();
    assert_eq!(kept(&store, SITE), None);
    assert_eq!(kept(&store, PROXY).as_deref(), Some("name:pass"));
    store.set(PROXY, None).unwrap();
    assert!(!folder.path().join("Koma/sign-ins.json").exists());
}

#[test]
fn only_the_user_can_read_the_file_even_when_it_was_open_before() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("sign-ins.json");
    let store = SignIns::at(folder.path());
    fs::write(&path, "{}").unwrap();
    fs::set_permissions(&path, Permissions::from_mode(0o644)).unwrap();
    store.set(SITE, Some("secret")).unwrap();
    assert_eq!(
        fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    let names: Vec<_> = fs::read_dir(folder.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(names, ["sign-ins.json"]);
}

#[test]
fn a_damaged_file_is_named_as_damaged_and_the_next_sign_in_replaces_it() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("sign-ins.json");
    let store = SignIns::at(folder.path());
    for damage in [
        "",
        "{\"site exhentai.org\":",
        "[]",
        "{\"site exhentai.org\":7}",
    ] {
        fs::write(&path, damage).unwrap();
        assert_eq!(store.get(SITE).unwrap_err(), Fault::Damaged, "{damage}");
        assert_eq!(fs::read_to_string(&path).unwrap(), damage);
        store.set(SITE, Some("again")).unwrap();
        assert_eq!(kept(&store, SITE).as_deref(), Some("again"));
    }
    fs::write(&path, "damaged").unwrap();
    store.set(SITE, None).unwrap();
    assert_eq!(kept(&store, SITE), None);
}

#[test]
fn a_file_macos_will_not_open_is_reported_and_left_alone() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("sign-ins.json");
    let store = SignIns::at(folder.path());
    store.set(SITE, Some("secret")).unwrap();
    fs::set_permissions(&path, Permissions::from_mode(0o000)).unwrap();
    assert_eq!(store.get(SITE).unwrap_err(), Fault::Unavailable);
    assert_eq!(
        store.set(PROXY, Some("name:pass")).unwrap_err(),
        Fault::Unavailable
    );
    fs::set_permissions(&path, Permissions::from_mode(0o600)).unwrap();
    assert_eq!(kept(&store, SITE).as_deref(), Some("secret"));
    assert_eq!(kept(&store, PROXY), None);
}

#[test]
fn the_app_lock_is_a_file_of_its_own() {
    let folder = tempfile::tempdir().unwrap();
    let lock = folder.path().join("app-lock.json");
    assert!(read(&lock).unwrap().is_none());
    replace(&lock, Some(b"lock")).unwrap();
    fs::write(folder.path().join("sign-ins.json"), "damaged").unwrap();
    assert_eq!(read(&lock).unwrap().unwrap().as_slice(), b"lock");
    assert_eq!(
        fs::metadata(&lock).unwrap().permissions().mode() & 0o777,
        0o600
    );
    replace(&lock, None).unwrap();
    replace(&lock, None).unwrap();
    assert!(read(&lock).unwrap().is_none());
}
