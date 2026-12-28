use koma_domain::maintenance::{FrameLimit, Journal, Level, Notice, Preferences, Release};
use std::{fs, time::Duration};

#[test]
fn old_preferences_are_quiet_and_choices_survive_restart() {
    let mut p: Preferences = serde_json::from_str("{}").unwrap();
    assert!(!p.automatic && !p.utc);
    assert_eq!(p.logging, Level::Off);
    assert_eq!(p.frames.interval(), None);
    p.automatic = true;
    p.utc = true;
    p.frames = FrameLimit::Fps30;
    p.logging = Level::Detailed;
    let saved = serde_json::to_vec(&p).unwrap();
    let restored: Preferences = serde_json::from_slice(&saved).unwrap();
    assert_eq!(restored, p);
    assert_eq!(
        restored.frames.interval(),
        Some(Duration::from_secs_f64(1. / 30.))
    );
    assert_eq!(restored.timestamp(1704067200), "2024-01-01 00:00:00 UTC");
    assert_eq!(restored.timestamp(i64::MAX), "Unknown time");
    assert!(FrameLimit::Fps60.supported(Some(60)));
    assert!(!FrameLimit::Fps60.supported(Some(59)));
    assert!(!FrameLimit::Fps120.supported(None));
    assert!(FrameLimit::Display.supported(None));
}

#[test]
fn logging_filters_events_before_storage_and_clearing_leaves_other_files_alone() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let unrelated = root.join("other.log");
    fs::write(&unrelated, "private").unwrap();
    let empty = Journal::record(root, Level::Off, Notice::SaveFailed, 1).unwrap();
    assert_eq!(empty.bytes, 0);
    assert!(
        Journal::record(root, Level::Errors, Notice::Started, 2)
            .unwrap()
            .entries
            .is_empty()
    );
    Journal::record(root, Level::Errors, Notice::SaveFailed, 3).unwrap();
    let snapshot = Journal::record(root, Level::Detailed, Notice::Started, 4).unwrap();
    assert_eq!(
        snapshot.entries,
        [(3, Notice::SaveFailed), (4, Notice::Started)]
    );
    assert_eq!(Journal::load(root).unwrap().bytes, snapshot.bytes);
    assert!(snapshot.bytes > 0);
    for n in 5..=135 {
        Journal::record(root, Level::Detailed, Notice::Checked, n).unwrap();
    }
    let recent = Journal::load(root).unwrap();
    assert_eq!(recent.entries.len(), 128);
    assert_eq!(recent.entries.last(), Some(&(135, Notice::Checked)));
    for _ in 0..2 {
        assert_eq!(Journal::clear(root).unwrap().bytes, 0);
        assert!(Journal::load(root).unwrap().entries.is_empty());
    }
    assert_eq!(fs::read_to_string(unrelated).unwrap(), "private");
}

#[test]
fn corrupt_logs_never_surface_arbitrary_content_or_block_clearing() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    Journal::record(root, Level::Detailed, Notice::Started, 1).unwrap();
    let path = fs::read_dir(root).unwrap().next().unwrap().unwrap().path();
    fs::write(path, br#"[[1,"private-value"]]"#).unwrap();
    let err = Journal::load(root).unwrap_err();
    assert!(!err.to_string().contains("private-value"));
    Journal::clear(root).unwrap();
    assert_eq!(Journal::load(root).unwrap().bytes, 0);
}

#[test]
fn latest_release_uses_stable_semver_not_lexical_order_or_remote_messages() {
    for (tag, newer) in [
        ("v0.10.0", true),
        ("0.9.1", false),
        ("v0.9.0", false),
        ("0.9.1+win", false),
    ] {
        let data = format!(
            r#"{{"tag_name":"{tag}","draft":false,"prerelease":false,"body":"private-value"}}"#
        );
        let result = Release::compare("0.9.1", data.as_bytes()).unwrap();
        assert_eq!(result.newer, newer);
        assert_eq!(result.version, tag.trim_start_matches('v'));
    }
    for data in [
        "{}",
        "not json",
        r#"{"tag_name":"v1.0.0","draft":true,"prerelease":false}"#,
        r#"{"tag_name":"v1.0.0-beta","draft":false,"prerelease":false}"#,
        r#"{"tag_name":"v1.0.0","draft":false,"prerelease":true}"#,
        r#"{"tag_name":"private-value","draft":false,"prerelease":false}"#,
    ] {
        assert!(Release::compare("0.9.1", data.as_bytes()).is_none());
    }
}

#[test]
fn gallery_limit_is_inclusive_and_never_overrides_reduced_motion() {
    let mut prefs: Preferences = serde_json::from_str("{}").unwrap();
    assert!(prefs.animate_gallery(true, 10_000));
    prefs.gallery_limit = Some(50);
    let prefs: Preferences = serde_json::from_slice(&serde_json::to_vec(&prefs).unwrap()).unwrap();
    assert!(prefs.animate_gallery(true, 50));
    assert!(!prefs.animate_gallery(true, 51));
    assert!(!prefs.animate_gallery(false, 1));
}

#[test]
fn provider_dates_use_the_same_instant_without_changing_unrecognized_text() {
    let utc = Preferences {
        utc: true,
        ..Default::default()
    };
    let local = Preferences::default();
    for date in [
        "Mon, 01 Jan 2024 00:00:00 GMT",
        "2024-01-01 00:00",
        "2024-01-01T02:00:00+02:00",
    ] {
        assert_eq!(utc.provider_time(date), "2024-01-01 00:00:00 UTC");
        assert_eq!(local.provider_time(date), local.timestamp(1704067200));
    }
    assert_eq!(
        utc.provider_time("Posted on 1 January 2024, 00:00 · Edited 02 January 2024, 03:04"),
        "Posted on 2024-01-01 00:00:00 UTC · Edited 2024-01-02 03:04:00 UTC"
    );
    for label in [
        "",
        "Posted on 1 May",
        "2024-02-30 00:00",
        "2024-01-01",
        "not a date",
        "2024-01-01 00:00 PST",
    ] {
        assert_eq!(utc.provider_time(label), label);
    }
}
