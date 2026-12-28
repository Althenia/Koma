use super::*;
use std::cell::Cell;

fn home(price: &str, used: u64) -> String {
    format!(
        r#"<div class=stuffbox><section class=homebox><h2>Image Limits</h2><p>Used <strong>{used}</strong> of <strong>5,000</strong> images.</p><p>Reset costs <strong>{price}</strong> GP.</p><form action="/home.php" method=post><input name=reset_imagelimit value="Reset Quota"></form></section></div>"#
    )
}
fn quote() -> Report {
    let mut q = Quota::parse(&home("240", 4980)).unwrap();
    q.scope = Some(12);
    Report::Quota(q)
}

#[test]
fn changed_price_usage_permission_account_or_expired_confirmation_never_posts() {
    for raw in [
        home("241", 4980),
        home("240", 4981),
        home("240", 4980).replace("name=reset_imagelimit", "disabled"),
        home("240", 4980).replace("/home.php", "https://foreign.invalid"),
        home("unknown", 4980),
        home("240", 4980).replace("<strong>240</strong>", "1<strong>240</strong>"),
        home("240", 4980).replace("<form ", "<p>Reset costs <strong>99</strong> GP.</p><form "),
        home("240", 4980).replace("<input ", "<input type=hidden name=token value=123><input "),
    ] {
        let review = quote().review().unwrap();
        assert!(
            review
                .execute(
                    Instant::now(),
                    || Ok(12),
                    |_, _, body| {
                        assert!(body.is_none());
                        Ok(raw.clone())
                    }
                )
                .is_err()
        );
    }
    for (scope, delay) in [(13, 0), (12, 121)] {
        assert!(
            quote()
                .review()
                .unwrap()
                .execute(
                    Instant::now() + Duration::from_secs(delay),
                    || Ok(scope),
                    |_, _, _| panic!("stale confirmation used")
                )
                .is_err()
        );
    }
    let account = Cell::new(12);
    assert!(
        quote()
            .review()
            .unwrap()
            .execute(
                Instant::now(),
                || Ok(account.get()),
                |_, _, body| {
                    assert!(body.is_none());
                    account.set(42);
                    Ok(home("240", 4980))
                }
            )
            .is_err()
    );
}

#[test]
fn confirmed_reset_requires_fresh_quote_single_post_and_independent_readback() {
    for (timeout, unchanged) in [(false, false), (true, false), (false, true)] {
        let report = quote();
        let review = report.review().unwrap();
        assert!(review.description().contains("240 GP"));
        let replay = report.review().unwrap();
        let mut calls = 0;
        let result = review.execute(
            Instant::now(),
            || Ok(12),
            |site, path, body| {
                calls += 1;
                assert_eq!((site, path), (Site::Eh, "/home.php"));
                match calls {
                    1 => {
                        assert!(body.is_none());
                        Ok(home("240", 4980))
                    }
                    2 => {
                        assert_eq!(body, Some("reset_imagelimit=Reset+Quota"));
                        if timeout {
                            bail!("timeout");
                        }
                        Ok(String::new())
                    }
                    3 => {
                        assert!(body.is_none());
                        Ok(if unchanged {
                            home("240", 4980)
                        } else {
                            home("0", 0)
                        })
                    }
                    _ => panic!("duplicate request"),
                }
            },
        );
        assert_eq!(calls, if timeout { 2 } else { 3 });
        assert_eq!(result.is_ok(), !timeout && !unchanged);
        assert!(
            replay
                .execute(Instant::now(), || Ok(12), |_, _, _| panic!("reused quote"))
                .is_err()
        );
    }
}

#[test]
fn only_advertised_creation_and_new_profile_are_accepted() {
    let raw = r#"<form id=profile_form method=post action=/uconfig.php><select name=profile_set><option value=1 selected>Default</option></select><input name=profile_name><button name=profile_action value=create>Create</button></form>"#;
    let parse = |html: &str| {
        let mut p = Profiles::parse(Site::Ex, html).unwrap();
        p.scope = Some(9);
        Report::Profiles(p)
    };
    assert!(
        parse(&raw.replace("value=create", "disabled"))
            .review()
            .is_none()
    );
    assert!(parse(&raw.replace("Default", "Koma")).review().is_none());
    let mut sent = false;
    let result = parse(raw).review().unwrap().execute(
        Instant::now(),
        || Ok(9),
        |host, path, body| {
            assert_eq!((host, path), (Site::Ex, "/uconfig.php"));
            if let Some(form) = body {
                assert!(!sent);
                sent = true;
                assert_eq!(
                    form,
                    "profile_action=create&profile_name=Koma&profile_set=616"
                );
                Ok(String::new())
            } else if sent {
                Ok(raw.replace("</select>", "<option value=2>Koma</option></select>"))
            } else {
                Ok(raw.into())
            }
        },
    );
    assert!(matches!(result,Ok(Report::Profiles(p)) if p.names.len()==2));
}

#[test]
fn identity_is_bound_to_the_session_and_avatar_origin() {
    let raw = r#"<div class=home><b><a href='/index.php?showuser=7'>Ink</a></b></div><div id=profilename>Ink</div><div></div><div><img src='https://forums.e-hentai.org/uploads/av-7.png'></div>"#;
    assert!(forum_identity(raw, 8).is_err());
    let (name, image) = forum_identity(raw, 7).unwrap();
    assert_eq!(name, "Ink");
    assert_eq!(
        image.as_deref(),
        Some("https://forums.e-hentai.org/uploads/av-7.png")
    );
    for url in [
        "https://foreign.invalid/avatars/a.png",
        "https://nhentai.net@foreign.invalid/avatars/a.png",
        "https://nhentai.net/avatars/a.png?token=hidden",
        "https://nhentai.net/api/v2/user",
        "http://nhentai.net/avatars/a.png",
    ] {
        assert!(avatar_url(Site::Nh, url).is_none());
    }
    assert!(avatar_url(Site::Nh, "https://i.nhentai.net/avatars/a.png").is_some());
    assert!(nh_profile(r#"{"id":1,"username":"hidden@example.invalid"}"#).is_err());
}

#[test]
fn schedule_reopens_at_due_time_and_skips_missed_intervals_without_bursts() {
    assert_eq!(next_notice(1000, 0, None), None);
    assert_eq!(next_notice(1000, 0, Some(2)), None);
    assert_eq!(next_notice(1000, 0, Some(5)), Some(0));
    assert_eq!(next_notice(1100, 1000, Some(5)), Some(200));
    assert_eq!(next_notice(1300, 1000, Some(5)), Some(0));
    assert_eq!(next_notice(18000, 1300, Some(5)), Some(0));
    assert_eq!(next_notice(18000, 18000, Some(5)), Some(300));
    assert_eq!(next_notice(100, 200, Some(5)), Some(300));
}

#[test]
fn no_images_does_not_request_an_avatar_even_when_provided() {
    let url = "https://i.nhentai.net/avatars/ink.png";
    assert!(avatar_bytes(Some(url), true, |_| panic!("unexpected avatar request")).is_none());
    assert!(avatar_bytes(None, false, |_| panic!("missing avatar requested")).is_none());
    assert_eq!(
        avatar_bytes(Some(url), false, |_| Ok(vec![1, 2])),
        Some(vec![1, 2])
    );
}
