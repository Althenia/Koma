use koma_domain::{
    Library, PageAnimation, ReaderFit, ReaderOptions, ReadingMode, SpreadChoice, align_page,
    spread_pages, step_page,
};

/// Walks a book screen by screen and returns what each screen shows, in reading order.
fn screens(total: usize, solo: bool, wide: &[usize]) -> Vec<Vec<usize>> {
    let is_wide = |p: usize| wide.contains(&p);
    let mut shown = vec![];
    let mut p = 1;
    loop {
        shown.push(spread_pages(p, total, true, solo, is_wide));
        let next = step_page(p, total, 1, true, solo, is_wide);
        if next == p {
            break;
        }
        p = next;
    }
    let mut back = vec![];
    loop {
        back.push(spread_pages(p, total, true, solo, is_wide));
        let previous = step_page(p, total, -1, true, solo, is_wide);
        if previous == p {
            break;
        }
        p = previous;
    }
    back.reverse();
    assert_eq!(back, shown, "turning back retraces the same screens");
    shown
}

#[test]
fn a_wide_first_page_stands_alone_and_pairing_starts_after_it() {
    assert_eq!(
        screens(7, false, &[1]),
        [vec![1], vec![2, 3], vec![4, 5], vec![6, 7]]
    );
}

#[test]
fn a_wide_middle_page_stands_alone_and_leaves_its_neighbour_alone_too() {
    assert_eq!(
        screens(8, false, &[4]),
        [vec![1, 2], vec![3], vec![4], vec![5, 6], vec![7, 8]]
    );
    assert_eq!(
        screens(9, false, &[3, 4]),
        [
            vec![1, 2],
            vec![3],
            vec![4],
            vec![5, 6],
            vec![7, 8],
            vec![9]
        ]
    );
}

#[test]
fn a_wide_last_page_stands_alone() {
    assert_eq!(
        screens(6, false, &[6]),
        [vec![1, 2], vec![3, 4], vec![5], vec![6]]
    );
}

#[test]
fn odd_totals_end_on_one_page_and_never_invent_a_page() {
    assert_eq!(screens(5, false, &[]), [vec![1, 2], vec![3, 4], vec![5]]);
    assert_eq!(screens(1, false, &[]), [vec![1]]);
    assert_eq!(
        screens(6, true, &[]),
        [vec![1], vec![2, 3], vec![4, 5], vec![6]]
    );
    assert_eq!(
        screens(6, true, &[2]),
        [vec![1], vec![2], vec![3, 4], vec![5, 6]]
    );
    for p in 0..=7 {
        for page in spread_pages(p, 5, true, false, |_| false) {
            assert!((1..=5).contains(&page));
        }
    }
    assert!(spread_pages(1, 0, true, false, |_| false).is_empty());
    assert_eq!(step_page(3, 0, 1, true, false, |_| false), 0);
}

#[test]
fn the_last_and_first_screens_stay_put_so_the_reader_can_bounce() {
    let mode = ReadingMode::Spread;
    assert_eq!(mode.turn(4, 5, 1, false, |_| false), 4);
    assert_eq!(mode.turn(1, 5, -1, false, |_| false), 1);
    assert_eq!(ReadingMode::SpreadRtl.turn(4, 5, -1, false, |_| false), 4);
    assert_eq!(ReadingMode::SpreadRtl.turn(1, 5, 1, false, |_| false), 1);
}

#[test]
fn right_to_left_mirrors_the_pair_and_the_arrows() {
    let wide = |p: usize| p == 4;
    assert_eq!(ReadingMode::Spread.pages(2, 8, false, wide), [2, 3]);
    assert_eq!(ReadingMode::SpreadRtl.pages(2, 8, false, wide), [3, 2]);
    assert_eq!(ReadingMode::SpreadRtl.pages(4, 8, false, wide), [4]);
    assert_eq!(ReadingMode::SpreadRtl.turn(2, 8, -1, false, wide), 4);
    assert_eq!(ReadingMode::SpreadRtl.turn(4, 8, -1, false, wide), 5);
    assert_eq!(ReadingMode::SpreadRtl.turn(5, 8, 1, false, wide), 4);
    assert_eq!(ReadingMode::SpreadRtl.turn(4, 8, 1, false, wide), 3);
    assert_eq!(ReadingMode::Spread.turn(4, 8, -1, false, wide), 3);
}

#[test]
fn a_size_that_arrives_late_never_moves_the_current_page() {
    let mut known: Vec<usize> = vec![];
    let mode = ReadingMode::Spread;
    let page = 3;
    assert_eq!(mode.pages(page, 9, false, |p| known.contains(&p)), [3, 4]);
    known.push(4);
    assert_eq!(mode.pages(page, 9, false, |p| known.contains(&p)), [3]);
    assert_eq!(mode.turn(page, 9, 1, false, |p| known.contains(&p)), 4);
    known.push(1);
    assert_eq!(mode.pages(page, 9, false, |p| known.contains(&p)), [3]);
    known.push(3);
    assert_eq!(mode.pages(page, 9, false, |p| known.contains(&p)), [3]);
    assert_eq!(mode.turn(page, 9, -1, false, |p| known.contains(&p)), 2);
}

#[test]
fn jumps_land_on_the_screen_that_paging_from_the_start_would_show() {
    let none = |_: usize| false;
    assert_eq!(align_page(6, 6, true, false, none), 5);
    assert_eq!(align_page(5, 6, true, false, none), 5);
    assert_eq!(align_page(1, 6, true, false, none), 1);
    assert_eq!(align_page(9, 6, true, false, none), 5);
    assert_eq!(align_page(4, 6, true, true, none), 4);
    assert_eq!(align_page(3, 6, true, true, none), 2);
    let wide = |p: usize| p == 3;
    assert_eq!(align_page(5, 8, true, false, wide), 4);
    assert_eq!(align_page(3, 8, true, false, wide), 3);
    assert_eq!(align_page(8, 8, true, false, wide), 8);
    assert_eq!(align_page(7, 8, true, false, wide), 6);
    assert_eq!(align_page(5, 8, false, false, wide), 5);
    assert_eq!(align_page(3, 0, true, false, none), 0);
    assert_eq!(ReadingMode::SpreadRtl.align(7, 8, false, wide), 6);
    assert_eq!(ReadingMode::Single.align(7, 8, false, wide), 7);
    assert_eq!(step_page(1, 8, 2, true, false, wide), 4);
    assert_eq!(step_page(1, 8, 3, true, false, wide), 6);
    assert_eq!(step_page(8, 8, -2, true, false, wide), 4);
    assert_eq!(step_page(4, 8, 1, false, false, wide), 5);
}

#[test]
fn a_wide_window_opens_two_pages_until_the_reader_chooses_otherwise() {
    let mut library = Library::default();
    assert_eq!(library.spread, SpreadChoice::Auto);
    assert_eq!(library.reading_mode(false), ReadingMode::Spread);
    assert_eq!(library.reading_mode(true), ReadingMode::Single);
    library.select_mode(ReadingMode::SpreadRtl, false);
    assert_eq!(
        library.spread,
        SpreadChoice::Auto,
        "only the direction changed"
    );
    assert_eq!(library.reading_mode(true), ReadingMode::SingleRtl);
    library.select_mode(ReadingMode::SingleRtl, false);
    assert_eq!(library.spread, SpreadChoice::One);
    let library: Library = serde_json::from_slice(&serde_json::to_vec(&library).unwrap()).unwrap();
    assert_eq!(library.reading_mode(false), ReadingMode::SingleRtl);
    assert_eq!(library.reading_mode(true), ReadingMode::SingleRtl);
    let mut library = library;
    library.select_mode(ReadingMode::Spread, true);
    let library: Library = serde_json::from_slice(&serde_json::to_vec(&library).unwrap()).unwrap();
    assert_eq!(library.spread, SpreadChoice::Two);
    assert_eq!(library.reading_mode(true), ReadingMode::Spread);
}

#[test]
fn settings_saved_before_the_book_view_still_load() {
    let old: Library =
        serde_json::from_str(r#"{"spread":false,"rtl":true,"fit":"Contain"}"#).unwrap();
    assert_eq!(old.spread, SpreadChoice::Auto);
    assert_eq!(old.reading_mode(false), ReadingMode::SpreadRtl);
    assert_eq!(old.reading_mode(true), ReadingMode::SingleRtl);
    let chosen: Library = serde_json::from_str(r#"{"spread":true,"fit":"Width"}"#).unwrap();
    assert_eq!(chosen.spread, SpreadChoice::Two);
    assert_eq!(chosen.reading_mode(true), ReadingMode::Spread);
    assert_eq!(chosen.fit, ReaderFit::Width);
    assert!(serde_json::from_str::<Library>(r#"{"spread":"Sideways"}"#).is_err());
}

#[test]
fn the_old_animation_switch_becomes_page_flip_or_off() {
    assert_eq!(ReaderOptions::default().page_animation, PageAnimation::Flip);
    for (saved, expected) in [
        ("true", PageAnimation::Flip),
        ("false", PageAnimation::Off),
        ("\"Fade\"", PageAnimation::Fade),
        ("\"Flip\"", PageAnimation::Flip),
        ("\"Off\"", PageAnimation::Off),
    ] {
        let options: ReaderOptions =
            serde_json::from_str(&format!(r#"{{"page_animation":{saved}}}"#)).unwrap();
        assert_eq!(options.page_animation, expected, "{saved}");
        let again: ReaderOptions =
            serde_json::from_slice(&serde_json::to_vec(&options).unwrap()).unwrap();
        assert_eq!(again.page_animation, expected);
    }
    assert!(serde_json::from_str::<ReaderOptions>(r#"{"page_animation":"Spin"}"#).is_err());
}

#[test]
fn reduced_motion_turns_every_page_at_once() {
    let mut options = ReaderOptions::default();
    for chosen in [PageAnimation::Flip, PageAnimation::Fade, PageAnimation::Off] {
        options.page_animation = chosen;
        assert_eq!(options.turn_animation(false), PageAnimation::Off);
        assert_eq!(options.turn_animation(true), chosen);
    }
}
