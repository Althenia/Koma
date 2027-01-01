use koma_desktop::book::{
    BookTab, DownloadStep, Facts, TAG_SEARCHES, disk_size, download_step, height, link_label,
    links, opens_menu, page_span, read_label,
};
use koma_domain::Site;
use std::fs;

fn english(key: &'static str) -> &'static str {
    key
}

fn design() -> Facts<'static> {
    Facts {
        site: Site::Ex,
        category: "Doujinshi",
        pages: 39,
        rating: "4.7",
        ratings: Some(812),
        favorites: Some(4800),
        added: "27 December",
        size: "84 MB",
    }
}

#[test]
fn each_site_offers_the_links_its_books_can_serve() {
    use BookTab::*;
    assert_eq!(
        links(Site::Ex),
        [Pages, Overview, Download, Comments, Versions, Rate]
    );
    assert_eq!(
        links(Site::Nh),
        [Pages, Overview, Download, Comments, Versions]
    );
    assert_eq!(links(Site::Local), [Pages, Overview, Rate]);
    assert_eq!(read_label(false, None, english), "Read online");
    assert_eq!(read_label(true, None, english), "Read");
    assert_eq!(read_label(false, Some(4), english), "Read on from 4");
}

#[test]
fn links_carry_the_comment_count_only_once_it_is_known() {
    let said = |tab, site, count| link_label(tab, site, count, english);
    assert_eq!(said(BookTab::Comments, Site::Ex, Some(12)), "12 comments");
    assert_eq!(said(BookTab::Comments, Site::Ex, Some(1)), "1 comment");
    assert_eq!(
        said(BookTab::Comments, Site::Nh, Some(1200)),
        "1,200 comments"
    );
    assert_eq!(said(BookTab::Comments, Site::Nh, None), "Comments");
    assert_eq!(said(BookTab::Rate, Site::Ex, None), "Rate and tag");
    assert_eq!(said(BookTab::Rate, Site::Local, None), "Your tags");
}

#[test]
fn a_tag_names_both_searches_in_a_menu_the_keyboard_opens() {
    assert_eq!(
        TAG_SEARCHES,
        [("Search with it", false), ("Search without it", true)]
    );
    assert!(opens_menu("f10", true));
    assert!(opens_menu("menu", false));
    for (key, shift) in [("f10", false), ("enter", false), ("space", false)] {
        assert!(!opens_menu(key, shift), "{key}");
    }
}

#[test]
fn facts_read_like_the_approved_book() {
    assert_eq!(
        design().lines(english),
        [
            "Doujinshi, 39 pages, rated 4.7 by 812".to_owned(),
            "ExHentai, added 27 December, 84 MB".to_owned(),
        ]
    );
    let nhentai = Facts {
        site: Site::Nh,
        size: "",
        ..design()
    };
    assert_eq!(
        nhentai.lines(english),
        [
            "Doujinshi, 39 pages, 4,800 favorites".to_owned(),
            "nhentai, added 27 December".to_owned(),
        ]
    );
}

#[test]
fn unknown_facts_are_left_out_without_stray_commas() {
    let loading = Facts {
        category: "",
        pages: 0,
        rating: "",
        ratings: None,
        favorites: None,
        added: "",
        size: "",
        ..design()
    };
    assert_eq!(
        loading.lines(english),
        [String::new(), "ExHentai".to_owned()]
    );
    let unrated = Facts {
        ratings: None,
        ..design()
    };
    assert_eq!(unrated.lines(english)[0], "Doujinshi, 39 pages, rated 4.7");
}

#[test]
fn a_book_on_disk_is_as_large_as_its_files() {
    let folder = std::env::temp_dir().join(format!("koma-book-size-{}", std::process::id()));
    fs::create_dir_all(folder.join("chapter")).unwrap();
    fs::write(folder.join("1.jpg"), [0; 300]).unwrap();
    fs::write(folder.join("chapter/2.jpg"), [0; 200]).unwrap();
    assert_eq!(disk_size(&folder.join("1.jpg")), Some(300));
    assert_eq!(disk_size(&folder), Some(500));
    assert_eq!(disk_size(&folder.join("missing.zip")), None);
    fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn page_previews_open_on_the_group_holding_the_current_page() {
    assert_eq!(page_span(17, 12, 39), (13, 24));
    assert_eq!(page_span(1, 12, 39), (1, 12));
    assert_eq!(page_span(37, 12, 39), (37, 39));
    assert_eq!(page_span(90, 12, 39), (37, 39));
    assert_eq!(page_span(0, 12, 39), (1, 12));
    assert_eq!(page_span(1, 12, 0), (0, 0));
}

#[test]
fn the_book_fills_the_window_under_the_top_bar() {
    use koma_desktop::{frame::BAR, wall::LEAD};
    for window in [360., 540., 720., 768., 900., 1080., 1440.] {
        let viewport = window - BAR - 48.;
        assert_eq!(height(viewport), viewport - LEAD, "{window}");
    }
    assert_eq!(height(0.), 0.);
}

#[test]
fn one_download_press_starts_the_book_unless_a_choice_is_asked_for() {
    use DownloadStep::*;
    assert_eq!(download_step(false, false, false), Start);
    assert_eq!(download_step(false, false, true), Choose);
    assert_eq!(download_step(false, true, false), Watch);
    assert_eq!(download_step(false, true, true), Watch);
    assert_eq!(download_step(true, false, false), Saved);
    assert_eq!(download_step(true, true, true), Saved);
}
