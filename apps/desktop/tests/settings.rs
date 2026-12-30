use koma_desktop::options::{Section, account_line, found, neighbor};

#[test]
fn settings_lists_the_eleven_pages_of_the_design_in_order() {
    assert_eq!(
        Section::ALL.map(Section::label),
        [
            "Sites and accounts",
            "Appearance",
            "Library",
            "Reading",
            "Downloads",
            "Enhancement",
            "Blocked",
            "Privacy and lock",
            "Network",
            "Storage and backup",
            "Updates and help",
        ]
    );
}

#[test]
fn searching_settings_finds_the_page_that_holds_them() {
    assert_eq!(found("  PROXY "), [Section::Network]);
    assert_eq!(found("backup"), [Section::Storage]);
    assert_eq!(found("nhentai"), [Section::Accounts]);
    assert_eq!(found("mosaic"), [Section::Enhancement]);
    assert_eq!(found(""), Section::ALL);
    assert!(found("zzzz").is_empty());
}

#[test]
fn the_account_says_plainly_whether_exhentai_opens() {
    assert_eq!(
        account_line(Some(true)),
        "With your E-Hentai account. ExHentai opens."
    );
    assert_eq!(
        account_line(Some(false)),
        "With your E-Hentai account. ExHentai does not open."
    );
    assert_eq!(
        account_line(None),
        "With your E-Hentai account. ExHentai is not checked yet."
    );
}

#[test]
fn a_stepper_moves_to_the_next_value_and_stops_at_the_ends() {
    let values = [0, 5, 15, 30];
    assert_eq!(neighbor(&values, 5, 1), 15);
    assert_eq!(neighbor(&values, 5, -1), 0);
    assert_eq!(neighbor(&values, 30, 1), 30);
    assert_eq!(neighbor(&values, 0, -1), 0);
    assert_eq!(neighbor(&values, 7, 1), 15);
    assert_eq!(neighbor(&values, 7, -1), 5);
}
