use koma_domain::*;
use std::path::Path;

fn book(id: u32) -> Gallery {
    Gallery {
        site: Site::Ex,
        url: format!("https://exhentai.org/g/{id}/abc/"),
        title: format!("Book {id}"),
        pages: 10,
        cover: String::new(),
        tags: vec![],
    }
}

fn queued(groups: &[(u32, &str)]) -> Library {
    let mut lib = Library::default();
    for name in ["Winter", "Long stories"] {
        assert!(lib.add_transfer_group(name));
    }
    for (id, group) in groups {
        assert!(lib.queue_transfer(&book(*id), Path::new("/downloads")));
        assert!(lib.move_transfer(&book(*id).url, group));
    }
    lib
}

fn listed(lib: &Library) -> Vec<String> {
    lib.download_list(DownloadTab::Galleries, None, |_| true, |_| false)
        .iter()
        .map(|row| row.book.title.clone())
        .collect()
}

fn url(id: u32) -> String {
    book(id).url
}

#[test]
fn groups_follow_the_order_they_were_made_until_newest_comes_first() {
    let mut lib = queued(&[(1, "Winter"), (2, ""), (3, "Long stories"), (4, "Winter")]);
    lib.transfer_options.newest_group_first = false;
    assert_eq!(listed(&lib), ["Book 2", "Book 1", "Book 4", "Book 3"]);
    lib.transfer_options.newest_group_first = true;
    assert_eq!(listed(&lib), ["Book 2", "Book 3", "Book 1", "Book 4"]);
    assert_eq!(lib.transfer_options.groups, ["Winter", "Long stories"]);
}

#[test]
fn waiting_books_stand_in_the_order_they_will_start() {
    let mut lib = queued(&[(1, ""), (2, ""), (3, ""), (4, "")]);
    let queue = TransferQueue::default();
    assert!(queue.act(&mut lib, &url(1), TransferAction::Pause));
    assert!(queue.act(&mut lib, &url(3), TransferAction::TogglePriority));
    assert_eq!(lib.place_in_line(&url(3)), Some(1));
    assert_eq!(lib.place_in_line(&url(2)), Some(2));
    assert_eq!(lib.place_in_line(&url(4)), Some(3));
    assert_eq!(lib.place_in_line(&url(1)), None);
    assert_eq!(lib.place_in_line(&url(9)), None);
}

#[test]
fn all_matches_reach_every_matching_book_however_far_down_or_folded_away() {
    let books: Vec<(u32, &str)> = (1..=60)
        .map(|id| (id, if id % 2 == 0 { "Winter" } else { "" }))
        .collect();
    let mut lib = queued(&books);
    lib.transfer_options
        .collapsed_groups
        .insert("Winter".into());
    let all = |lib: &Library, group, wanted: &str| {
        lib.matching_downloads(
            DownloadTab::Galleries,
            group,
            |g| g.title.contains(wanted),
            |_| false,
        )
    };
    assert_eq!(all(&lib, None, "Book").len(), 60);
    assert_eq!(all(&lib, Some("Winter"), "Book").len(), 30);
    let fives = all(&lib, None, "Book 5");
    assert_eq!(fives.len(), 11);
    assert!(fives.contains(&url(5)) && fives.contains(&url(58)));
    assert!(all(&lib, None, "Nothing").is_empty());
}
