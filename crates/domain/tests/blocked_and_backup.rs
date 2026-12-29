use koma_domain::{
    BlockCondition, BlockField, BlockPattern, BlockRule, Gallery, Library, RecordType, Resolution,
    Site, Snapshot,
};

fn book(site: Site, url: &str) -> Gallery {
    serde_json::from_value(serde_json::json!({
        "url": url, "title": "Sample", "cover": "", "pages": 10, "tags": [],
        "site": site
    }))
    .unwrap()
}

fn rule(only: Option<Site>) -> BlockRule {
    let mut rule = BlockRule::try_from(vec![BlockCondition {
        field: BlockField::Title,
        pattern: BlockPattern::Contains,
        value: "sample".into(),
    }])
    .unwrap();
    rule.site = only;
    rule
}

#[test]
fn a_rule_hides_only_on_its_site_and_each_book_counts_once_a_day() {
    let mut lib = Library::default();
    lib.blocking.rules.push(rule(Some(Site::Nh)));
    let ex = book(Site::Ex, "https://exhentai.org/g/1/abc/");
    let nh = book(Site::Nh, "https://nhentai.net/g/2/");
    assert!(!lib.blocking.gallery(&ex));
    assert!(lib.blocking.gallery(&nh));
    assert!(lib.blocking.gallery(&nh));
    assert_eq!(lib.blocking.hidden_today(), 1);
    lib.blocking.rules.push(rule(None));
    assert!(lib.blocking.gallery(&ex));
    assert_eq!(lib.blocking.hidden_today(), 2);
}

#[test]
fn a_backup_brings_back_books_and_favorites_and_keeps_current_places_on_request() {
    let url = "https://exhentai.org/g/1/abc/";
    let mut old = Library::default();
    old.entries.push(book(Site::Ex, url));
    old.favorites.push(url.into());
    old.progress.insert(url.into(), 9);
    let bytes = Snapshot::export(&old, &RecordType::ALL).unwrap();
    let backup = Snapshot::decode(&bytes).unwrap();
    let mut now = Library::default();
    assert_eq!(backup.differing(&now, RecordType::Books), 1);
    assert_eq!(backup.differing(&now, RecordType::Favorites), 1);
    let types = [RecordType::Books, RecordType::Favorites];
    let review = backup.review(&now, &types).unwrap();
    backup
        .merge(&mut now, &types, &review, Resolution::KeepLocal)
        .unwrap();
    assert_eq!(now.favorites, [url]);
    assert_eq!(now.entries.len(), 1);
    assert!(now.progress.is_empty());

    now.progress.insert(url.into(), 4);
    let types = [RecordType::Positions];
    let review = backup.review(&now, &types).unwrap();
    backup
        .merge(&mut now, &types, &review, Resolution::KeepLocal)
        .unwrap();
    assert_eq!(now.progress[url], 4);
}
