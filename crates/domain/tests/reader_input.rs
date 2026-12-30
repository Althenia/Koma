use koma_domain::{
    BarRule, Library, PageAnimation, ReaderCommand, ReaderOptions, ReaderShape, ReadingMode,
    TapAction, TapPreset, page_stops, read_number,
};

#[test]
fn fluid_and_fixed_shapes_keep_three_independent_widths_and_two_directions() {
    let mut library = Library::default();
    library.reader.by_orientation = true;
    library.select_mode(ReadingMode::SingleRtl, true);
    library.select_mode(ReadingMode::Spread, false);
    let o = &mut library.reader;
    o.global_width = 60;
    o.portrait_width = 70;
    o.landscape_width = 90;
    o.separate_widths = false;
    assert_eq!((o.width(true), o.width(false)), (0.6, 0.6));
    o.separate_widths = true;
    assert_eq!((o.width(true), o.width(false)), (0.7, 0.9));
    for (shape, tall, wide) in [
        (ReaderShape::Window, true, false),
        (ReaderShape::Portrait, true, true),
        (ReaderShape::Landscape, false, false),
    ] {
        library.reader.shape = shape;
        for (viewport, expected) in [((640., 800.), tall), ((960., 540.), wide)] {
            let portrait = library.reader.shape.portrait(viewport);
            assert_eq!(portrait, expected);
            assert_eq!(
                library.reading_mode(portrait),
                if expected {
                    ReadingMode::SingleRtl
                } else {
                    ReadingMode::Spread
                }
            );
        }
    }
}

#[test]
fn taps_respect_half_open_cells_and_invalid_edits_never_replace_the_grid() {
    use TapAction::*;
    let mut o = ReaderOptions::default();
    assert_eq!(
        [o.tap(0., 0.8), o.tap(0.5, 0.5), o.tap(1., 0.1)],
        [Left, Menu, Right]
    );
    o.preset = TapPreset::Vertical;
    assert_eq!(
        [o.tap(0.5, 0.), o.tap(0., 0.5), o.tap(0.1, 1.)],
        [Previous, Menu, Next]
    );
    o.preset = TapPreset::Custom;
    assert!(o.grid.resize([20, 30, 50], [50, 40, 10]));
    for (columns, rows) in [
        ([0, 50, 50], [50, 40, 10]),
        ([20, 30, 51], [50, 40, 10]),
        ([20, 30, 50], [1, 2, 3]),
        ([255, 255, 102], [50, 40, 10]),
    ] {
        assert!(!o.grid.resize(columns, rows));
    }
    o.grid.cells = [
        Previous, Next, Menu, None, Left, Right, Menu, Previous, Next,
    ];
    let restored: ReaderOptions = serde_json::from_slice(&serde_json::to_vec(&o).unwrap()).unwrap();
    for (i, (x, y)) in [
        (0., 0.),
        (0.2, 0.),
        (0.5, 0.),
        (0., 0.5),
        (0.2, 0.5),
        (1., 0.5),
        (0., 0.9),
        (0.2, 0.9),
        (1., 1.),
    ]
    .into_iter()
    .enumerate()
    {
        assert_eq!(restored.tap(x, y), o.grid.cells[i]);
    }
    assert_eq!(restored.tap(-0.01, 0.1), None);
    assert_eq!(restored.tap(0.2, f32::NAN), None);
}

#[test]
fn bindings_reject_conflicts_and_reset_only_keyboard_and_mouse() {
    use ReaderCommand::*;
    let mut o = ReaderOptions::default();
    o.wheel = 150;
    assert_eq!(o.command("r"), Some(Reverse));
    for key in [
        "escape", "tab", "enter", "f11", "ctrl-k", "left", "space", "pageup", "s", "",
    ] {
        assert!(o.bind(Reverse, key).is_err());
        assert_eq!(o.command("r"), Some(Reverse));
    }
    o.bind(Reverse, "z").unwrap();
    o.bind(Spread, "r").unwrap();
    assert!(o.bind(Next, "z").is_err());
    o.clear_binding(Spread);
    assert!(o.bind_side(0, Tools).is_err());
    o.side_actions[0] = None;
    assert!(o.bind_side(0, Next).is_err());
    assert!(o.bind_side(2, Tools).is_err());
    o.bind_side(0, Tools).unwrap();
    let mut after: ReaderOptions =
        serde_json::from_slice(&serde_json::to_vec(&o).unwrap()).unwrap();
    assert_eq!(after.command("z"), Some(Reverse));
    assert_eq!(after.command("r"), None);
    assert_eq!(after.command("s"), None);
    assert_eq!(after.side_actions, [Some(Tools), Some(Next)]);
    after.reset_bindings();
    assert_eq!(after.command("r"), Some(Reverse));
    assert_eq!(after.command("s"), Some(Spread));
    assert_eq!(after.command("z"), None);
    assert_eq!(after.side_actions, [Some(Previous), Some(Next)]);
    assert_eq!(after.wheel_scale(), 1.5);
}

#[test]
fn online_and_local_prefetch_stop_at_either_budget_and_never_run_when_disabled() {
    let mut o = ReaderOptions::default();
    o.online_screens = 1;
    o.local_screens = 3;
    o.preload_online = 2;
    o.preload_local = 4;
    assert!(o.can_preload(false, 1, 599., 600.));
    assert!(!o.can_preload(false, 1, 600., 600.));
    assert!(!o.can_preload(false, 2, 200., 600.));
    assert!(o.can_preload(true, 3, 1799., 600.));
    assert!(!o.can_preload(true, 3, 1800., 600.));
    assert!(!o.can_preload(true, 4, 0., 600.));
    o.local_screens = 0;
    o.preload_online = 0;
    assert!(!o.can_preload(true, 0, 0., 600.));
    assert!(!o.can_preload(false, 0, 0., 600.));
}

#[test]
fn legacy_limits_become_kib_and_use_the_selected_pages_encoded_size() {
    let mut o: ReaderOptions = serde_json::from_str(r#"{"max_mib":2}"#).unwrap();
    assert_eq!(o.limit.max_kib, 2048);
    assert!(!o.limit.exceeded(2 * 1024 * 1024));
    assert!(o.limit.exceeded(2 * 1024 * 1024 + 1));
    o.limit.max_kib = 129;
    let json = serde_json::to_string(&o).unwrap();
    assert!(!json.contains("max_mib"));
    let mut restored: ReaderOptions = serde_json::from_str(&json).unwrap();
    assert!(!restored.limit.exceeded(129 * 1024));
    assert!(restored.limit.exceeded(129 * 1024 + 1));
    restored.limit.max_kib = 0;
    assert!(!restored.limit.exceeded(usize::MAX));
}

#[test]
fn scrolling_and_reduced_motion_override_only_their_own_controls() {
    let mut o = ReaderOptions::default();
    o.scroll_down = BarRule::Hide;
    o.scroll_up = BarRule::Show;
    assert_eq!(o.bar_visibility(30.), Some(false));
    assert_eq!(o.bar_visibility(-30.), Some(true));
    assert_eq!(o.bar_visibility(0.), None);
    o.scroll_down = BarRule::Keep;
    assert_eq!(o.bar_visibility(5.), None);
    o.page_animation = PageAnimation::Flip;
    assert_eq!(o.turn_animation(false), PageAnimation::Off);
    assert_eq!(o.turn_animation(true), PageAnimation::Flip);
    o.page_animation = PageAnimation::Off;
    assert_eq!(o.turn_animation(true), PageAnimation::Off);
    assert!(!o.auto_enlarge);
    assert_eq!(o.scaled_size((300, 450), (600., 900.)), (300., 450.));
    o.auto_enlarge = true;
    assert_eq!(o.scaled_size((300, 450), (600., 900.)), (600., 900.));
}

#[test]
fn numbered_stops_and_typed_jumps_never_synthesize_a_page() {
    assert!(page_stops(1, 0).is_empty());
    assert_eq!(page_stops(1, 3), [1, 2, 3]);
    assert_eq!(page_stops(10, 30), [6, 7, 8, 9, 10, 11, 12, 13, 14]);
    assert_eq!(page_stops(usize::MAX, usize::MAX).last(), Some(&usize::MAX));
    for bad in ["", "1.5", "0", "-1", "31", "1e2", "+6"] {
        assert_eq!(read_number(bad, 30), None);
    }
    assert_eq!(read_number(" 30 ", 30), Some(30));
    assert_eq!(read_number("1", 0), None);
}
