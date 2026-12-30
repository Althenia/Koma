use koma_desktop::restore_lens::{LARGEST, Lens, SMALLEST, Tickets, Zoom};

const PAGE: (u32, u32) = (1200, 1800);
const STAGE: (f32, f32) = (800., 600.);

#[test]
fn fit_shows_the_whole_page_centred_and_actual_pixels_follow_the_display_density() {
    let lens = Lens::default();
    let placed = lens.place(PAGE, STAGE, 2.);
    assert!((placed.height - 600.).abs() < 1e-3);
    assert!((placed.width - 400.).abs() < 1e-3);
    assert!((placed.x - 200.).abs() < 1e-3 && placed.y.abs() < 1e-3);
    let mut actual = lens;
    actual.set(Zoom::Actual);
    assert_eq!(actual.scale(PAGE, STAGE, 2.), 0.5);
    assert_eq!(actual.percent(PAGE, STAGE, 2.), 100);
    assert_eq!(actual.scale(PAGE, STAGE, 1.), 1.);
}

#[test]
fn zooming_keeps_the_pixel_under_the_pointer_and_stays_within_limits() {
    let mut lens = Lens::default();
    let at = (430., 250.);
    let before = lens.to_source(at, PAGE, STAGE, 1.).unwrap();
    lens.zoom_at(3., at, PAGE, STAGE, 1.);
    let after = lens.to_source(at, PAGE, STAGE, 1.).unwrap();
    assert!(
        before.0.abs_diff(after.0) <= 1 && before.1.abs_diff(after.1) <= 1,
        "{before:?} {after:?}"
    );
    for _ in 0..40 {
        lens.zoom_at(2., at, PAGE, STAGE, 1.);
    }
    assert_eq!(lens.scale(PAGE, STAGE, 1.), LARGEST);
    for _ in 0..80 {
        lens.zoom_at(0.5, at, PAGE, STAGE, 1.);
    }
    assert_eq!(lens.scale(PAGE, STAGE, 1.), SMALLEST);
    lens.zoom_at(f32::NAN, at, PAGE, STAGE, 1.);
    lens.zoom_at(0., at, PAGE, STAGE, 1.);
    assert_eq!(lens.scale(PAGE, STAGE, 1.), SMALLEST);
}

#[test]
fn panning_stops_at_the_page_edge_and_a_small_page_stays_centred() {
    let mut lens = Lens::default();
    lens.pan_by((500., 500.), PAGE, STAGE, 1.);
    assert_eq!(
        lens.pan,
        (0., 0.),
        "a fitted page cannot be pushed off centre"
    );
    lens.set(Zoom::Actual);
    lens.pan_by((10_000., -10_000.), PAGE, STAGE, 1.);
    let placed = lens.place(PAGE, STAGE, 1.);
    assert_eq!(placed.x, 0., "the left edge meets the stage edge");
    assert_eq!(
        placed.y + placed.height,
        STAGE.1,
        "the bottom edge meets the stage edge"
    );
}

#[test]
fn points_off_the_page_name_no_source_pixel() {
    let lens = Lens::default();
    assert_eq!(lens.to_source((10., 10.), PAGE, STAGE, 1.), None);
    assert_eq!(lens.to_source((200., 0.), PAGE, STAGE, 1.), Some((0, 0)));
    assert_eq!(
        lens.to_source((599.9, 599.9), PAGE, STAGE, 1.),
        Some((1199, 1799))
    );
    assert_eq!(lens.to_source((600., 300.), PAGE, STAGE, 1.), None);
    assert_eq!(lens.to_source((300., 300.), (0, 10), STAGE, 1.), None);
}

#[test]
fn the_split_follows_the_pointer_and_keys_within_the_stage() {
    let mut lens = Lens::default();
    assert_eq!(lens.split_at(STAGE), 400.);
    lens.drag_split(-50., STAGE);
    assert_eq!(lens.split, 0.);
    lens.drag_split(2000., STAGE);
    assert_eq!(lens.split, 1.);
    lens.drag_split(200., STAGE);
    assert_eq!(lens.split, 0.25);
    lens.nudge_split(2);
    assert!((lens.split - 0.35).abs() < 1e-6);
    lens.nudge_split(-100);
    assert_eq!(lens.split, 0.);
}

#[test]
fn a_brush_is_measured_in_source_pixels() {
    let lens = Lens::default();
    // Fitted at a third of the page size, 12 screen pixels cover 36 page pixels.
    assert_eq!(lens.brush(12., PAGE, STAGE, 1.), 36);
    let mut close = lens;
    close.set(Zoom::Scale(8.));
    assert_eq!(close.brush(2., PAGE, STAGE, 1.), 1);
}

#[test]
fn a_late_answer_for_another_page_book_or_recipe_is_never_shown() {
    let mut tickets = Tickets::default();
    let first = tickets.begin("book-a", 3, "auto");
    assert!(tickets.current(&first));
    let next = tickets.begin("book-a", 4, "auto");
    assert!(
        !tickets.current(&first),
        "navigation makes the old page stale"
    );
    assert!(tickets.current(&next));
    let changed = tickets.begin("book-a", 4, "upscale-4x");
    assert!(
        !tickets.current(&next),
        "a recipe change makes the old result stale"
    );
    tickets.forget();
    assert!(
        !tickets.current(&changed),
        "leaving the book drops everything"
    );
    let again = tickets.begin("book-a", 3, "auto");
    assert_ne!(
        again, first,
        "a repeat of an old request still gets a new ticket"
    );
    assert!(!tickets.current(&first));
}
