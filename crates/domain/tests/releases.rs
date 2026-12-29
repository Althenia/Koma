use koma_domain::maintenance::{Note, Release};
use serde_json::{Value, json};

const DIGEST: &str = "sha256:D0AFD9D5912A46A68D7518C967E96168B756574F235BCB6728371FE7AF31EC34";

fn release(tag: &str, early: bool) -> Value {
    json!({
        "tag_name": tag, "draft": false, "prerelease": early, "body": null,
        "assets": [{"id": 7, "name": "Koma.zip", "size": 24_926_548, "digest": DIGEST}]
    })
}

fn offered(installed: &str, list: &[Value]) -> Option<String> {
    let list = serde_json::to_vec(list).unwrap();
    Release::newest(installed, &list, |_| "Koma.zip".into())
        .unwrap()
        .map(|release| release.version)
}

#[test]
fn versions_are_offered_in_their_real_order() {
    let order = [
        "0.4.0-alpha.1",
        "0.4.0-alpha.2",
        "0.4.0-alpha.10",
        "0.4.0-beta.1",
        "0.4.0",
        "0.10.0",
    ];
    for (at, installed) in order.iter().enumerate() {
        for (other, version) in order.iter().enumerate() {
            let list = [release(&format!("v{version}"), version.contains('-'))];
            let expected = other > at && (installed.contains('-') || !version.contains('-'));
            assert_eq!(
                offered(installed, &list).is_some(),
                expected,
                "{version} on {installed}"
            );
        }
    }
}

#[test]
fn a_stable_koma_is_offered_only_stable_versions() {
    let list = [
        release("v0.6.0-alpha.1", true),
        release("v0.5.1", true),
        release("v0.5.0-beta.1", false),
        release("v0.4.2", false),
        release("v0.4.1", false),
    ];
    assert_eq!(offered("0.4.0", &list).as_deref(), Some("0.4.2"));
    assert_eq!(
        offered("0.4.0-alpha.1", &list).as_deref(),
        Some("0.6.0-alpha.1")
    );
    assert_eq!(offered("0.4.2", &list), None);
    assert_eq!(offered("0.4.2", &[release("v0.4.2+mac", false)]), None);
    assert_eq!(offered("0.4.0", &[]), None);
}

#[test]
fn drafts_and_releases_without_a_file_that_can_be_checked_are_skipped() {
    let mut draft = release("v0.9.0", false);
    draft["draft"] = json!(true);
    let mut no_file = release("v0.8.0", false);
    no_file["assets"] = json!([]);
    let mut other_system = release("v0.7.0", false);
    other_system["assets"][0]["name"] = json!("Koma-Setup-0.7.0-x64.exe");
    let mut unchecked = release("v0.6.0", false);
    unchecked["assets"][0]["digest"] = json!(null);
    let list = [
        draft,
        no_file,
        other_system,
        unchecked,
        release("nightly", false),
        json!({"message": "odd"}),
        release("v0.5.0", false),
    ];
    assert_eq!(offered("0.4.0", &list).as_deref(), Some("0.5.0"));
    for unreadable in ["{}", "not json", ""] {
        assert!(Release::newest("0.4.0", unreadable.as_bytes(), |_| String::new()).is_err());
    }
}

#[test]
fn the_file_name_may_hold_the_full_version() {
    let mut early = release("v0.4.0-alpha.2", true);
    early["assets"][0]["name"] = json!("Koma-Setup-0.4.0-alpha.2-x64.exe");
    let list = serde_json::to_vec(&[early]).unwrap();
    let found = Release::newest("0.4.0-alpha.1", &list, |version| {
        format!("Koma-Setup-{version}-x64.exe")
    })
    .unwrap()
    .unwrap();
    assert_eq!((found.file.id, found.file.size), (7, 24_926_548));
    assert_eq!(found.file.sha256, DIGEST[7..].to_lowercase());
    assert!(found.newer_than("0.4.0-alpha.1") && !found.newer_than("0.4.0-alpha.2"));
    assert!(!found.newer_than("0.4.0"));
}

#[test]
fn notes_read_as_plain_text_and_stay_short() {
    let mut noted = release("v0.5.0", false);
    noted["body"] = json!(
        "# Koma v0.5.0\r\n\r\n## New\r\n- Press **Update** in `Settings`\r\n* See [the guide](https://a.example/b)\r\nThanks."
    );
    let read = |item: &Value| {
        let list = serde_json::to_vec(&[item]).unwrap();
        let found = Release::newest("0.4.0", &list, |_| "Koma.zip".into()).unwrap();
        found.unwrap().notes
    };
    assert_eq!(
        read(&noted),
        [
            Note::Heading("New".into()),
            Note::Point("Press Update in Settings".into()),
            Note::Point("See the guide".into()),
            Note::Text("Thanks.".into()),
        ]
    );
    noted["body"] = json!("- point\n".repeat(5000));
    assert_eq!(read(&noted).len(), 60);
}
