use koma_desktop::profile::Profile;
use koma_domain::{Gallery, Layout, Site, Tag};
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
fn legacy_list_setting_migrates_once_and_all_layouts_survive_reopening() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("library.json");
    fs::write(
        &path,
        br#"{"list":true,"dark":true,"progress":{},"rtl":true}"#,
    )
    .unwrap();
    let mut lib = Profile::load(&path).unwrap();
    assert_eq!(lib.layout, Layout::Detailed);
    assert!(lib.dark && lib.rtl);
    lib.keep(&book(1, Site::Nh));
    lib.read(&book(1, Site::Nh), 7);
    for layout in [
        Layout::Gallery,
        Layout::Covers,
        Layout::Waterfall,
        Layout::List,
        Layout::Detailed,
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
    let newer = br#"{"schema":3}"#;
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
