use koma_desktop::page_turn::{Bounce, Curl, Turn};

const FRAME: f32 = 1. / 60.;

fn run(turn: &mut Turn) -> (usize, f32, f32) {
    let (mut low, mut high) = (turn.at, turn.at);
    for frame in 0..120 {
        if !turn.step(FRAME) {
            assert!(frame > 3, "a turn takes a few frames");
            return (frame, low, high);
        }
        low = low.min(turn.at);
        high = high.max(turn.at);
    }
    panic!("the turn never settled at {}", turn.at)
}

#[test]
fn a_turn_runs_from_one_screen_to_the_next_and_settles_exactly() {
    let mut turn = Turn::forward(3, 5);
    assert_eq!((turn.at, turn.page()), (0., 5));
    let (frames, low, high) = run(&mut turn);
    assert!(frames < 60, "settles within a second, took {frames} frames");
    assert!(
        low >= 0. && high <= 1.001,
        "never swings past either screen"
    );
    assert_eq!((turn.at, turn.page()), (1., 5));
    let mut back = Turn::backward(3, 5);
    assert_eq!((back.at, back.page()), (1., 3));
    run(&mut back);
    assert_eq!((back.at, back.page()), (0., 3));
}

#[test]
fn turning_back_during_a_turn_reverses_the_same_sheet() {
    let mut turn = Turn::forward(1, 3);
    for _ in 0..6 {
        turn.step(FRAME);
    }
    let midway = turn.at;
    assert!(midway > 0.05 && midway < 0.95);
    turn.reverse();
    assert_eq!(turn.page(), 1);
    run(&mut turn);
    assert_eq!(turn.at, 0.);
}

#[test]
fn a_drag_released_before_half_springs_back_and_after_half_turns() {
    for (pulled, page, at) in [(0.2, 4, 0.), (0.49, 4, 0.), (0.5, 6, 1.), (0.8, 6, 1.)] {
        let mut turn = Turn::grab(4, 6, true);
        assert!(turn.held && turn.at == 0.);
        turn.pull(pulled);
        assert_eq!(turn.at, pulled);
        assert!(!turn.step(FRAME), "a held sheet follows the pointer only");
        turn.release();
        run(&mut turn);
        assert_eq!((turn.page(), turn.at), (page, at), "released at {pulled}");
    }
    let mut back = Turn::grab(4, 6, false);
    assert_eq!(back.at, 1.);
    back.pull(0.3);
    assert!((back.at - 0.7).abs() < 1e-6);
    back.release();
    run(&mut back);
    assert_eq!((back.page(), back.at), (6, 1.));
    let mut far = Turn::grab(4, 6, true);
    far.pull(7.);
    assert_eq!(far.at, 1.);
    far.pull(-3.);
    assert_eq!(far.at, 0.);
}

#[test]
fn escape_returns_a_dragged_sheet_however_far_it_went() {
    let mut turn = Turn::grab(2, 4, true);
    turn.pull(0.9);
    turn.cancel();
    assert!(!turn.held);
    assert_eq!(turn.page(), 2);
    run(&mut turn);
    assert_eq!(turn.at, 0.);
}

#[test]
fn the_first_and_last_page_answer_with_a_small_bounce() {
    let mut bounce = Bounce::default();
    assert_eq!(bounce.offset(), 0.);
    bounce.kick(true);
    let mut peak = 0f32;
    let mut frames = 0;
    while bounce.step(FRAME) {
        peak = peak.max(bounce.offset());
        frames += 1;
        assert!(frames < 90, "the bounce settles");
    }
    assert!(
        peak > 0.01 && peak < 0.08,
        "small but visible, peaked at {peak}"
    );
    assert_eq!(bounce.offset(), 0.);
    bounce.kick(false);
    bounce.step(FRAME);
    assert!(bounce.offset() < 0.);
    for _ in 0..4 {
        bounce.kick(false);
    }
    let mut deepest = 0f32;
    while bounce.step(FRAME) {
        deepest = deepest.min(bounce.offset());
    }
    assert!(
        deepest > -0.12,
        "repeated presses never pile up, reached {deepest}"
    );
}

#[test]
fn the_curl_lifts_from_the_turning_edge_and_lands_on_the_other_page() {
    for (spine, edge) in [(500., 900.), (500., 100.)] {
        let start = Curl::new(spine, edge, 0.);
        assert_eq!(start.fold, edge);
        assert_eq!(width(start.flap()), 0.);
        assert_eq!(width(start.revealed()), 0.);
        assert_eq!(width(start.kept()), 400.);
        assert_eq!(start.shade, 0.);
        let landed = Curl::new(spine, edge, 1.);
        assert_eq!(landed.fold, spine);
        assert_eq!(landed.scale, 1.);
        let landing = 2. * spine - edge;
        assert_eq!(sorted(landed.flap()), sorted((landing, spine)));
        assert_eq!(landed.back(landing), landing);
        assert_eq!(landed.back(spine), spine);
        for at in [0.1, 0.35, 0.5, 0.8] {
            let curl = Curl::new(spine, edge, at);
            let near = |a: f32, b: f32| (a - b).abs() < 0.01;
            assert!(near(width(curl.kept()) + width(curl.revealed()), 400.));
            assert!(near(width(curl.revealed()), 400. * at));
            assert!(curl.scale > 0.7 && curl.scale < 1.);
            assert!(near(
                width(curl.flap()),
                curl.scale * width(curl.revealed())
            ));
            assert!(
                near(curl.back(2. * spine - curl.fold), curl.fold),
                "the crease joins both sides"
            );
            assert!(curl.shade > 0. && curl.shade <= 1.);
            let toward_spine = (spine - edge).signum();
            assert!(
                (curl.flap_edge - curl.fold) * toward_spine > 0.,
                "the flap lies over the page side"
            );
        }
    }
    let ltr = Curl::new(500., 900., 0.4);
    let rtl = Curl::new(500., 100., 0.4);
    assert!(
        (ltr.fold - 500. + (rtl.fold - 500.)).abs() < 0.01,
        "right to left mirrors"
    );
}

fn width((a, b): (f32, f32)) -> f32 {
    (b - a).abs()
}

fn sorted((a, b): (f32, f32)) -> (f32, f32) {
    (a.min(b), a.max(b))
}
