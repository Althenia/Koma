use koma_domain::Site;
use koma_provider::usage::*;

#[test]
fn profile_choices_are_host_specific_and_show_only_returned_settings() {
    let raw = r#"<form id=profile_form><select><option value=1>Default</option><option value=7 selected>Desk &amp; tablet</option></select></form><div class=optouter><label><input type=radio checked> Minimal+</label></div><input id=tl_1 checked><div id=tssel><div><label><input checked>Medium</label></div></div><div id=trsel><div><label><input checked>6</label></div></div>"#;
    for host in [Site::Eh, Site::Ex] {
        let settings = Profiles::parse(host, raw).unwrap();
        assert_eq!(settings.site, host);
        assert_eq!(settings.active, 7);
        assert_eq!(settings.names[1], (7, "Desk & tablet".to_owned()));
        assert_eq!(settings.layout.as_deref(), Some("Minimal+"));
        assert_eq!(settings.japanese, Some(true));
        assert_eq!(settings.thumbnail.as_deref(), Some("Medium"));
        assert_eq!(settings.rows, Some(6));
        assert!(Profiles::parse(host, &raw.replace("value=7", "value=1")).is_err());
        assert!(Profiles::parse(host, &raw.replace(" selected", "")).is_err());
    }
    assert!(Profiles::parse(Site::Nh, raw).is_err());
    assert!(Profiles::parse(Site::Local, raw).is_err());
    assert!(Profiles::parse(Site::Ex, "Access denied").is_err());
}

#[test]
fn applying_an_advertised_profile_changes_only_that_members_site_cookie() {
    let offered=Profiles::parse(Site::Eh,"<form id=profile_form><select><option value=1 selected>Default</option><option value=7>Desktop</option></select></form>").unwrap();
    let member = "ipb_member_id=42";
    let mut choices = ProfileChoices::default();
    assert!(choices.select(&offered, 42, 8).is_err());
    assert_eq!(choices.cookie(Site::Eh, member.into()), member);
    choices.select(&offered, 42, 7).unwrap();
    assert_eq!(
        choices.cookie(Site::Eh, member.into()),
        "ipb_member_id=42; sp=7"
    );
    assert_eq!(choices.cookie(Site::Ex, member.into()), member);
    assert_eq!(
        choices.cookie(Site::Eh, "ipb_member_id=43".into()),
        "ipb_member_id=43"
    );
    assert_eq!(choices.cookie(Site::Nh, member.into()), member);
    choices.clear();
    assert_eq!(choices.cookie(Site::Eh, member.into()), member);
}

#[test]
fn quota_preview_distinguishes_no_reset_rights_no_price_and_exhaustion() {
    let raw = r#"<div class=stuffbox><section class=homebox><h2>Image Limits</h2><p>You have used <strong>4,998</strong><span> of </span><strong>5,000</strong> images.</p><p>Reset costs <strong>240</strong> GP.</p><form><p><input value="Reset Quota"></p></form></section></div>"#;
    let q = Quota::parse(raw).unwrap();
    assert_eq!(
        (q.used, q.limit, q.remaining(), q.reset_gp),
        (4998, 5000, 2, Some(240))
    );
    let over = Quota::parse(&raw.replace("4,998", "5,024")).unwrap();
    assert_eq!(over.remaining(), 0);
    assert_eq!(
        Quota::parse(&raw.replace("Reset Quota", "Unavailable"))
            .unwrap()
            .reset_gp,
        None
    );
    assert_eq!(
        Quota::parse(&raw.replace("240", "unknown"))
            .unwrap()
            .reset_gp,
        None
    );
    assert_eq!(
        Quota::parse(&raw.replace("240", "0")).unwrap().reset_gp,
        Some(0)
    );
    assert!(Quota::parse(&raw.replace("4,998", "4,98")).is_err());
    assert!(Quota::parse(&raw.replace("5,000", "0")).is_err());
    assert!(
        Quota::parse("<div class=stuffbox><div class=homebox>Donor access required</div></div>")
            .is_err()
    );
    assert!(Quota::parse("Sign in").is_err());
}

#[test]
fn balances_ignore_market_quotes_and_keep_partial_and_zero_balances() {
    let raw = "<p>Buy 999 GP</p><div><form id=buyform></form></div><p>Available: 1,023 Credits</p><div><form id=sellform></form></div><p>You have 420k GP</p>";
    let amounts = Balances::parse(raw).unwrap();
    assert_eq!(amounts.credits.as_deref(), Some("1,023"));
    assert_eq!(amounts.gp.as_deref(), Some("420k"));
    let partial = Balances::parse(&raw.replace("1,023 Credits", "pending")).unwrap();
    assert_eq!(partial.credits, None);
    assert_eq!(partial.gp, amounts.gp);
    assert_eq!(
        hath("<div class=stuffbox><div><p>You currently have 0 Hath</p></div></div>").unwrap(),
        "0"
    );
    assert_eq!(
        hath("<div class=stuffbox><div><p>You currently have 1,234.56 Hath</p></div></div>")
            .unwrap(),
        "1,234.56"
    );
    assert!(Balances::parse("Rate: 1,000 GP for 2 Credits").is_err());
    assert!(hath("Buy 100 Hath").is_err());
}

#[test]
fn nhentai_profile_never_formats_private_session_or_email_fields() {
    let profile=nh_profile(r#"{"id":42,"username":"Ink","theme":"black","email":"hidden@example.invalid","permissions":["read"]}"#).unwrap();
    assert_eq!(profile, "Ink · black");
    assert!(nh_profile(r#"{"id":0,"username":"Ink"}"#).is_err());
    assert!(nh_profile(r#"{"detail":"Sign in"}"#).is_err());
}

#[test]
fn reminders_are_opt_in_independent_and_deduplicated_after_restart() {
    let raw = r#"<div id=eventpane><div><p>Dawn</p><p>You gain 100 Credits &amp; 2 Hath!</p><a href="https://hentaiverse.org/?s=Battle&amp;encounter=3">Battle</a></div></div>"#;
    let news = Events::parse(raw).unwrap();
    assert_eq!(news.dawn.as_deref(), Some("You gain 100 Credits & 2 Hath!"));
    assert_eq!(
        news.encounter.as_deref(),
        Some("https://hentaiverse.org/?s=Battle&encounter=3")
    );
    assert_eq!(news.reminders(40, (false, false), (0, 0)), (None, (0, 0)));
    let (message, first) = news.reminders(40, (true, false), (0, 0));
    assert_eq!(message, Some("Dawn of a new day"));
    assert_eq!(first.1, 0);
    let (message, both) = news.reminders(40, (true, true), first);
    assert_eq!(message, Some("HentaiVerse encounter available"));
    let again = Events::parse(raw).unwrap();
    assert_eq!(again.reminders(40, (true, true), both), (None, both));
    assert_eq!(
        again.reminders(41, (true, false), both).0,
        Some("Dawn of a new day")
    );
    let next = Events::parse(&raw.replace("encounter=3", "encounter=4")).unwrap();
    assert!(next.reminders(40, (false, true), both).0.is_some());
    let empty = Events::parse("<div id=news></div>").unwrap();
    assert_eq!(empty.reminders(40, (true, true), both), (None, both));
    assert!(Events::parse("<html>Login required</html>").is_err());
    for host in [
        "hentaiverse.org.example",
        "hentaiverse.org@other.invalid",
        "hentaiverse.org:9090",
        "user@hentaiverse.org",
    ] {
        assert!(
            Events::parse(&raw.replace("hentaiverse.org", host))
                .unwrap()
                .encounter
                .is_none()
        );
    }
}
