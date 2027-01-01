use koma_desktop::frame::{
    KEYS, Place, cells, choose, dropped, grouped, key_of, menu_order, page_numbers, progress,
    range_end, shortcuts, start_tab,
};
use koma_domain::Site;

#[test]
fn saved_tab_numbers_open_the_same_things_in_the_new_places() {
    use Place::*;
    assert_eq!(
        [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10].map(Place::of),
        [
            Home, ExHentai, Library, Downloads, Library, Library, Library, Settings, Nhentai,
            Library, Library
        ]
    );
    assert_eq!(Place::of(11), Ai);
    for tab in 0..12 {
        assert_eq!(start_tab(tab), tab);
    }
    assert_eq!(start_tab(12), 0);
    assert_eq!(start_tab(usize::MAX), 0);
}

#[test]
fn only_the_two_site_places_have_a_site() {
    assert_eq!(
        Place::ALL.map(Place::site),
        [None, Some(Site::Ex), Some(Site::Nh), None, None, None, None]
    );
}

#[test]
fn number_keys_follow_the_menu_and_then_the_shelves() {
    assert_eq!(KEYS, [0, 1, 8, 2, 3, 4, 6, 5, 7, 11]);
    assert_eq!(key_of(Place::Ai.tab()), Some(0));
    assert_eq!(key_of(Place::Downloads.tab()), Some(5));
    assert_eq!(key_of(8), Some(3));
    assert_eq!(key_of(7), Some(9));
    assert_eq!(key_of(9), None);
}

#[test]
fn an_older_menu_order_is_kept_and_gains_nhentai_beside_exhentai() {
    use Place::*;
    assert_eq!(
        menu_order(&[]),
        [Home, ExHentai, Nhentai, Library, Downloads, Ai]
    );
    assert_eq!(
        menu_order(&[2, 1, 0, 3, 4, 5, 6]),
        [Library, ExHentai, Nhentai, Home, Downloads, Ai]
    );
    assert_eq!(
        menu_order(&[8, 7, 99, 8, 0, 1, 2, 3]),
        [Nhentai, Home, ExHentai, Library, Downloads, Ai]
    );
    assert_eq!(
        menu_order(&[3, 2, 8, 1, 0]),
        [Downloads, Ai, Library, Nhentai, ExHentai, Home]
    );
    assert_eq!(
        menu_order(&[11, 0, 1, 8, 2, 3, 11, 7]),
        [Ai, Home, ExHentai, Nhentai, Library, Downloads]
    );
}

#[test]
fn a_mac_reads_its_own_key_signs() {
    for (written, mac) in [
        ("Ctrl+K", "⌘K"),
        ("Ctrl+0", "⌘0"),
        ("Ctrl+Shift+F", "⇧⌘F"),
        ("Ctrl+Shift+L", "⌃⌘L"),
        ("F11", "⌃⌘F"),
        ("Alt+Left", "⌥←"),
        ("Shift+F10", "⇧F10"),
        ("Full color", "Full color"),
    ] {
        assert_eq!(shortcuts(written, true), mac);
        assert_eq!(shortcuts(written, false), written);
    }
}

#[test]
fn counts_are_grouped_by_thousands() {
    for (number, shown) in [
        (0, "0"),
        (896, "896"),
        (1318, "1,318"),
        (41870, "41,870"),
        (1000000, "1,000,000"),
    ] {
        assert_eq!(grouped(number), shown);
    }
}

#[test]
fn page_numbers_keep_both_ends_and_the_neighbors() {
    let shown = |page, last| {
        page_numbers(page, last)
            .into_iter()
            .map(|n| n.map_or("…".to_owned(), |n| n.to_string()))
            .collect::<Vec<_>>()
            .join(" ")
    };
    assert_eq!(shown(3, 53), "1 2 3 4 5 … 53");
    assert_eq!(shown(5, 53), "1 … 4 5 6 … 53");
    assert_eq!(shown(53, 53), "1 … 49 50 51 52 53");
    assert_eq!(shown(2, 4), "1 2 3 4");
    assert_eq!(shown(1, 0), "1");
    assert_eq!(shown(90, 53), "1 … 49 50 51 52 53");
}

#[test]
fn the_range_of_a_page_position_is_set_apart_from_its_total() {
    for (text, range) in [
        ("51 to 75 of 896 books", "51 to 75"),
        ("1,001 to 1,025 of 10,000 books", "1,001 to 1,025"),
        ("896 books", ""),
        ("", ""),
    ] {
        assert_eq!(&text[..range_end(text)], range);
    }
}

#[test]
fn progress_cells_show_every_page_until_there_are_too_many() {
    assert_eq!(cells(31, 48), (31, 48));
    assert_eq!(cells(0, 48), (0, 48));
    assert_eq!(cells(1, 2000), (1, 120));
    assert_eq!(cells(1999, 2000), (119, 120));
    assert_eq!(cells(2000, 2000), (120, 120));
    assert_eq!(cells(0, 0), (0, 0));
}

#[test]
fn the_bar_adds_up_running_downloads() {
    assert_eq!(progress([(31, 48), (48, 76)]), Some((2, 64)));
    assert_eq!(progress([(999, 1000)]), Some((1, 99)));
    assert_eq!(progress([(0, 0)]), Some((1, 0)));
    assert_eq!(progress([]), None);
}

#[test]
fn arrow_keys_stay_inside_a_menu() {
    assert_eq!(choose(None, 3, "down"), Some(0));
    assert_eq!(choose(None, 3, "up"), Some(2));
    assert_eq!(choose(Some(2), 3, "down"), Some(0));
    assert_eq!(choose(Some(0), 3, "up"), Some(2));
    assert_eq!(choose(Some(1), 3, "end"), Some(2));
    assert_eq!(choose(Some(1), 3, "home"), Some(0));
    assert_eq!(choose(None, 0, "down"), None);
}

#[test]
fn dropped_things_are_named_for_what_they_are() {
    assert_eq!(dropped(3, 0), "Drop to import {n} folders");
    assert_eq!(dropped(1, 0), "Drop to import 1 folder");
    assert_eq!(dropped(0, 1), "Drop to import 1 file");
    assert_eq!(dropped(0, 4), "Drop to import {n} files");
    assert_eq!(dropped(2, 1), "Drop to import {n} folders and files");
}
