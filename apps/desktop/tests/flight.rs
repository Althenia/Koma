use koma_desktop::{
    flight::{Flight, Frame},
    wall::{Measure, Spec, cover_width, wall},
};
use koma_domain::{CardTags, Density, Layout};
use std::time::{Duration, Instant};

const VIEW: f32 = 780.;
const BAND: f32 = 500.;

fn cover(open: Option<usize>, index: usize, y: f32) -> Frame {
    let spec = Spec {
        layout: Layout::Gallery,
        left: 32.,
        width: 1376.,
        cover: cover_width(false, Density::Medium, Layout::Gallery),
        columns: 0,
        titles: true,
        tags: CardTags::OneLine,
        days: false,
        lead: 4.,
    };
    let plan = wall(&spec, &[60], open.map(|at| (at, BAND)), |_, _| Measure {
        ratio: 1.5,
        tag_lines: 1,
    });
    let y = open.map_or(y, |_| plan.opening(VIEW, 0.).unwrap());
    let tile = plan.tile(index).unwrap();
    Frame {
        left: tile.left,
        top: tile.top - y,
        width: tile.width,
        height: tile.cover,
    }
}

fn after(start: Instant, ms: u64) -> Instant {
    start + Duration::from_millis(ms)
}

#[test]
fn a_cover_flies_from_the_click_to_the_opened_book_and_back() {
    let clicked = cover(None, 17, 300.);
    let opened = cover(Some(17), 17, 300.);
    assert!((clicked.top - opened.top).abs() > 100.);
    for (from, to) in [(clicked, opened), (opened, clicked)] {
        let start = Instant::now();
        let mut flight = Flight::new(from);
        assert_eq!(flight.step(None, start), Some((from, 1.)));
        assert_eq!(flight.step(Some(to), start), Some((from, 1.)));
        let mut last = from;
        for ms in [40, 110, 180, 219] {
            let (at, opacity) = flight.step(Some(to), after(start, ms)).unwrap();
            assert!((at.top - to.top).abs() < (last.top - to.top).abs());
            assert!(opacity > 0. && opacity <= 1.);
            last = at;
        }
        assert!((last.top - to.top).abs() < 1.);
        assert_eq!(flight.step(Some(to), after(start, 220)), None);
        assert_eq!(flight.step(Some(to), after(start, 5000)), None);
    }
}

#[test]
fn a_cover_that_stays_or_has_nowhere_to_land_asks_for_no_more_frames() {
    let from = cover(None, 3, 0.);
    let now = Instant::now();
    assert_eq!(Flight::new(from).step(Some(from), now), None);
    let mut lost = Flight::new(from);
    assert!(lost.step(None, now).is_some());
    assert_eq!(lost.step(None, now), None);
}

#[test]
fn closing_in_the_middle_turns_the_cover_around_where_it_is() {
    let (from, to) = (cover(None, 17, 300.), cover(Some(17), 17, 300.));
    let start = Instant::now();
    let mut flight = Flight::new(from);
    flight.step(None, start);
    flight.step(Some(to), start);
    let (seen, _) = flight.step(Some(to), after(start, 60)).unwrap();
    assert_eq!(flight.place(after(start, 60)), seen);
    let mut back = Flight::new(seen);
    assert_eq!(back.step(None, after(start, 60)), Some((seen, 1.)));
}
