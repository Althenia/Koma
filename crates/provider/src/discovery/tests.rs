use super::*;
use crate::network_contract::{respond, sent, sign_in_to_exhentai};

#[test]
fn private_terms_and_local_aliases_never_reach_suggestions_or_feeds() {
    for site in Site::ALL {
        for text in [
            "local:sky",
            "public -PRIVATE:sky",
            "favnote:\"secret\"",
            "-local : sky",
            "note:sky",
        ] {
            assert!(suggest(site, text).is_err());
            let q = Query {
                text: text.into(),
                ..Default::default()
            };
            assert!(search(site, &q).is_err());
            assert!(
                crate::advanced::compile(site, Feed::Newest, &q, &Advanced::default()).is_err()
            );
        }
        let mut q = Query::default();
        q.add(Tag::new("private", "sky"), false);
        assert!(search(site, &q).is_err());
    }
    assert!(sent().is_empty());
}

#[test]
fn locale_caches_are_separate_and_do_not_rewrite_artist_aliases() -> Result<()> {
    for locale in ["en-US", "zh-Hans"] {
        respond(200, r#"[{"type":"artist","name":"JP","id":42}]"#);
        for _ in 0..2 {
            assert_eq!(
                suggest_localized(Site::Nh, "artist:jp", locale)?,
                [Tag::new("artist", "jp")]
            );
        }
    }
    let requests = sent();
    assert_eq!(requests.len(), 2);
    assert_eq!(
        serde_json::from_slice::<Value>(requests[0].body())?["query"],
        "jp"
    );
    Ok(())
}

#[test]
fn browsing_and_resolving_tags_preserves_type_id_slug_and_aliases() -> Result<()> {
    for slug in ["..", "a/b", "%2e", "?page=3", ""] {
        assert!(nh_tag_slug("artist", slug).is_err());
    }
    assert!(nh_tags("local", 1, false).is_err());
    assert!(nh_tags("artist", 0, true).is_err());
    assert!(sent().is_empty());
    respond(
        200,
        r#"{"image_servers":["https://i.nhentai.net"],"thumb_servers":["https://t.nhentai.net"],"announcement":{"message":"Notice"}}"#,
    );
    assert_eq!(nh_config()?.announcement.as_deref(), Some("Notice"));
    let a =
        json!({"type":"artist","name":"Blue","slug":"blue","id":5,"count":4,"aliases":["Azure"]});
    let b = json!({"type":"group","name":"Blue","slug":"blue","id":6,"count":3});
    respond(
        200,
        json!({"result":[a],"num_pages":2,"total":35}).to_string(),
    );
    let list = nh_tags("artist", 1, true)?;
    assert_eq!(list.pages, 2);
    assert_eq!(list.tags[0].aliases, ["Azure"]);
    respond(200, b.to_string());
    let hit = nh_tag_slug("group", "blue")?;
    assert_eq!((hit.id, hit.tag.kind.as_str()), (6, "group"));
    respond(200, b.to_string());
    assert!(nh_tag_slug("artist", "blue").is_err());
    respond(200, a.to_string());
    assert!(nh_tag_slug("artist", "other").is_err());
    let requests = sent();
    assert_eq!(requests[0].uri().path(), "/api/v2/config");
    assert_eq!(requests[1].uri().path(), "/api/v2/tags/artist");
    assert_eq!(requests[2].uri().path(), "/api/v2/tags/group/blue");
    Ok(())
}

#[test]
fn invalid_token_in_first_batch_does_not_hide_later_valid_results() -> Result<()> {
    sign_in_to_exhentai();
    let rows = (1..=26)
        .map(|n| {
            format!(r#"<tr><td><a href="/g/{n}/abc/"><div class="glink">Coast</div></a></td></tr>"#)
        })
        .collect::<String>();
    respond(
        200,
        format!(
            r#"<p class="searchtext">Showing 1 - 26 of about 1,250 results</p><table>{rows}</table><a id="unext" href="/?next=26"></a>"#
        ),
    );
    respond(200, r#"{"gmetadata":[{"gid":1,"error":"Invalid token"}]}"#);
    respond(
        200,
        r#"{"gmetadata":[{"gid":26,"token":"abc","filecount":"3","title":"Coast","tags":[]}]}"#,
    );
    let page = crate::advanced::search_counted(
        Site::Ex,
        Feed::Newest,
        &Query::default(),
        None,
        &Advanced::default(),
    )?;
    assert_eq!(page.count, Some(ResultCount::Approximate(1250)));
    assert_eq!(page.paging.position, Some((1, 26)));
    assert_eq!(page.rows.len(), 1);
    assert_eq!(page.paging.next.as_deref(), Some("next=26"));
    assert_eq!(sent().len(), 3);
    Ok(())
}

#[test]
fn bad_token_response_isolated_without_replaying_other_batches() -> Result<()> {
    sign_in_to_exhentai();
    let rows = (1..=2)
        .map(|n| {
            format!(r#"<tr><td><a href="/g/{n}/abc/"><div class="glink">Blue</div></a></td></tr>"#)
        })
        .collect::<String>();
    respond(200, format!("<table>{rows}</table>"));
    respond(200, r#"{"error":"Invalid token"}"#);
    respond(200, r#"{"error":"Invalid token"}"#);
    respond(
        200,
        r#"{"gmetadata":[{"gid":2,"token":"abc","filecount":"2","title":"Blue","tags":[],"rating":"4.0"}]}"#,
    );
    let page = crate::advanced::search_counted(
        Site::Ex,
        Feed::Newest,
        &Query::default(),
        None,
        &Advanced {
            rating: Some(4),
            ..Default::default()
        },
    )?;
    assert_eq!(page.rows.len(), 1);
    assert_eq!(page.rows[0].url, "https://exhentai.org/g/2/abc/");
    assert_eq!(sent().len(), 4);
    Ok(())
}

#[test]
fn real_page_bounds_dates_and_board_links_are_not_inferred_from_loaded_rows() -> Result<()> {
    let q = Query::default();
    for date in [
        "seek=2025-02-29",
        "seek=2099-01-01",
        "seek=2026-04-31",
        "seek=2025-01-01&next=3",
        "next=3&seek=2025-01-01&seek=2025-01-02",
        "next=3&prev=4",
        "next=",
        "page=3",
    ] {
        assert!(search_page(Site::Ex, &q, Some(date)).is_err());
    }
    assert!(feed_page(Site::Nh, Feed::Favorites, &q, Some("100001")).is_err());
    assert!(sent().is_empty());
    sign_in_to_exhentai();
    respond(200, "<p>No hits found</p>");
    search_page(Site::Ex, &q, Some("next=9&seek=2024-02-29"))?;
    let links = r#"<table class=ptt><tr><td><a href='/toplist.php?tl=15&amp;p=3'>4</a></td><td><a href='/toplist.php?tl=13&amp;p=4'>5</a></td><td><a href='https://other.invalid/toplist.php?tl=15&amp;p=5'>6</a></td><td><a href='/toplist.php?tl=15&amp;p=1'>Next</a></td></tr></table>"#;
    respond(200, format!("<p>No hits found</p>{links}"));
    let page =
        crate::advanced::search_counted(Site::Ex, Feed::RankDay, &q, None, &Advanced::default())?;
    assert_eq!(page.paging.numbered, Some((1, 4)));
    assert_eq!(page.paging.next.as_deref(), Some("2"));
    assert_eq!(page.paging.last.as_deref(), Some("4"));
    respond(
        200,
        r#"{"num_pages":2,"per_page":25,"total":26,"result":[]}"#,
    );
    assert!(search_page(Site::Nh, &q, Some("3")).is_err());
    let req = sent();
    assert_eq!(req[0].uri().query(), Some("next=9&seek=2024-02-29"));
    Ok(())
}

#[test]
fn missing_tag_ids_keep_their_positions_and_cannot_satisfy_exclusions() -> Result<()> {
    let row = json!({"id":75,"english_title":"Blue","thumbnail":"galleries/75/thumb.png","num_pages":3,"tag_ids":[42,7,44]});
    let listing = json!({"num_pages":4,"per_page":25,"total":76,"result":[row]});
    let tags = json!([{"id":44,"name":"Blue","type":"group","slug":"blue","count":3},{"id":42,"name":"Blue","type":"artist","slug":"blue","count":2,"aliases":["Azure"]}]);
    respond(200, listing.to_string());
    respond(200, tags.to_string());
    let mut q = Query::default();
    q.add(Tag::new("language", "japanese"), true);
    assert!(search_page(Site::Nh, &q, Some("4")).is_err());
    respond(200, listing.to_string());
    respond(200, tags.to_string());
    respond(
        200,
        r#"{"thumb_servers":["https://t.nhentai.net"],"image_servers":["https://i.nhentai.net"]}"#,
    );
    let page = crate::advanced::search_counted(
        Site::Nh,
        Feed::Newest,
        &Query::default(),
        Some("4"),
        &Advanced::default(),
    )?;
    assert_eq!(page.paging.numbered, Some((4, 4)));
    assert_eq!(page.paging.position, Some((76, 76)));
    assert_eq!(
        page.rows[0].tags,
        [Tag::new("artist", "Blue"), Tag::new("group", "Blue")]
    );
    let tags = &page.gallery_tags[&page.rows[0].url];
    assert_eq!(tags[0].1.as_ref().unwrap().aliases, ["Azure"]);
    assert_eq!(tags[1].0, 7);
    assert!(tags[1].1.is_none());
    assert_eq!(tags[2].1.as_ref().unwrap().tag.kind, "group");
    assert_eq!(sent().len(), 5);
    Ok(())
}

#[test]
fn invalid_service_config_blocks_discovery_before_the_query_is_disclosed() -> Result<()> {
    respond(
        200,
        r#"{"thumb_servers":[],"image_servers":["https://other.invalid"]}"#,
    );
    let q = Query {
        text: "blue".into(),
        ..Default::default()
    };
    assert!(discover(Site::Nh, Feed::Newest, &q, None, &Advanced::default()).is_err());
    let requests = sent();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].uri().path(), "/api/v2/config");
    Ok(())
}

#[test]
fn config_supplies_authorized_media_roots_but_never_substitutes_for_auth() -> Result<()> {
    respond(
        200,
        r#"{"image_servers":["https://i.nhentai.net"],"thumb_servers":["https://t.nhentai.net"],"announcement":{"message":"Maintenance"}}"#,
    );
    respond(
        200,
        r#"{"num_pages":1,"result":[{"id":75,"english_title":"Blue","thumbnail":"galleries/75/thumb.png","num_pages":3,"tag_ids":[]}]}"#,
    );
    let q = Query::default();
    let page = discover(Site::Nh, Feed::Newest, &q, None, &Advanced::default())?;
    assert_eq!(page.announcement.as_deref(), Some("Maintenance"));
    assert_eq!(
        page.rows[0].cover,
        "https://t.nhentai.net/galleries/75/thumb.png"
    );
    assert!(discover(Site::Nh, Feed::Favorites, &q, None, &Advanced::default()).is_err());
    let req = sent();
    assert_eq!(req.len(), 2);
    assert_eq!(req[0].uri().path(), "/api/v2/config");
    assert_eq!(req[1].uri().path(), "/api/v2/galleries");
    Ok(())
}
