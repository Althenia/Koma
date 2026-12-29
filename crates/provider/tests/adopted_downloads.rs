use anyhow::Result;
use koma_domain::{Gallery, Library, Site};
use koma_provider::adopt_downloads;
use std::fs;

#[test]
fn e_hentai_downloads_get_exhentai_names_without_replacing_any_file() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let at = |name: &str| dir.path().join(name);
    for name in [
        "e-hentai.org-7.zip",
        "e-hentai.org-7.zip.koma.json",
        "e-hentai.org-7-site.original.zip",
        "e-hentai.org-8.zip",
        "exhentai.org-8.zip",
        "e-hentai.org-notes.zip",
    ] {
        fs::write(at(name), name)?;
    }
    let old = at("e-hentai.org-7-site.original.zip")
        .to_str()
        .unwrap()
        .to_owned();
    let new = at("exhentai.org-7-site.original.zip")
        .to_str()
        .unwrap()
        .to_owned();
    let mut lib = Library::default();
    lib.read(
        &Gallery {
            site: Site::Local,
            url: old.clone(),
            title: "Rain".into(),
            cover: old.clone(),
            pages: 9,
            tags: vec![],
        },
        6,
    );
    lib.favorites.push(old.clone());

    assert_eq!(adopt_downloads(&mut lib, dir.path()), 3);
    assert_eq!(
        fs::read_to_string(at("exhentai.org-7.zip"))?,
        "e-hentai.org-7.zip"
    );
    assert!(at("exhentai.org-7.zip.koma.json").exists());
    assert_eq!(
        fs::read_to_string(at("exhentai.org-8.zip"))?,
        "exhentai.org-8.zip"
    );
    assert!(at("e-hentai.org-8.zip").exists());
    assert!(at("e-hentai.org-notes.zip").exists());
    assert_eq!((&lib.entries[0].url, &lib.entries[0].cover), (&new, &new));
    assert_eq!(lib.progress[&new], 6);
    assert_eq!(lib.favorites, std::slice::from_ref(&new));
    assert_eq!(lib.history, std::slice::from_ref(&new));
    assert!(lib.opened.contains_key(&new) && !lib.opened.contains_key(&old));
    assert_eq!(adopt_downloads(&mut lib, dir.path()), 0);
    Ok(())
}

#[test]
fn a_library_saved_before_the_files_got_their_new_names_follows_them_on_the_next_start()
-> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = |name: &str| dir.path().join(name).to_str().unwrap().to_owned();
    let (old, new) = (path("e-hentai.org-7.zip"), path("exhentai.org-7.zip"));
    let mut lib = Library::default();
    lib.read(
        &Gallery {
            site: Site::Local,
            url: old.clone(),
            title: "Rain".into(),
            cover: old.clone(),
            pages: 9,
            tags: vec![],
        },
        6,
    );
    fs::write(&new, "renamed before Koma quit")?;
    assert_eq!(adopt_downloads(&mut lib, dir.path()), 0);
    assert_eq!((&lib.entries[0].url, &lib.entries[0].cover), (&new, &new));
    assert_eq!(lib.progress[&new], 6);
    assert!(!lib.progress.contains_key(&old));
    Ok(())
}
