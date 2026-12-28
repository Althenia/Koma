use koma_domain::{Gallery, Site};
use koma_provider::community::*;

fn book(site: Site) -> Gallery {
    Gallery {
        site,
        url: format!(
            "https://{}/g/42/{}",
            site.host(),
            if site == Site::Nh { "" } else { "0123456789/" }
        ),
        title: "Fixture".into(),
        cover: String::new(),
        tags: vec![],
        pages: 1,
    }
}

#[test]
fn discussion_keeps_provider_ids_edits_votes_and_only_safe_links() {
    let raw = r#"<div id=cdiv><div class=c1><div class=c2><div class=c3>Posted on 1 May by: <a>A &amp; B</a></div><div class='c4 nosel'><a>Edit</a></div><div class='c5 nosel'><span>-2</span></div></div><div class=c6 id=comment_71>One<br>two<a href='javascript:alert(1)'>.</a><a href='https://e-hentai.org/g/42/0123456789/'>here</a></div><div class=c7>+1, -3</div><div class=c8>Edited <strong>2 May</strong></div></div></div>"#;
    for site in [Site::Eh, Site::Ex] {
        let page = Discussion::parse(&book(site), 1, raw).unwrap();
        let c = &page.comments[0];
        assert_eq!((c.id, c.score, c.own), (71, Some(-2), true));
        assert_eq!(c.author, "A & B");
        assert_eq!(c.body, "One\ntwo.here");
        assert_eq!(c.votes, "+1, -3");
        assert!(c.when.contains("2 May"));
        assert_eq!(c.links, ["https://e-hentai.org/g/42/0123456789/"]);
        assert!(
            Discussion::parse(&book(site), 1, "<div id=cdiv></div>")
                .unwrap()
                .comments
                .is_empty()
        );
        assert!(Discussion::parse(&book(site), 1, "Sign in").is_err());
        assert!(Discussion::parse(&book(site), 1, &raw.replace("comment_71", "missing")).is_err());
    }
}

#[test]
fn paged_comments_do_not_fabricate_scores_or_mix_galleries() {
    let g = book(Site::Nh);
    let raw = r#"{"result":[{"gallery_id":42,"id":91,"poster":{"id":6,"username":"River"},"post_date":12345,"body":"A & B"}],"num_pages":3,"total":57}"#;
    let d = Discussion::parse(&g, 2, raw).unwrap();
    assert_eq!((d.pages, d.total), (3, Some(57)));
    let c = &d.comments[0];
    assert_eq!((c.id, c.score, c.own), (91, None, false));
    assert_eq!(c.body, "A & B");
    assert_eq!(c.author, "River");
    assert_eq!(c.when, "Thu, 01 Jan 1970 03:25:45 GMT");
    assert!(Discussion::parse(&g, 1, &raw.replace("42", "43")).is_err());
    assert!(Discussion::parse(&g, 0, raw).is_err());
    assert!(Discussion::parse(&g, 1, "{}").is_err());
    assert!(Discussion::parse(&book(Site::Local), 1, raw).is_err());
    let mut forged = g;
    forged.url = "https://nhentai.net.example/g/42/".into();
    assert!(Discussion::parse(&forged, 1, raw).is_err());
}

#[test]
fn server_favorites_use_server_evidence_not_the_selected_default() {
    let popup = "<div id=galpop><div class=nosel><div><input name=favcat type=radio value=0 checked><div></div><div></div><div></div><div>Read</div></div></div><textarea name=favnote>昼 &amp; 夜</textarea></div>";
    let saved=Favorite::parse(Site::Eh,popup,"<div id=fav><div class=i style='background-position:0px -2px'></div><a id=favoritelink>Read</a></div>").unwrap();
    assert_eq!(saved.category, Some(0));
    assert_eq!(saved.note, "昼 & 夜");
    assert_eq!(saved.names, ["Read"]);
    assert_eq!(
        Favorite::parse(
            Site::Ex,
            popup,
            "<div id=fav><a id=favoritelink>Add to Favorites</a></div>"
        )
        .unwrap()
        .category,
        None
    );
    assert!(Favorite::parse(Site::Eh, popup, "Access denied").is_err());
    assert!(Favorite::parse(Site::Nh, r#"{"num_favorites":3}"#, " ").is_err());
    assert_eq!(
        Favorite::parse(Site::Nh, r#"{"favorited":false,"num_favorites":3}"#, " ")
            .unwrap()
            .category,
        None
    );
    assert_eq!(
        Favorite::parse(Site::Nh, r#"{"favorited":true}"#, " ")
            .unwrap()
            .category,
        Some(0)
    );
}

#[test]
fn comment_limits_and_provider_boundaries_apply_before_submission() {
    assert!(validate_comment(Site::Eh, "  a ").is_err());
    assert!(validate_comment(Site::Ex, "abc").is_ok());
    assert!(validate_comment(Site::Nh, "123456789").is_err());
    assert!(validate_comment(Site::Nh, "1234567890").is_ok());
    assert!(validate_comment(Site::Nh, &"界".repeat(1000)).is_ok());
    assert!(validate_comment(Site::Nh, &"界".repeat(1001)).is_err());
    assert!(validate_comment(Site::Local, "1234567890").is_err());
}

#[test]
fn account_tags_preserve_types_and_distinguish_corruption_from_empty() {
    let tags=parse_blacklist(r#"{"count":2,"tags":[{"id":7,"type":"artist","name":"ink"},{"id":8,"type":"group","name":"ink"}]}"#).unwrap();
    assert_eq!(tags[0], (7, "artist:ink".into()));
    assert_eq!(tags[1], (8, "group:ink".into()));
    assert!(parse_blacklist(r#"{"count":1,"tags":[]}"#).is_err());
    assert!(
        parse_blacklist(r#"{"count":0,"tags":[]}"#)
            .unwrap()
            .is_empty()
    );
    let set=TagSet::parse("<div id=tagset_outer><select><option value=1>Books</option></select></div><input id=tagset_enable checked><div id=usertags_outer><div id=usertag_17><div id=tagpreview_17 title='artist:ink'></div><input id=tagwatch_17 checked><input id=tagweight_17 value=15><input id=tagcolor_17 value=00ff00></div></div>").unwrap();
    assert!(set.enabled && set.tags[0].watch && !set.tags[0].hidden);
    assert_eq!(set.tags[0].weight, 15);
    assert_eq!(set.tags[0].color, "00ff00");
    assert!(TagSet::parse("Sign in").is_err());
}

#[test]
fn statistics_distinguish_visits_hits_and_private_ranking() {
    let stats=statistics("<div class=stuffbox><p><strong>1,234</strong></p></div><div id=graphs><div><table><tr></tr><tr></tr><tr></tr><tr><td class=stdk>Mon</td></tr><tr></tr><tr><td class=stdv>10</td></tr><tr></tr><tr><td class=stdv>4K</td></tr></table></div></div>").unwrap();
    assert!(stats.iter().any(|s| s.contains("1,234")));
    assert!(
        stats.iter().any(|s| s.contains("Mon")
            && s.contains("10 visits")
            && s.contains("4K image accesses"))
    );
    assert!(stats.iter().any(|s| s.contains("Rank unavailable")));
    assert!(statistics("Access denied").is_err());
}

#[test]
fn posted_comment_needs_a_new_authorized_record_and_edits_keep_the_id() {
    let g = book(Site::Eh);
    let html = |id: u32, body: &str, action: &str| {
        Discussion::parse(&g,1,&format!("<div id=cdiv><div class=c1><div class=c4><a>{action}</a></div><div class=c6 id=comment_{id}>{body}</div></div></div>")).unwrap()
    };
    let before = html(5, "Original", "Edit");
    assert!(!before.confirms(&before, None, "Original"));
    assert!(!html(6, "Original", "Vote").confirms(&before, None, "Original"));
    assert!(html(6, "Original", "Edit").confirms(&before, None, "Original"));
    assert!(!html(6, "Changed", "Edit").confirms(&before, Some(5), "Changed"));
    assert!(!before.confirms(&before, Some(5), "Changed"));
    assert!(html(5, "Changed", "Edit").confirms(&before, Some(5), "Changed"));
}

#[test]
fn provider_tag_status_comes_from_the_vote_link() {
    let View::Tags{rating,tags}=forum_tags("<div id=rating_label>Average: 4.5</div><div id=taglist><div id='td_artist:blue_ink'><a class=tup>blue ink</a></div><div id='td_group:echo'><a class=tdn>echo</a></div></div>").unwrap() else{panic!()};
    assert_eq!(rating, "Average: 4.5");
    assert_eq!(
        tags,
        vec![
            ("artist:blue ink".to_string(), 1),
            ("group:echo".to_string(), -1)
        ]
    );
    assert!(forum_tags("Unavailable").is_err());
}

#[test]
fn random_favorite_uses_only_a_positive_provider_id() {
    assert_eq!(
        random_favorite_link(r#"{"gallery_id":73}"#).unwrap(),
        "https://nhentai.net/g/73/"
    );
    assert!(random_favorite_link(r#"{"url":"https://example.org/"}"#).is_err());
    assert!(random_favorite_link(r#"{"id":0}"#).is_err());
}

#[test]
fn blacklist_ids_resolve_only_with_consistent_nhentai_records() {
    let gallery = book(Site::Nh);
    let list = r#"{"count":2,"tags":[{"id":7,"type":"artist","name":"ink"},{"id":42,"type":"tag","name":"paper"}]}"#;
    let tags = r#"{"id":42,"tags":[{"id":7,"type":"artist","name":"ink"},{"id":8,"type":"group","name":"ink"}]}"#;
    let View::Blacklist { blocked, available } =
        resolve_blacklist(&gallery, "[42,7]", list, tags).unwrap()
    else {
        panic!()
    };
    assert_eq!(
        blocked,
        [(7, "artist:ink".into()), (42, "tag:paper".into())]
    );
    assert_eq!(available, [(8, "group:ink".into())]);
    for ids in [
        "[7,7]",
        "[7]",
        "[7,42,43]",
        "[0,7]",
        "[7,8]",
        "[7,null]",
        r#"{"ids":[7,42]}"#,
    ] {
        assert!(resolve_blacklist(&gallery, ids, list, tags).is_err());
    }
    for foreign in [Site::Eh, Site::Ex, Site::Local] {
        assert!(resolve_blacklist(&book(foreign), "[42,7]", list, tags).is_err());
    }
    assert!(resolve_blacklist(&gallery, "[7,42]", list, &tags.replace("artist", "group")).is_err());
    assert!(resolve_blacklist(&gallery, "[7,42]", list, &tags.replace("42", "41")).is_err());
    assert!(resolve_blacklist(&gallery, "[7,42]", &list.replace("artist", "local"), tags).is_err());
    let View::Blacklist { blocked, available } =
        resolve_blacklist(&gallery, "[]", r#"{"count":0,"tags":[]}"#, tags).unwrap()
    else {
        panic!()
    };
    assert!(blocked.is_empty());
    assert_eq!(available.len(), 2);
}

#[test]
fn posting_stops_before_the_draft_leaves_on_challenge_denial_or_missing_identity() {
    let mut gallery = book(Site::Nh);
    gallery.url.push_str("?unexpected=1#extra");
    let draft = "A private draft";
    let discussion = Discussion::parse(&gallery, 1, r#"{"num_pages":0,"result":[]}"#).unwrap();
    let no_pow = r#"{"challenge":"","difficulty":0}"#;
    let no_captcha = r#"{"provider":"","site_key":""}"#;
    for (user, pow, captcha) in [
        (None, no_pow, no_captcha),
        (Some(0), no_pow, no_captcha),
        (
            Some(7),
            r#"{"difficulty":3,"challenge":"test"}"#,
            no_captcha,
        ),
        (
            Some(7),
            no_pow,
            r#"{"provider":"verify","site_key":"test"}"#,
        ),
        (Some(7), no_pow, "{}"),
        (Some(7), "{}", no_captcha),
        (
            Some(7),
            no_pow,
            r#"{"provider":"verify","site_key":"","captcha_required":true}"#,
        ),
    ] {
        let error = discussion
            .post_nh(&gallery, user, draft, pow, captcha, |_, _| {
                panic!("draft escaped")
            })
            .unwrap_err();
        assert!(!error.to_string().contains(draft));
    }
    assert!(
        discussion
            .post_nh(
                &gallery,
                Some(7),
                "short",
                no_pow,
                no_captcha,
                |_, _| panic!()
            )
            .is_err()
    );
    assert_eq!(comment_site(&gallery).unwrap(), "https://nhentai.net/g/42/");
    assert!(comment_site(&book(Site::Ex)).is_err());
    gallery.url = "https://nhentai.net.example.org/g/42/".into();
    assert!(comment_site(&gallery).is_err());
    assert!(
        discussion
            .post_nh(
                &gallery,
                Some(7),
                draft,
                no_pow,
                no_captcha,
                |_, _| panic!()
            )
            .is_err()
    );
}

#[test]
fn a_comment_is_sent_once_and_needs_a_new_matching_gallery_user_and_body() {
    let gallery = book(Site::Nh);
    let draft = "A long comment";
    let discussion=Discussion::parse(&gallery,1,r#"{"num_pages":1,"result":[{"id":5,"gallery_id":42,"poster":{"id":7,"username":"Me"},"body":"Already posted"}]}"#).unwrap();
    let no_pow = r#"{"difficulty":0,"challenge":""}"#;
    let no_captcha = r#"{"site_key":"","provider":""}"#;
    let response = r#"{"id":6,"gallery_id":42,"poster":{"id":7,"username":"Me"},"body":"A long comment","post_date":1234}"#;
    for (result, confirmed) in [
        (Ok(response.to_string()), true),
        (Ok(response.replace("42", "43")), false),
        (Ok(response.replace(":7,", ":8,")), false),
        (Ok(response.replace(":6,", ":5,")), false),
        (Ok(response.replace("long", "short")), false),
        (Ok(r#"{"error":"rejected"}"#.into()), false),
        (Err(anyhow::anyhow!("no confirmation")), false),
    ] {
        let mut sent = 0;
        let outcome = discussion.post_nh(
            &gallery,
            Some(7),
            draft,
            no_pow,
            no_captcha,
            |url, payload| {
                sent += 1;
                assert_eq!(url, "/api/v2/galleries/42/comments");
                assert_eq!(
                    payload,
                    serde_json::json!({"body":draft,"pow_challenge":"","pow_nonce":""})
                );
                result
            },
        );
        assert_eq!(sent, 1);
        assert_eq!(outcome.is_ok(), confirmed);
    }
    assert!(
        discussion
            .post_nh(
                &gallery,
                Some(7),
                "Already posted",
                no_pow,
                no_captcha,
                |_, _| panic!()
            )
            .is_err()
    );
}
