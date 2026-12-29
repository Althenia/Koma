use koma_domain::*;
use serde_json::{Value, json};
use std::fs;

fn book() -> Gallery {
    Gallery {
        site: Site::Nh,
        url: "https://nhentai.net/g/12/".into(),
        title: "Rain A".into(),
        pages: 5,
        cover: "https://t1.nhentai.net/galleries/2/thumb.webp".into(),
        tags: vec![Tag::new("artist", "Blue"), Tag::new("uploader", "Studio")],
    }
}

fn clause(field: BlockField, pattern: BlockPattern, value: &str) -> BlockCondition {
    BlockCondition {
        field,
        pattern,
        value: value.to_owned(),
    }
}

fn rule(conditions: Vec<BlockCondition>) -> BlockRule {
    BlockRule::try_from(conditions).unwrap()
}

fn profile() -> Library {
    let mut lib = Library::default();
    lib.read(&book(), 4);
    let q = Query {
        text: "evening".into(),
        ..Default::default()
    };
    lib.searches.push(q);
    lib.record_query(&Query {
        text: "dawn".into(),
        ..Default::default()
    });
    lib.blocking.rules.push(rule(vec![clause(
        BlockField::Title,
        BlockPattern::Regex,
        "^Rain [AB]$",
    )]));
    lib
}

#[test]
fn gallery_groups_match_all_conditions_and_any_group_after_reopening() {
    use BlockPattern::*;
    let mut lib = Library::default();
    lib.blocking.rules.push(rule(vec![
        clause(BlockField::Title, Regex, "^Rain [AB]$"),
        clause(BlockField::Tag, Equal, "artist:blue"),
        clause(BlockField::Tag, Excludes, "group:red"),
    ]));
    let mut g = book();
    assert!(lib.blocking.gallery(&g));
    g.tags.push(Tag::new("group", "red"));
    assert!(!lib.blocking.gallery(&g));
    g.tags[0] = Tag::new("group", "blue");
    g.tags.pop();
    assert!(!lib.blocking.gallery(&g));
    lib.blocking
        .rules
        .push(rule(vec![clause(BlockField::Uploader, Contains, "STUD")]));
    lib.read(&g, 2);
    let mut restored: Library = serde_json::from_slice(&serde_json::to_vec(&lib).unwrap()).unwrap();
    assert!(
        restored
            .filtered(LibraryView::History, &Query::default(), SortOrder::Recent)
            .is_empty()
    );
    restored.blocking.rules.clear();
    assert_eq!(restored.history.as_slice(), std::slice::from_ref(&g.url));
    assert_eq!(restored.progress[&g.url], 2);
    for key in ["12", g.url.as_str()] {
        restored.blocking.rules = vec![rule(vec![clause(BlockField::Gallery, Equal, key)])];
        assert!(restored.blocking.gallery(&g));
    }
}

#[test]
fn comment_group_is_separate_and_scores_include_exact_cutoff() {
    use BlockPattern::*;
    let mut block = Blocking::default();
    block.rules.push(rule(vec![
        clause(BlockField::User, Equal, "Writer"),
        clause(BlockField::Comment, Regex, "^Rain"),
        clause(BlockField::Score, AtMost, "10"),
    ]));
    assert!(!block.gallery(&book()));
    for score in [9, 10, 11] {
        assert_eq!(block.comment("writer", "Rain A", score), score <= 10);
    }
    assert!(!block.comment("writer", "Clear", 9));
    assert!(!block.comment("other", "Rain A", 9));
    block
        .rules
        .push(rule(vec![clause(BlockField::UserId, Equal, "45")]));
    assert!(block.comment_by(Some(45), "other", "Clear", 11));
    assert!(!block.comment_by(Some(6249738), "listed", "Clear", 11));
    block.built_in = true;
    assert!(block.comment_by(Some(6249738), "listed", "Clear", 11));
    assert!(!block.comment_on(Site::Nh, Some(6249738), "writer", "Rain A", None));
    assert!(!block.comment_by(Some(46), "other", "Clear", 11));
}

#[test]
fn invalid_criteria_cannot_become_persistent_rules() {
    use BlockPattern::*;
    for group in [
        vec![],
        vec![clause(BlockField::User, Contains, " ")],
        vec![clause(BlockField::Score, AtMost, "1.5")],
        vec![clause(BlockField::Title, Regex, "[")],
        vec![clause(BlockField::Tag, Equal, "blue")],
        vec![
            clause(BlockField::Title, Contains, "a"),
            clause(BlockField::Comment, Contains, "b"),
        ],
    ] {
        assert!(BlockRule::try_from(group).is_err());
    }
}

#[test]
fn selected_types_round_trip_without_other_records_or_device_data() {
    let mut lib = profile();
    lib.sync_folder = "private-folder".into();
    lib.directory = "private-folder".into();
    lib.entries[0].cover.push_str("?token=fixture-marker");
    lib.entries[0]
        .tags
        .push(Tag::new("local", "fixture-marker"));
    let mut local = book();
    local.site = Site::Local;
    local.url = "private-folder".into();
    local.cover = local.url.clone();
    lib.read(&local, 1);
    let saved = lib.entries[0].url.clone();
    lib.favorites = vec![saved];
    assert!(Snapshot::export(&lib, &[]).is_err());
    for (t, key) in RecordType::ALL.into_iter().zip([
        "books",
        "positions",
        "favorites",
        "searches",
        "rules",
        "search_history",
        "gallery_history",
    ]) {
        let bytes = Snapshot::export(&lib, &[t]).unwrap();
        let raw = std::str::from_utf8(&bytes).unwrap();
        assert!(!raw.contains("private-folder") && !raw.contains("fixture-marker"));
        let doc: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(doc.as_object().unwrap().len(), 2);
        assert_eq!(doc["version"], 1);
        assert!(doc.get(key).is_some());
        assert_eq!(Snapshot::decode(&bytes).unwrap().count(t), Some(1));
    }
    lib.searches[0].text = "Authorization: Bearer placeholder".into();
    assert!(Snapshot::export(&lib, &RecordType::ALL).is_err());
    assert!(Snapshot::export(&lib, &[RecordType::Positions]).is_ok());
}

#[test]
fn corrupt_future_oversized_and_non_provider_snapshots_are_rejected() {
    assert!(Snapshot::decode(b"{").is_err());
    assert!(Snapshot::decode(&vec![b' '; SNAPSHOT_LIMIT + 1]).is_err());
    for invalid in [
        json!({"version":2,"positions":[]}),
        json!({"version":1,"positions":[],"accounts":[]}),
        json!({"version":1,"positions":[[book(),0]]}),
        json!({"version":1,"positions":[[book(),6]]}),
    ] {
        assert!(Snapshot::decode(&serde_json::to_vec(&invalid).unwrap()).is_err());
    }
    let mut g = book();
    g.url = "https://other.invalid/g/12/".into();
    let forged = json!({"version":1,"gallery_history":[g]});
    assert!(Snapshot::decode(&serde_json::to_vec(&forged).unwrap()).is_err());
}

#[test]
fn reviewed_merge_is_selective_replayable_and_never_overwrites_newer_unreviewed_progress() {
    let mut source = profile();
    source.blocking.built_in = true;
    let all = RecordType::ALL;
    let backup = Snapshot::decode(&Snapshot::export(&source, &all).unwrap()).unwrap();
    let g = book();
    let mut lib = Library::default();
    lib.read(&g, 2);
    lib.favorites.push(g.url.clone());
    let before = serde_json::to_value(&lib).unwrap();
    let review = backup.review(&lib, &all).unwrap();
    assert_eq!(review.positions.len(), 1);
    assert_eq!(
        (review.positions[0].local, review.positions[0].incoming),
        (2, 4)
    );
    assert_eq!(review.built_in, Some(true));
    assert_eq!(before, serde_json::to_value(&lib).unwrap());
    lib.read(&g, 3);
    assert!(
        backup
            .merge(&mut lib, &all, &review, Resolution::UseIncoming)
            .is_err()
    );
    assert!(lib.searches.is_empty());
    let selected = [RecordType::Positions];
    let review = backup.review(&lib, &selected).unwrap();
    backup
        .merge(&mut lib, &selected, &review, Resolution::KeepLocal)
        .unwrap();
    assert_eq!(lib.progress[&g.url], 3);
    assert!(lib.search_history.is_empty());
    for _ in 0..2 {
        let review = backup.review(&lib, &all).unwrap();
        backup
            .merge(&mut lib, &all, &review, Resolution::UseIncoming)
            .unwrap();
    }
    assert_eq!(lib.progress[&g.url], 4);
    assert_eq!(lib.history.as_slice(), std::slice::from_ref(&g.url));
    assert_eq!(lib.favorites, [g.url]);
    assert_eq!(lib.searches, source.searches);
    assert_eq!(lib.search_history, source.search_history);
    assert_eq!(lib.blocking, source.blocking);
    assert_eq!(lib.entries.len(), 1);
}

#[test]
fn folder_codes_are_scoped_to_complete_snapshots_and_delete_only_the_reviewed_file() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("isolated");
    assert!(SnapshotFolder::open(&path).is_err());
    fs::create_dir(&path).unwrap();
    let folder = SnapshotFolder::open(&path).unwrap();
    fs::write(path.join("unrelated.json"), b"unchanged").unwrap();
    assert!(folder.list().unwrap().is_empty());
    let first = folder.publish(&profile(), &RecordType::ALL).unwrap();
    let second = folder.publish(&profile(), &[RecordType::Rules]).unwrap();
    assert_ne!(first, second);
    assert_eq!(folder.list().unwrap().len(), 2);
    assert!(folder.read("../unrelated.json").is_err());
    let backup = folder.read(&first).unwrap();
    let mut restored = Library::default();
    let review = backup.review(&restored, &RecordType::ALL).unwrap();
    backup
        .merge(
            &mut restored,
            &RecordType::ALL,
            &review,
            Resolution::UseIncoming,
        )
        .unwrap();
    assert_eq!(restored.progress[&book().url], 4);
    assert!(
        folder
            .delete(&first, &folder.read(&second).unwrap())
            .is_err()
    );
    folder.delete(&first, &backup).unwrap();
    assert!(folder.read(&first).is_err());
    assert_eq!(folder.list().unwrap(), [second]);
    assert_eq!(fs::read(path.join("unrelated.json")).unwrap(), b"unchanged");
    fs::remove_dir_all(path).unwrap();
    assert!(folder.list().is_err());
    assert!(folder.publish(&profile(), &RecordType::ALL).is_err());
}

#[test]
fn full_search_history_requires_review_again_if_another_search_reorders_it() {
    let search = |n: usize| Query {
        text: format!("search {n}"),
        ..Default::default()
    };
    let types = [RecordType::SearchHistory];
    let mut lib = Library::default();
    for n in 1..=50 {
        lib.record_query(&search(n));
    }
    let backup = Snapshot::decode(&Snapshot::export(&profile(), &types).unwrap()).unwrap();
    let review = backup.review(&lib, &types).unwrap();
    assert_eq!(review.history_overflow, 1);
    backup
        .merge(&mut lib, &types, &review, Resolution::KeepLocal)
        .unwrap();
    assert_eq!(lib.search_history.last(), Some(&search(1)));
    lib.record_query(&search(1));
    assert!(
        backup
            .merge(&mut lib, &types, &review, Resolution::UseIncoming)
            .is_err()
    );
    let review = backup.review(&lib, &types).unwrap();
    backup
        .merge(&mut lib, &types, &review, Resolution::UseIncoming)
        .unwrap();
    assert_eq!(lib.search_history.len(), 50);
    assert_eq!(lib.search_history[0].text, "dawn");
    assert_eq!(lib.search_history[1], search(1));
    assert!(!lib.search_history.contains(&search(2)));
}

#[test]
fn h20_rules_toggle_independently_and_legacy_groups_start_enabled() {
    let mut lib = profile();
    lib.blocking = serde_json::from_value(json!({
        "built_in": true,
        "rules": [
            [{"field":"Title","pattern":"Contains","value":"Rain"},
             {"field":"Tag","pattern":"Equal","value":"artist:blue"}],
            [{"field":"Uploader","pattern":"Equal","value":"Studio"}],
            [{"field":"Comment","pattern":"Contains","value":"Rain"}]
        ]
    }))
    .unwrap();
    let mut other = book();
    other.tags.remove(0);
    lib.blocking.rules[1].enabled = false;
    assert!(!lib.blocking.gallery(&other));
    assert!(lib.blocking.gallery(&book()));
    assert!(lib.blocking.comment("Guest", "Rain", 0));
    lib.blocking.rules[0].enabled = false;
    lib.blocking.rules[2].enabled = false;
    let mut reopened: Library = serde_json::from_slice(&serde_json::to_vec(&lib).unwrap()).unwrap();
    assert!(!reopened.blocking.comment("Guest", "Rain", 0));
    assert!(
        reopened
            .blocking
            .comment_by(Some(6249738), "Guest", "Rain", 0)
    );
    assert_eq!(
        reopened.filtered(LibraryView::History, &Query::default(), SortOrder::Recent)[0].url,
        book().url
    );
    assert_eq!(reopened.progress[&book().url], 4);
    reopened.blocking.rules[0].enabled = true;
    assert!(reopened.blocking.gallery(&book()));
    assert!(!reopened.blocking.gallery(&other));
}

#[test]
fn h21_conflicts_keep_a_selective_recovery_copy_and_reject_stale_reviews() {
    let dir = tempfile::tempdir().unwrap();
    let folder = SnapshotFolder::open(dir.path()).unwrap();
    let mut source = profile();
    source.blocking.rules[0].enabled = false;
    source
        .store_quick(
            None,
            QuickSearch {
                name: "Evening".into(),
                tab: true,
                ..Default::default()
            },
        )
        .unwrap();
    let mut local = profile();
    local
        .store_quick(
            None,
            QuickSearch {
                name: "Evening".into(),
                ..Default::default()
            },
        )
        .unwrap();
    local.read(&book(), 1);
    let incoming = Snapshot::decode(&Snapshot::export(&source, &RecordType::ALL).unwrap()).unwrap();
    let selected = [
        RecordType::Rules,
        RecordType::Searches,
        RecordType::Positions,
    ];
    let review = incoming.review(&local, &selected).unwrap();
    assert_eq!(review.rule_changes.len(), 1);
    assert_eq!(review.search_changes.len(), 1);
    incoming
        .merge(&mut local, &selected, &review, Resolution::KeepLocal)
        .unwrap();
    assert!(local.blocking.gallery(&book()));
    assert!(!local.quick_searches[0].tab);
    let saved = folder.preserve_conflicts(&local, &review).unwrap();
    let original = folder.read(&saved).unwrap();
    assert_eq!(original.count(RecordType::SearchHistory), None);
    assert_eq!(original.count(RecordType::GalleryHistory), None);
    assert_eq!(original.count(RecordType::Searches), Some(2));
    local.quick_searches[0].name = "Changed".into();
    assert!(
        incoming
            .merge(&mut local, &selected, &review, Resolution::UseIncoming)
            .is_err()
    );
    assert_eq!(local.progress[&book().url], 1);
    local.quick_searches[0].name = "Evening".into();
    incoming
        .merge(&mut local, &selected, &review, Resolution::UseIncoming)
        .unwrap();
    assert_eq!(local.progress[&book().url], 4);
    assert!(!local.blocking.gallery(&book()));
    assert_eq!(local.quick_searches, source.quick_searches);
    let undo = original.review(&local, &selected).unwrap();
    original
        .merge(&mut local, &selected, &undo, Resolution::UseIncoming)
        .unwrap();
    assert_eq!(local.progress[&book().url], 1);
    assert!(local.blocking.gallery(&book()));
    assert!(!local.quick_searches[0].tab);
    assert_eq!(local.blocking.rules.len(), 1);
}

#[test]
fn h21_folder_import_saves_only_selected_types_and_rejects_unsafe_data() {
    let synced = tempfile::tempdir().unwrap();
    let local = tempfile::tempdir().unwrap();
    let source = SnapshotFolder::open(synced.path()).unwrap();
    let backup = SnapshotFolder::open(local.path()).unwrap();
    let mut lib = profile();
    lib.quick_searches.push(QuickSearch {
        name: "Rain".into(),
        tab: true,
        ..Default::default()
    });
    let code = source.publish(&lib, &RecordType::ALL).unwrap();
    let file = source.read(&code).unwrap();
    assert!(backup.save_selected(&file, &[]).is_err());
    let saved = backup
        .save_selected(&file, &[RecordType::Searches])
        .unwrap();
    assert_eq!(backup.list().unwrap(), std::slice::from_ref(&saved));
    let partial = backup.read(&saved).unwrap();
    for t in RecordType::ALL {
        assert_eq!(partial.count(t), (t == RecordType::Searches).then_some(2));
    }
    let mut dest = Library::default();
    let types = [RecordType::Searches];
    for _ in 0..2 {
        let review = partial.review(&dest, &types).unwrap();
        partial
            .merge(&mut dest, &types, &review, Resolution::UseIncoming)
            .unwrap();
    }
    assert_eq!(lib.quick_searches, dest.quick_searches);
    assert_eq!(lib.searches, dest.searches);
    assert!(dest.progress.is_empty());
    for text in [
        "session_id=placeholder",
        "proxy-authorization: placeholder",
        "private:only here",
    ] {
        lib.quick_searches[0].query.text = text.into();
        assert!(source.publish(&lib, &types).is_err());
    }
    assert_eq!(source.list().unwrap(), [code]);
    assert!(source.read(&saved).is_err());
}

#[test]
fn h21_a_review_cannot_authorize_removal_of_an_identical_neighbor() {
    let tmp = tempfile::tempdir().unwrap();
    let folder = SnapshotFolder::open(tmp.path()).unwrap();
    let a = folder.publish(&profile(), &RecordType::ALL).unwrap();
    let b = folder.publish(&profile(), &RecordType::ALL).unwrap();
    let reviewed = folder.read(&a).unwrap();
    assert!(folder.delete(&b, &reviewed).is_err());
    assert!(folder.read(&a).is_ok());
    assert!(folder.read(&b).is_ok());
}

#[test]
fn h21_folder_health_distinguishes_local_files_unfinished_and_conflicting_copies() {
    let dir = tempfile::tempdir().unwrap();
    let folder = SnapshotFolder::open(dir.path()).unwrap();
    let code = folder.publish(&profile(), &RecordType::ALL).unwrap();
    let original = folder.read(&code).unwrap();
    let report = folder.inspect().unwrap();
    assert_eq!(report.files[0].code, code);
    assert_eq!(report.files[0].state, SnapshotState::Local);
    assert_eq!(report.provider, SyncHealth::Unknown);
    let pending = "K123456789abcdef0abcdefghijklmnop";
    fs::write(dir.path().join(format!("{pending}.koma.json")), b"").unwrap();
    let other = dir.path().join(format!("{code} (1).koma.json"));
    fs::write(
        &other,
        Snapshot::export(&profile(), &[RecordType::Searches]).unwrap(),
    )
    .unwrap();
    let report = folder.inspect().unwrap();
    assert_eq!(report.files.len(), 2);
    assert!(
        report
            .files
            .iter()
            .any(|f| f.code == code && f.state == SnapshotState::Conflict)
    );
    assert!(
        report
            .files
            .iter()
            .any(|f| f.code == pending && f.state == SnapshotState::Pending)
    );
    assert!(folder.read(pending).is_err());
    assert!(folder.read(&code).is_err());
    assert!(folder.delete(&code, &original).is_err());
    assert!(original.verify_source().is_err());
    assert!(SnapshotFolder::import(&other).is_ok());
    let manual = SnapshotFolder::import(&dir.path().join(format!("{code}.koma.json"))).unwrap();
    assert!(manual.verify_source().is_ok());
    assert!(
        folder
            .publish_selected(&profile(), &RecordType::ALL, Some(&code))
            .is_err()
    );
    assert!(dir.path().join(format!("{code}.koma.json")).is_file());
    assert!(other.is_file());
}

#[test]
fn h21_repeat_publication_reuses_only_an_unchanged_selected_snapshot() {
    let dir = tempfile::tempdir().unwrap();
    let target = tempfile::tempdir().unwrap();
    let backup = SnapshotFolder::open(target.path()).unwrap();
    let folder = SnapshotFolder::open(dir.path()).unwrap();
    let mut lib = profile();
    let selected = [RecordType::Positions];
    let first = folder.publish_selected(&lib, &selected, None).unwrap();
    let review = folder.read(&first).unwrap();
    lib.searches.clear();
    assert_eq!(
        folder
            .publish_selected(&lib, &selected, Some(&first))
            .unwrap(),
        first
    );
    lib.read(&book(), 1);
    let second = folder
        .publish_selected(&lib, &selected, Some(&first))
        .unwrap();
    assert_ne!(first, second);
    fs::copy(
        dir.path().join(format!("{second}.koma.json")),
        dir.path().join(format!("{first}.koma.json")),
    )
    .unwrap();
    assert!(review.verify_source().is_err());
    assert!(backup.save_selected(&review, &selected).is_err());
    assert!(backup.list().unwrap().is_empty());
    assert_eq!(folder.list().unwrap().len(), 2);
}

#[test]
fn h21_device_directories_and_private_note_queries_never_cross_the_folder() {
    let dir = tempfile::tempdir().unwrap();
    let folder = SnapshotFolder::open(dir.path()).unwrap();
    let mut source = profile();
    source.image_directory = "source-images".into();
    source.reader.model_directory = "source-models".into();
    source.discovery.watched = Some((
        Query {
            text: "private-filter".into(),
            ..Default::default()
        },
        Advanced {
            scope: SearchScope::Notes,
            ..Default::default()
        },
    ));
    let code = folder.publish(&source, &RecordType::ALL).unwrap();
    let bytes = fs::read_to_string(dir.path().join(format!("{code}.koma.json"))).unwrap();
    for private in [
        "source-images",
        "source-models",
        "private-filter",
        "model_directory",
        "image_directory",
    ] {
        assert!(!bytes.contains(private));
    }
    let incoming = folder.read(&code).unwrap();
    let mut dest = Library {
        image_directory: "destination-images".into(),
        ..Default::default()
    };
    dest.reader.model_directory = "destination-models".into();
    let review = incoming.review(&dest, &RecordType::ALL).unwrap();
    incoming
        .merge(
            &mut dest,
            &RecordType::ALL,
            &review,
            Resolution::UseIncoming,
        )
        .unwrap();
    assert_eq!(dest.image_directory, "destination-images");
    assert_eq!(dest.reader.model_directory, "destination-models");
    source.quick_searches.push(QuickSearch {
        name: "private-filter".into(),
        filters: Advanced {
            scope: SearchScope::Notes,
            ..Default::default()
        },
        ..Default::default()
    });
    assert!(folder.publish(&source, &[RecordType::Searches]).is_err());
    source.search_history[0].text = "favnote:private-filter".into();
    assert!(
        folder
            .publish(&source, &[RecordType::SearchHistory])
            .is_err()
    );
    source.quick_searches[0].filters = Advanced {
        namespace: "notes".into(),
        ..Default::default()
    };
    assert!(folder.publish(&source, &[RecordType::Searches]).is_err());
    assert_eq!(folder.list().unwrap(), [code]);
}

#[test]
fn h21_download_requires_one_online_placeholder_and_never_touches_other_files() {
    let dir = tempfile::tempdir().unwrap();
    let folder = SnapshotFolder::open(dir.path()).unwrap();
    let local = folder.publish(&profile(), &RecordType::ALL).unwrap();
    let file = dir.path().join(format!("{local}.koma.json"));
    let before = fs::read(&file).unwrap();
    let pending = "Kad23feecdac354ccabcdefghijklmnop";
    let unfinished = dir.path().join(format!("{pending}.koma.json"));
    fs::write(&unfinished, []).unwrap();
    for code in [
        "../unrelated",
        "K123456789abcdef0abcdefghijklmnop",
        local.as_str(),
        pending,
    ] {
        assert!(folder.download(code).is_err());
    }
    let report = folder.inspect().unwrap();
    assert_eq!(report.provider, SyncHealth::Unknown);
    assert_eq!(report.files.len(), 2);
    assert_eq!(folder.list().unwrap(), std::slice::from_ref(&local));
    let duplicate = dir.path().join(format!("{local} - Copy.koma.json"));
    fs::write(&duplicate, b"conflict").unwrap();
    assert!(folder.download(&local).is_err());
    assert!(folder.read(&local).is_err());
    assert_eq!(fs::read(file).unwrap(), before);
    assert_eq!(fs::read(duplicate).unwrap(), b"conflict");
    assert!(fs::read(unfinished).unwrap().is_empty());
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 3);
}

#[test]
fn h21_replacing_a_reviewed_snapshot_with_a_partial_update_blocks_deletion() {
    let dir = tempfile::tempdir().unwrap();
    let folder = SnapshotFolder::open(dir.path()).unwrap();
    let code = folder.publish(&profile(), &RecordType::ALL).unwrap();
    let snapshot = folder.read(&code).unwrap();
    let path = dir.path().join(format!("{code}.koma.json"));
    fs::write(&path, []).unwrap();
    assert!(folder.delete(&code, &snapshot).is_err());
    assert!(path.exists());
    fs::write(
        &path,
        Snapshot::export(&profile(), &[RecordType::Rules]).unwrap(),
    )
    .unwrap();
    assert!(folder.delete(&code, &snapshot).is_err());
    assert_eq!(
        folder.read(&code).unwrap().count(RecordType::Positions),
        None
    );
}
