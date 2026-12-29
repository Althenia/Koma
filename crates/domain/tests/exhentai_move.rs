use koma_domain::*;
use serde_json::{Value, json};
use std::{path::Path, time::Instant};

fn link(host: &str, id: usize) -> String {
    format!("https://{host}/g/{id}/abc123def0/")
}

fn book(id: usize) -> Gallery {
    Gallery {
        site: Site::Ex,
        url: link("exhentai.org", id),
        title: format!("Eh {id}"),
        cover: String::new(),
        pages: 20,
        tags: vec![Tag::new("artist", "Mio")],
    }
}

fn search(text: &str) -> Query {
    Query {
        text: text.into(),
        source: Some(Site::Ex),
        ..Default::default()
    }
}

fn from_e_hentai(value: &Value) -> Value {
    let text = value
        .to_string()
        .replace("https://exhentai.org/", "https://e-hentai.org/")
        .replace(r#""site":"Ex""#, r#""site":"Eh""#)
        .replace(r#""source":"Ex""#, r#""source":"Eh""#);
    serde_json::from_str(&text).unwrap()
}

fn saved_by_koma_0_3(library: &Library) -> Value {
    let mut saved = from_e_hentai(&serde_json::to_value(library).unwrap());
    saved["schema"] = json!(1);
    saved
}

fn library() -> Library {
    let mut lib = Library::default();
    lib.read(&book(1), 4);
    lib.read(&book(2), 12);
    lib.favorites.push(book(1).url);
    lib.later.push(book(2).url);
    lib.searches.push(search("rain"));
    lib.record_query(&search("dawn"));
    lib.blocking.rules.push(
        BlockRule::try_from(vec![BlockCondition {
            field: BlockField::Gallery,
            pattern: BlockPattern::Equal,
            value: book(9).url,
        }])
        .unwrap(),
    );
    assert!(lib.add_transfer_group("Shelf"));
    assert!(lib.queue_transfer(&book(3), Path::new("/downloads")));
    assert!(lib.move_transfer(&book(3).url, "Shelf"));
    lib
}

#[test]
fn everything_saved_for_e_hentai_opens_as_exhentai() {
    let before = library();
    let moved = Library::from_saved(saved_by_koma_0_3(&before)).unwrap();
    assert!(
        !serde_json::to_string(&moved)
            .unwrap()
            .contains("e-hentai.org/")
    );
    assert_eq!(json!(moved.entries), json!(before.entries));
    assert_eq!(moved.entries[0].title, "Eh 1");
    assert_eq!(moved.favorites, before.favorites);
    assert_eq!(moved.later, before.later);
    assert_eq!(moved.history, before.history);
    assert_eq!(moved.progress, before.progress);
    assert_eq!(moved.opened, before.opened);
    assert_eq!(moved.searches, before.searches);
    assert_eq!(moved.search_history, before.search_history);
    assert!(moved.blocking.gallery(&book(9)));
    assert_eq!(moved.transfers.len(), 1);
    assert_eq!(json!(moved.transfers[0].gallery), json!(book(3)));
    assert_eq!(moved.transfers[0].group, "Shelf");
    assert_eq!(moved.transfer_options.groups, ["Shelf"]);
}

#[test]
fn a_book_saved_on_both_sites_becomes_one_with_the_further_progress() {
    let mut saved = saved_by_koma_0_3(&library());
    for (id, page) in [(1, 9), (2, 3)] {
        let mut twin = book(id);
        twin.tags = vec![Tag::new("group", "Harbor")];
        saved["entries"].as_array_mut().unwrap().push(json!(twin));
        saved["progress"][&twin.url] = json!(page);
        saved["favorites"]
            .as_array_mut()
            .unwrap()
            .push(json!(twin.url));
    }
    let mut finished = saved["transfers"][0].clone();
    finished["gallery"] = json!(book(3));
    finished["state"] = json!("Completed");
    finished["done"] = json!(20);
    saved["transfers"].as_array_mut().unwrap().push(finished);

    let lib = Library::from_saved(saved).unwrap();
    assert_eq!(lib.progress[&book(1).url], 9);
    assert_eq!(lib.progress[&book(2).url], 12);
    assert_eq!(lib.favorites, [book(1).url, book(2).url]);
    for id in [1, 2] {
        let kept: Vec<_> = lib
            .entries
            .iter()
            .filter(|entry| entry.url == book(id).url)
            .collect();
        assert_eq!(kept.len(), 1);
        assert_eq!(
            kept[0].tags,
            [Tag::new("artist", "Mio"), Tag::new("group", "Harbor")]
        );
    }
    assert_eq!(lib.transfers.len(), 1);
    assert_eq!(lib.transfers[0].state, TransferState::Completed);
    assert_eq!(lib.transfers[0].done, 20);
}

#[test]
fn the_move_happens_once_and_damaged_data_is_refused() {
    let first = Library::from_saved(saved_by_koma_0_3(&library())).unwrap();
    let written = serde_json::to_value(&first).unwrap();
    let again = Library::from_saved(written.clone()).unwrap();
    assert_eq!(serde_json::to_value(&again).unwrap(), written);
    let mut damaged = saved_by_koma_0_3(&library());
    damaged["entries"] = json!("lost");
    assert!(Library::from_saved(damaged).is_err());
}

#[test]
fn an_old_backup_restores_onto_exhentai_books() {
    let types = RecordType::ALL;
    let bytes = Snapshot::export(&library(), &types).unwrap();
    let old = from_e_hentai(&serde_json::from_slice(&bytes).unwrap());
    let backup = Snapshot::decode(&serde_json::to_vec(&old).unwrap()).unwrap();
    let mut lib = Library::default();
    lib.read(&book(1), 2);
    let review = backup.review(&lib, &types).unwrap();
    assert_eq!(review.positions.len(), 1);
    backup
        .merge(&mut lib, &types, &review, Resolution::UseIncoming)
        .unwrap();
    assert_eq!(lib.progress[&book(1).url], 4);
    assert_eq!(lib.favorites, [book(1).url]);
    assert!(lib.searches.contains(&search("rain")));
    assert!(lib.entries.iter().all(|entry| entry.site == Site::Ex));
}

#[test]
fn five_thousand_books_move_quickly() {
    let mut lib = Library::default();
    for id in 1..=5000 {
        let g = book(id);
        lib.favorites.push(g.url.clone());
        lib.history.push(g.url.clone());
        lib.progress.insert(g.url.clone(), 2);
        lib.entries.push(g);
    }
    let mut saved = saved_by_koma_0_3(&lib);
    let twins: Vec<_> = lib.entries.iter().map(|entry| json!(entry)).collect();
    saved["entries"].as_array_mut().unwrap().extend(twins);
    let started = Instant::now();
    let moved = Library::from_saved(saved).unwrap();
    let took = started.elapsed();
    assert_eq!(moved.entries.len(), 5000);
    assert_eq!(moved.favorites.len(), 5000);
    assert_eq!(moved.progress.len(), 5000);
    assert!(took.as_secs() < 2, "{took:?}");
}

#[test]
fn download_groups_of_an_upgraded_library_keep_their_order() {
    let mut before = Library::default();
    assert!(before.transfer_options.newest_group_first);
    for (id, group) in [(1, "Winter"), (2, "Long stories")] {
        assert!(before.add_transfer_group(group));
        assert!(before.queue_transfer(&book(id), Path::new("/downloads")));
        assert!(before.move_transfer(&book(id).url, group));
    }
    let mut saved = saved_by_koma_0_3(&before);
    saved["transfer_options"]
        .as_object_mut()
        .unwrap()
        .remove("newest_group_first")
        .unwrap();
    let listed = |lib: &Library| -> Vec<String> {
        lib.download_list(DownloadTab::Galleries, None, |_| true, |_| false)
            .iter()
            .map(|row| row.book.url.clone())
            .collect()
    };
    let upgraded = Library::from_saved(saved).unwrap();
    assert_eq!(listed(&upgraded), [book(1).url, book(2).url]);
    let mut again = Library::from_saved(serde_json::to_value(&upgraded).unwrap()).unwrap();
    assert_eq!(listed(&again), [book(1).url, book(2).url]);
    again.transfer_options.newest_group_first = true;
    let chosen = Library::from_saved(serde_json::to_value(&again).unwrap()).unwrap();
    assert_eq!(listed(&chosen), [book(2).url, book(1).url]);
}
