use koma_desktop::{magnet::copy_magnet, viewport::in_view};

#[test]
fn shown_takes_the_lines_on_screen_and_leaves_the_drawn_ones_around_them() {
    let drawn = [
        ("above", -98., 0.),
        ("cut at the top", -40., 58.),
        ("inside", 58., 156.),
        ("cut at the bottom", 156., 254.),
        ("below", 200., 298.),
    ];
    assert_eq!(
        in_view(drawn, 0., 200.).collect::<Vec<_>>(),
        ["cut at the top", "inside", "cut at the bottom"]
    );
    assert_eq!(in_view(drawn, 0., 0.).count(), 0);
}

#[test]
fn copying_a_magnet_puts_exactly_that_link_on_the_clipboard_and_says_so() {
    let link = "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567";
    for (taken, notice) in [
        (true, "Magnet copied. No client was started."),
        (false, "The clipboard is busy."),
    ] {
        let mut handed = vec![];
        let said = copy_magnet(
            link,
            |text| {
                handed.push(text.to_owned());
                taken
            },
            "The clipboard is busy.",
        );
        assert_eq!(handed, [link]);
        assert_eq!(said, notice);
    }
}
