use koma_desktop::wall::{
    LEAD, LINE, Measure, Plan, Section, Spec, Tile, cover_width, home, offers_top, panel_count,
    strip, strip_height, text_lines, turn, wall,
};
use koma_domain::{CardTags, Density, Layout};

const VIEW: f32 = 900.;

fn spec(layout: Layout) -> Spec {
    Spec {
        layout,
        left: 32.,
        width: 1376.,
        cover: cover_width(false, Density::Medium, layout),
        columns: 0,
        titles: true,
        tags: CardTags::OneLine,
        days: false,
        lead: 4.,
    }
}

fn shapes(index: usize, _: f32) -> Measure {
    Measure {
        ratio: [1.5, 0.7, 2.1, 1.2][index % 4],
        tag_lines: index % 5,
    }
}

fn tiles(plan: &Plan) -> Vec<Tile> {
    let mut tiles: Vec<_> = plan.lanes.iter().flatten().copied().collect();
    tiles.sort_by_key(|tile| tile.index);
    tiles
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.5
}

#[test]
fn eight_covers_fill_the_width_of_the_drawn_window() {
    let plan = wall(&spec(Layout::Gallery), &[20], None, shapes);
    let tiles = tiles(&plan);
    assert_eq!(tiles.len(), 20);
    assert!(tiles[..8].iter().all(|tile| tile.top == 4.));
    assert!(tiles[8].top > tiles[7].bottom());
    assert_eq!(tiles[0].left, 32.);
    assert!(near(tiles[7].left + tiles[7].width, 1408.));
    assert!(near(tiles[0].cover, tiles[0].width * 1.5));
}

#[test]
fn every_layout_yields_only_the_books_in_view() {
    for layout in Layout::ALL {
        for open in [None, Some((2500, 656.))] {
            let plan = wall(&spec(layout), &[5000], open, shapes);
            let all = tiles(&plan);
            assert_eq!(all.len(), 5000, "{layout:?}");
            let middle = all[2500].top;
            for from in [0., 700., middle, plan.height - VIEW] {
                let mut seen: Vec<_> = plan
                    .visible(from, from + VIEW)
                    .map(|tile| tile.index)
                    .collect();
                seen.sort();
                let wanted: Vec<_> = all
                    .iter()
                    .filter(|tile| tile.bottom() > from && tile.top < from + VIEW)
                    .map(|tile| tile.index)
                    .collect();
                assert_eq!(seen, wanted, "{layout:?} at {from}");
                assert!(seen.len() < 150, "{layout:?} built {}", seen.len());
            }
        }
    }
}

#[test]
fn an_opened_book_sits_under_its_row_and_covers_nothing() {
    for layout in Layout::ALL {
        for index in [0, 11, 59] {
            let plan = wall(&spec(layout), &[60], Some((index, 656.)), shapes);
            let band = plan.band.unwrap();
            let opened = *plan.tile(index).unwrap();
            assert_eq!(band.height, 656.);
            assert!(band.top >= opened.bottom(), "{layout:?} {index}");
            assert!(near(band.pointer, opened.left + opened.width / 2.));
            assert_eq!(tiles(&plan).len(), 60);
            for tile in tiles(&plan) {
                assert!(
                    tile.bottom() <= band.top || tile.top >= band.top + band.height,
                    "{layout:?} {index} covers {}",
                    tile.index
                );
            }
            assert!(plan.height > band.top + band.height);
        }
    }
}

#[test]
fn closing_a_book_restores_the_wall_and_an_absent_book_opens_nothing() {
    let closed = wall(&spec(Layout::Waterfall), &[60], None, shapes);
    let absent = wall(&spec(Layout::Waterfall), &[60], Some((60, 656.)), shapes);
    assert!(closed.band.is_none());
    assert_eq!(closed, absent);
}

#[test]
fn an_empty_wall_has_no_tiles_and_no_headings() {
    for layout in Layout::ALL {
        let mut spec = spec(layout);
        spec.days = true;
        let plan = wall(&spec, &[0], None, shapes);
        assert!(tiles(&plan).is_empty() && plan.heads.is_empty());
        assert_eq!(plan.step(0, "down"), None);
        assert_eq!(plan.first_at(0.), None);
    }
}

#[test]
fn waterfall_keeps_cover_shapes_and_the_chosen_columns() {
    let mut spec = spec(Layout::Waterfall);
    spec.columns = 5;
    let plan = wall(&spec, &[40], None, shapes);
    assert_eq!(plan.lanes.len(), 5);
    let all = tiles(&plan);
    assert!(near(all[1].cover, all[1].width * 0.7));
    assert!(near(all[2].cover, all[2].width * 2.1));
    for lane in &plan.lanes {
        assert!(lane.windows(2).all(|pair| pair[1].top > pair[0].bottom()));
    }
    spec.columns = 40;
    assert_eq!(wall(&spec, &[40], None, shapes).lanes.len(), 8);
}

#[test]
fn hidden_titles_and_tags_give_their_space_back() {
    let height = |titles, tags| {
        let mut spec = spec(Layout::Gallery);
        spec.titles = titles;
        spec.tags = tags;
        tiles(&wall(&spec, &[8], None, shapes))[4].height
    };
    let full = height(true, CardTags::OneLine);
    assert!(height(true, CardTags::None) < full);
    assert!(height(false, CardTags::OneLine) < full);
    assert!(height(true, CardTags::All) > full);
}

#[test]
fn list_rows_are_one_line_each() {
    let plan = wall(&spec(Layout::List), &[3], None, shapes);
    let all = tiles(&plan);
    assert!(all.iter().all(|tile| tile.height == LINE));
    assert_eq!(all[1].top, all[0].bottom());
    assert_eq!(all[0].width, 1376.);
}

#[test]
fn history_gets_a_heading_for_each_day_that_has_books() {
    let mut spec = spec(Layout::Gallery);
    spec.days = true;
    let plan = wall(&spec, &[3, 0, 10], None, shapes);
    assert_eq!(
        plan.heads.iter().map(|head| head.index).collect::<Vec<_>>(),
        [0, 2]
    );
    let all = tiles(&plan);
    assert!(all[0].top > plan.heads[0].top);
    assert!(plan.heads[1].top >= all[2].bottom());
    assert_eq!(all[3].left, 32.);
    assert!(all[3].top > plan.heads[1].top);
}

#[test]
fn arrow_keys_move_by_place_and_stop_at_the_ends() {
    let plan = wall(&spec(Layout::Gallery), &[20], Some((3, 656.)), shapes);
    for (from, key, to) in [
        (3, "right", Some(4)),
        (3, "left", Some(2)),
        (3, "down", Some(11)),
        (11, "up", Some(3)),
        (15, "down", Some(19)),
        (0, "left", None),
        (19, "right", None),
        (3, "up", None),
        (19, "down", None),
        (9, "home", Some(0)),
        (9, "end", Some(19)),
        (2, "pagedown", Some(18)),
        (18, "pageup", Some(2)),
        (3, "x", None),
    ] {
        assert_eq!(plan.step(from, key), to, "{from} {key}");
    }
}

#[test]
fn scrolling_moves_only_as_far_as_the_cover_or_book_needs() {
    let plan = wall(&spec(Layout::Gallery), &[200], None, shapes);
    let low = plan.tile(40).unwrap();
    assert_eq!(plan.reveal(0, 0., VIEW), 0.);
    let y = plan.reveal(40, 0., VIEW);
    assert!(near(y + VIEW, low.bottom() + LEAD));
    assert_eq!(plan.reveal(40, y, VIEW), y);
    assert!(near(plan.reveal(40, 9000., VIEW), low.top - LEAD));
    assert_eq!(plan.reveal(999, 50., VIEW), 50.);
    assert_eq!(plan.opening(VIEW, 0.), None);

    let open = wall(&spec(Layout::Gallery), &[200], Some((40, 500.)), shapes);
    let band = open.band.unwrap();
    let y = open.opening(VIEW, 0.).unwrap();
    assert!(near(y, open.tile(40).unwrap().top - LEAD));
    assert!(band.top + band.height <= y + VIEW);

    let tall = wall(&spec(Layout::Gallery), &[200], Some((40, 1400.)), shapes);
    let band = tall.band.unwrap();
    let y = tall.opening(VIEW, 0.).unwrap();
    assert!(y <= band.top && band.top < y + VIEW);
}

#[test]
fn home_panels_fill_the_width_for_any_number_of_open_books() {
    for narrow in [false, true] {
        let width = if narrow { 752. } else { 1376. };
        for books in 0..8 {
            let plan = home(32., width, narrow, books, &[], None);
            let all = tiles(&plan);
            let most = if narrow { 3 } else { 5 };
            assert_eq!(all.len(), books.min(most));
            assert_eq!(panel_count(books, narrow), books.min(most));
            if books == 0 {
                continue;
            }
            let right = all.iter().map(|t| t.left + t.width).fold(0., f32::max);
            assert!(near(right, 32. + width), "{books} {narrow}");
            for (at, a) in all.iter().enumerate() {
                for b in &all[at + 1..] {
                    assert!(
                        a.left + a.width <= b.left + 0.5
                            || b.left + b.width <= a.left + 0.5
                            || a.bottom() <= b.top
                            || b.bottom() <= a.top
                    );
                }
            }
        }
    }
    let drawn = tiles(&home(32., 1376., false, 5, &[], None));
    assert_eq!((drawn[0].height, drawn[1].height), (600., 296.));
}

#[test]
fn home_pairs_saved_searches_and_shows_one_line_of_covers_each() {
    let sections = [
        Section {
            books: 24,
            paired: true,
        },
        Section {
            books: 24,
            paired: true,
        },
        Section {
            books: 24,
            paired: false,
        },
    ];
    let plan = home(32., 1376., false, 5, &sections, None);
    assert_eq!(plan.heads.len(), 3);
    assert_eq!(plan.heads[0].top, plan.heads[1].top);
    assert!(near(plan.heads[0].width, 2. * plan.heads[1].width));
    assert!(plan.heads[2].top > plan.heads[0].top);
    let shown: Vec<_> = tiles(&plan).iter().map(|tile| tile.index).collect();
    assert_eq!(shown[..6], [0, 1, 2, 3, 4, 5]);
    assert!(shown.contains(&29) && shown.contains(&53));
    assert!(shown.len() < 30);

    let narrow = home(24., 752., true, 5, &sections, None);
    assert!(narrow.heads.windows(2).all(|p| p[1].top > p[0].top));

    let open = home(32., 1376., false, 5, &sections, Some((29, 656.)));
    let band = open.band.unwrap();
    assert!(band.top >= open.tile(29).unwrap().bottom());
    assert!(open.heads[2].top >= band.top + band.height);
    assert!(
        home(32., 1376., false, 5, &sections, Some((28, 656.)))
            .band
            .is_none()
    );
}

#[test]
fn cover_sizes_grow_with_the_choice_and_covers_only_is_denser() {
    let [small, medium, large] = [Density::Small, Density::Medium, Density::Large]
        .map(|density| cover_width(false, density, Layout::Gallery));
    assert!(small < medium && medium < large);
    assert!(cover_width(false, Density::Medium, Layout::Covers) < medium);
    assert_eq!(medium, 160.);
    assert_eq!(cover_width(true, Density::Medium, Layout::Gallery), 180.);
}

#[test]
fn tags_wrap_to_the_lines_they_need() {
    assert_eq!(text_lines([], 100.), 0);
    assert_eq!(text_lines([40., 40.], 100.), 1);
    assert_eq!(text_lines([40., 40., 40.], 100.), 2);
    assert_eq!(text_lines([400., 40.], 100.), 2);
}

#[test]
fn the_strip_shows_only_the_covers_that_fit_around_the_opened_book() {
    for (width, at, total) in [
        (1376., 0, 5000),
        (1376., 2500, 5000),
        (1376., 4999, 5000),
        (752., 40, 100),
        (752., 1, 3),
        (90., 7, 20),
    ] {
        let strip = strip(width, VIEW, at, total);
        assert!((strip.first..strip.first + strip.count).contains(&at));
        assert!(strip.first + strip.count <= total);
        assert!(strip.count as f32 * strip.cover <= width);
        assert!(strip.count < 20);
    }
    assert_eq!(strip(752., VIEW, 1, 3).count, 3);
    let middle = strip(1376., VIEW, 2500, 5000);
    assert_eq!(middle.first + middle.count / 2, 2500);
    assert!(strip(1376., 500., 0, 9).cover < middle.cover);
    assert!(strip_height(500.) < strip_height(VIEW));
}

#[test]
fn previous_and_next_go_round_the_shelf() {
    assert_eq!(turn(3, 9, true), 4);
    assert_eq!(turn(3, 9, false), 2);
    assert_eq!(turn(8, 9, true), 0);
    assert_eq!(turn(0, 9, false), 8);
    assert_eq!(turn(0, 1, true), 0);
}

#[test]
fn home_turns_only_to_books_it_shows() {
    let sections = [Section {
        books: 24,
        paired: false,
    }];
    let order = home(24., 752., true, 5, &sections, None).order();
    assert_eq!(order, (0..order.len()).collect::<Vec<_>>());
    assert!(order.len() < 3 + 24);
    assert!(home(32., 1376., false, 0, &[], None).order().is_empty());
}

#[test]
fn the_strip_never_pushes_the_opened_row_out_of_view() {
    let height = strip_height(VIEW);
    let bare = wall(&spec(Layout::Gallery), &[200], Some((40, 408.)), shapes);
    let with = wall(
        &spec(Layout::Gallery),
        &[200],
        Some((40, 408. + height)),
        shapes,
    );
    assert_eq!(with.opening(784., height), bare.opening(784., 0.));
}

#[test]
fn preparing_ahead_asks_only_for_covers_one_screen_outside_the_view() {
    let plan = wall(&spec(Layout::Gallery), &[5000], None, shapes);
    let (from, to) = (9000., 9000. + VIEW);
    let near: Vec<_> = plan.nearby(from, to, VIEW).collect();
    assert!(!near.is_empty() && near.len() < 80);
    for tile in &near {
        assert!(tile.bottom() <= from || tile.top >= to);
        assert!(tile.bottom() > from - VIEW && tile.top < to + VIEW);
    }
    assert!(plan.nearby(0., VIEW, VIEW).all(|tile| tile.top >= VIEW));
}

#[test]
fn the_button_to_the_top_needs_its_switch_a_closed_book_and_a_screen_of_scrolling() {
    assert!(offers_top(true, false, VIEW + 1., VIEW));
    assert!(!offers_top(false, false, VIEW + 1., VIEW));
    assert!(!offers_top(true, true, VIEW + 1., VIEW));
    assert!(!offers_top(true, false, VIEW, VIEW));
}
