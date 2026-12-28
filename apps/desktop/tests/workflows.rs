use koma_desktop::{
    catalog::{Catalog, SourceState},
    profile::Profile,
};
use koma_domain::{Gallery, Layout, Query, Site, Tag};
use std::fs;

fn book(n: usize, site: Site) -> Gallery {
    Gallery {
        site,
        url: format!("https://{}/g/{n}/", site.host()),
        title: format!("森 {n}"),
        cover: String::new(),
        pages: 9,
        tags: vec![Tag::new("language", "English")],
    }
}

#[test]
fn partial_fulfillment_retry_and_late_pages_keep_source_identity() {
    let mut catalog = Catalog::default();
    let requests = catalog.begin(&Query {
        text: "train".into(),
        ..Default::default()
    });
    assert_eq!(requests.len(), 3);
    let [eh, ex, nh] = requests.try_into().unwrap();
    assert!(catalog.finish(nh, Ok((vec![book(4, Site::Nh)], None))));
    assert!(catalog.finish(ex.clone(), Err("Sign-in required".to_owned())));
    assert_eq!(catalog.state(Site::Ex), Some(&SourceState::SignIn));
    assert!(catalog.finish(eh, Ok((vec![book(1, Site::Eh)], Some("next".into())))));
    assert_eq!(
        catalog.items().iter().map(|g| g.site).collect::<Vec<_>>(),
        [Site::Eh, Site::Nh]
    );
    let retry = catalog.retry(Site::Ex).unwrap();
    assert!(!catalog.finish(ex, Ok((vec![book(999, Site::Ex)], None))));
    assert_eq!(catalog.items().len(), 2);
    catalog.finish(retry, Ok((Vec::new(), None)));
    let more = catalog.more(Site::Eh).unwrap();
    assert_eq!(more.cursor.as_deref(), Some("next"));
    assert!(catalog.more(Site::Eh).is_none());
    catalog.finish(more, Err("Request timed out".into()));
    assert_eq!(catalog.items().len(), 2);
    let next = catalog.retry(Site::Eh).unwrap();
    assert_eq!(next.cursor.as_deref(), Some("next"));
    catalog.finish(next, Ok((vec![book(1, Site::Eh), book(2, Site::Eh)], None)));
    assert_eq!(catalog.items().len(), 3);
    assert!(!catalog.no_hits());
}

#[test]
fn edits_and_reset_retire_requests_and_only_an_answer_can_be_empty() {
    let mut c = Catalog::default();
    let mut query = Query {
        source: Some(Site::Nh),
        text: "ink".into(),
        ..Query::default()
    };
    for mutation in 0..4 {
        let old = c.begin(&query).pop().unwrap();
        match mutation {
            0 => query.text.push('s'),
            1 => query.add(Tag::new("language", "Japanese"), true),
            2 => query.source = Some(Site::Eh),
            _ => query = Query::default(),
        }
        c.edit(&query);
        assert!(!c.finish(old, Ok((vec![book(7, Site::Nh)], None))));
        assert!(c.items().is_empty());
        assert!(!c.no_hits());
    }
    query.source = Some(Site::Eh);
    query.text = "missing".into();
    let request = c.begin(&query).pop().unwrap();
    assert!(!c.no_hits());
    c.finish(request, Ok((vec![], None)));
    assert!(c.no_hits());
}

#[test]
fn legacy_list_setting_migrates_once_and_all_layouts_survive_reopening() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("library.json");
    fs::write(
        &path,
        br#"{"list":true,"dark":true,"progress":{},"rtl":true}"#,
    )
    .unwrap();
    let mut lib = Profile::load(&path).unwrap();
    assert_eq!(lib.layout, Layout::List);
    assert!(lib.dark && lib.rtl);
    lib.keep(&book(1, Site::Nh));
    lib.read(&book(1, Site::Nh), 7);
    for layout in [
        Layout::Gallery,
        Layout::Grid,
        Layout::Waterfall,
        Layout::List,
        Layout::Flat,
    ] {
        lib.layout = layout;
        Profile::save(&path, &lib).unwrap();
        let saved = Profile::load(&path).unwrap();
        assert_eq!(saved.layout, layout);
        assert_eq!(saved.history.len(), 1);
        assert_eq!(saved.progress[&book(1, Site::Nh).url], 7);
        assert!(saved.rtl && saved.dark);
        let json: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert!(json.get("list").is_none());
    }
}

#[test]
fn corrupted_and_future_profiles_are_never_replaced() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("library.json");
    let clean = Profile::load(&path).unwrap();
    assert!(clean.entries.is_empty());
    assert!(!path.exists());
    for text in ["{", r#"{"schema":9000,"entries":[]}"#] {
        fs::write(&path, text).unwrap();
        assert!(Profile::load(&path).is_err());
        assert!(Profile::save(&path, &clean).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), text);
    }
}

#[test]
fn explicit_recovery_retains_the_original_and_never_resets_a_newer_library() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("library.json");
    let invalid = b"{bad payload";
    fs::write(&path, invalid).unwrap();
    let saved = Profile::recover(&path).unwrap();
    assert_eq!(fs::read(&saved).unwrap(), invalid);
    let empty = Profile::load(&path).unwrap();
    Profile::save(&path, &empty).unwrap();
    assert!(Profile::recover(&path).is_err());
    let newer = br#"{"schema":2}"#;
    fs::write(&path, newer).unwrap();
    assert!(Profile::recover(&path).is_err());
    assert_eq!(fs::read(path).unwrap(), newer);
    assert_eq!(fs::read(saved).unwrap(), invalid);
}

#[test]
fn version_output_rejects_ambiguous_arguments_and_preserves_existing_files() {
    let dir = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| {
        std::process::Command::new(env!("CARGO_BIN_EXE_koma-desktop"))
            .current_dir(dir.path())
            .args(args)
            .output()
            .unwrap()
    };
    for args in [
        &["--version-file"][..],
        &["--version-file", "missing/x"],
        &["--version-file", "x", "y"],
    ] {
        assert_eq!(run(args).status.code(), Some(2));
    }
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    let file = dir.path().join("version.txt");
    fs::write(&file, b"keep").unwrap();
    assert_eq!(
        run(&["--version-file", "version.txt"]).status.code(),
        Some(2)
    );
    assert_eq!(fs::read(file).unwrap(), b"keep");
    assert!(run(&["--version-file", "new.txt"]).status.success());
    let expected = format!(
        "Koma {} ({}) {}\n",
        env!("CARGO_PKG_VERSION"),
        env!("KOMA_GIT_SHA"),
        env!("KOMA_TARGET")
    );
    assert_eq!(
        fs::read_to_string(dir.path().join("new.txt")).unwrap(),
        expected
    );
    for arg in ["--version", "-V"] {
        let output = run(&[arg]);
        assert!(output.status.success());
        assert_eq!(output.stdout, expected.as_bytes());
    }
}
