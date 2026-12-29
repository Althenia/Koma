use koma_domain::{
    Direction, Library, PageFlow, ReaderCommand, ReaderFit, ReaderOptions, ReadingMode, strip_pages,
};

#[test]
fn pages_direction_and_fit_reach_every_reading_mode() {
    let mut reached = vec![];
    for flow in [PageFlow::One, PageFlow::Two, PageFlow::Scroll] {
        for direction in [
            Direction::RightToLeft,
            Direction::LeftToRight,
            Direction::Down,
        ] {
            for fit in [ReaderFit::Contain, ReaderFit::Width] {
                let mode = ReadingMode::Single
                    .with_flow(flow, false, fit)
                    .with_direction(direction, fit);
                reached.push(mode);
            }
        }
    }
    for mode in ReadingMode::ALL {
        assert!(reached.contains(&mode), "{mode:?}");
    }
}

#[test]
fn leaving_long_scroll_keeps_the_saved_reading_direction() {
    for (rtl, expected) in [(true, ReadingMode::SpreadRtl), (false, ReadingMode::Spread)] {
        let mode = ReadingMode::Vertical.with_flow(PageFlow::Two, rtl, ReaderFit::Contain);
        assert_eq!(mode, expected);
        assert_eq!(mode.flow(), PageFlow::Two);
    }
    assert_eq!(
        ReadingMode::SingleRtl.with_flow(PageFlow::Scroll, true, ReaderFit::Contain),
        ReadingMode::Vertical
    );
    assert_eq!(
        ReadingMode::HorizontalRtl.with_flow(PageFlow::Scroll, false, ReaderFit::Contain),
        ReadingMode::HorizontalRtl
    );
    let mut library = Library::default();
    library.select_mode(ReadingMode::Vertical, false);
    assert_eq!(library.reading_mode(false).direction(), Direction::Down);
}

#[test]
fn page_strip_holds_the_current_page_inside_the_book() {
    assert_eq!(strip_pages(17, 39, 21), 8..=28);
    assert_eq!(strip_pages(1, 39, 21), 1..=21);
    assert_eq!(strip_pages(39, 39, 21), 19..=39);
    assert_eq!(strip_pages(3, 5, 21), 1..=5);
    assert_eq!(strip_pages(4, 9, 1), 4..=4);
    assert!(strip_pages(1, 0, 21).is_empty());
}

#[test]
fn e_sharpens_unless_the_person_already_gave_it_another_job() {
    let mut options = ReaderOptions::default();
    assert_eq!(options.command("e"), Some(ReaderCommand::Sharpen));
    assert!(options.bind(ReaderCommand::Retry, "e").is_err());
    options.clear_binding(ReaderCommand::Sharpen);
    assert!(options.bind(ReaderCommand::Retry, "e").is_ok());
    assert_eq!(options.command("e"), Some(ReaderCommand::Retry));
}

#[test]
fn turning_by_itself_stays_off_until_chosen_and_survives_a_restart() {
    let mut options = ReaderOptions::default();
    assert!(!options.turn_by_itself);
    options.turn_by_itself = true;
    let restored: ReaderOptions =
        serde_json::from_slice(&serde_json::to_vec(&options).unwrap()).unwrap();
    assert!(restored.turn_by_itself && !restored.auto_scroll);
}
