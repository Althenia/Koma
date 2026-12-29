use super::*;
use crate::network_contract::{respond, sent, sign_in_to_exhentai};
use std::time::{SystemTime, UNIX_EPOCH};

const DAY: u64 = 86_400;

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

fn listing(ids: &[u64], links: &str) -> String {
    let rows: String = ids
        .iter()
        .map(|id| {
            format!(
                r#"<tr><td><a href="/g/{id}/abc/"><div class="glink">Book {id}</div></a></td></tr>"#
            )
        })
        .collect();
    format!("<table>{rows}</table>{links}")
}

fn posted(books: &[(u64, u64)]) -> String {
    let books: Vec<_> = books
        .iter()
        .map(|(id, at)| {
            json!({"gid":id,"token":"abc","filecount":"5","title":"Book","posted":at.to_string(),"tags":[]})
        })
        .collect();
    json!({ "gmetadata": books }).to_string()
}

const LINKS: &str = r#"<a id="ufirst" href="https://exhentai.org/">First</a><a id="uprev" href="https://exhentai.org/?prev=90">Prev</a><a id="unext" href="https://exhentai.org/?next=50-2">Next</a><a id="ulast" href="https://exhentai.org/?prev=1">Last</a>"#;

#[test]
fn exhentai_pages_lead_to_first_previous_next_last_and_a_date() -> Result<()> {
    sign_in_to_exhentai();
    let q = Query::default();
    respond(200, listing(&[60], LINKS));
    respond(200, posted(&[(60, 1_700_000_000)]));
    let paging = search_page(Site::Ex, &q, Some("next=91"))?.paging;
    assert_eq!(paging.previous.as_deref(), Some("prev=90"));
    assert_eq!(paging.next.as_deref(), Some("next=50-2"));
    assert_eq!(paging.last.as_deref(), Some("prev=1"));
    assert!(paging.by_date && paging.numbered.is_none());
    assert_eq!(paging.at_page(2), None);
    assert_eq!(paging.at_date("2024-02-30"), None);
    let date = paging.at_date("2024-05-01").unwrap();
    for cursor in [paging.first.unwrap(), paging.last.unwrap(), date] {
        respond(200, "<p>No hits found</p>");
        search_page(Site::Ex, &q, Some(&cursor))?;
    }
    let visited: Vec<_> = sent()[2..]
        .iter()
        .map(|request| request.uri().to_string())
        .collect();
    assert_eq!(
        visited,
        [
            "https://exhentai.org/",
            "https://exhentai.org/?prev=1",
            "https://exhentai.org/?next=50-2&seek=2024-05-01"
        ]
    );
    Ok(())
}

#[test]
fn gallery_paging_keeps_relative_and_lower_links_without_accepting_other_hosts() -> Result<()> {
    sign_in_to_exhentai();
    for (links, next) in [
        (
            r#"<a id="unext" href="?f_cats=767&amp;next=9-7"></a>"#,
            Some("next=9-7"),
        ),
        (r#"<a id="dnext" href="/?next=8"></a>"#, Some("next=8")),
        (
            r#"<a id="unext" href="https://foreign.invalid/?next=8"></a>"#,
            None,
        ),
        (r#"<a id="dnext" href="?next=8%26extra%3D1"></a>"#, None),
    ] {
        respond(200, listing(&[9], links));
        respond(200, posted(&[(9, 1_700_000_000)]));
        let page = search_page(Site::Ex, &Query::default(), None)?;
        assert_eq!(page.paging.next.as_deref(), next);
        assert_eq!(sent().len(), 2);
    }
    Ok(())
}

#[test]
fn a_page_without_links_leads_nowhere() -> Result<()> {
    sign_in_to_exhentai();
    respond(200, listing(&[60], r#"<span id="unext">Next</span>"#));
    respond(200, posted(&[(60, 1_700_000_000)]));
    assert_eq!(
        search_page(Site::Ex, &Query::default(), None)?.paging,
        Paging::default()
    );
    sent();
    Ok(())
}

#[test]
fn exhentai_favorites_return_their_lists_and_the_dates_on_the_page() -> Result<()> {
    sign_in_to_exhentai();
    let lists = r#"<div class="nosel"><div class="fp"><div>1,204</div><div class="i"></div><div>Night reads</div></div><div class="fp fps"><div>0</div><div class="i"></div><div>Favorites 1</div></div><div class="fp">Show All Favorites</div></div>"#;
    respond(
        200,
        listing(
            &[4, 5],
            &format!("{lists}<a id=\"unext\" href=\"/favorites.php?next=4-1700000000\"></a>"),
        ),
    );
    respond(200, posted(&[(4, 1_600_000_000), (5, 1_500_000_000)]));
    let page = feed_page(Site::Ex, Feed::Favorites, &Query::default(), None)?;
    assert_eq!(
        page.lists,
        [
            ("Night reads".to_owned(), 1204),
            ("Favorites 1".to_owned(), 0)
        ]
    );
    assert_eq!(page.added, Some((1_500_000_000, 1_600_000_000)));
    assert_eq!(page.paging.next.as_deref(), Some("next=4-1700000000"));
    assert_eq!(sent()[0].uri(), "https://exhentai.org/favorites.php");
    Ok(())
}

#[test]
fn exhentai_books_carry_their_rating_and_upload_date() -> Result<()> {
    sign_in_to_exhentai();
    respond(200, listing(&[6, 7, 8], ""));
    let book = |id: u64, rating: serde_json::Value, posted: serde_json::Value| json!({"gid":id,"token":"abc","filecount":"5","title":"Book","tags":[],"rating":rating,"posted":posted});
    respond(
        200,
        json!({"gmetadata":[
            book(6, json!("4.46"), json!("1600000000")),
            book(7, json!(3), json!(1_500_000_000)),
            book(8, json!("unknown"), json!(null)),
        ]})
        .to_string(),
    );
    let page = feed_page(Site::Ex, Feed::Favorites, &Query::default(), None)?;
    assert_eq!(page.rows.len(), 3);
    for (id, rating, added) in [
        (6, Some(446), Some(1_600_000_000)),
        (7, Some(300), Some(1_500_000_000)),
        (8, None, None),
    ] {
        assert_eq!(
            page.facts.get(&format!("https://exhentai.org/g/{id}/abc/")),
            Some(&Facts {
                rating,
                added,
                favorites: None,
            })
        );
    }
    sent();
    Ok(())
}

#[test]
fn nhentai_pages_are_numbers_with_a_first_and_a_last() -> Result<()> {
    let book = json!({"id":81,"english_title":"Coast","num_pages":4,"tag_ids":[],"thumbnail":"galleries/81/thumb.webp","upload_date":1_650_000_000,"num_favorites":1204});
    respond(
        200,
        json!({"num_pages":7,"per_page":25,"total":170,"result":[book]}).to_string(),
    );
    respond(
        200,
        r#"{"image_servers":["https://i.nhentai.net"],"thumb_servers":["https://t.nhentai.net"]}"#,
    );
    let page = search_page(Site::Nh, &Query::default(), Some("3"))?;
    assert_eq!(
        page.paging,
        Paging {
            first: Some("1".into()),
            previous: Some("2".into()),
            next: Some("4".into()),
            last: Some("7".into()),
            numbered: Some((3, 7)),
            position: Some((51, 51)),
            by_date: false,
        }
    );
    assert_eq!(page.added, Some((1_650_000_000, 1_650_000_000)));
    assert_eq!(
        page.facts.get("https://nhentai.net/g/81/"),
        Some(&Facts {
            rating: None,
            added: Some(1_650_000_000),
            favorites: Some(1204),
        })
    );
    assert_eq!(page.paging.at_page(7).as_deref(), Some("7"));
    assert_eq!(page.paging.at_page(0), None);
    assert_eq!(page.paging.at_page(8), None);
    assert_eq!(page.paging.at_date("2024-05-01"), None);
    sent();
    Ok(())
}

#[test]
fn older_books_start_at_their_date_and_newer_ones_are_left_out() -> Result<()> {
    sign_in_to_exhentai();
    let filters = Advanced {
        older: "30d".into(),
        ..Default::default()
    };
    let day = time::UtcDateTime::from_unix_timestamp((now() - 30 * DAY) as i64)?.date();
    respond(
        200,
        listing(&[99], r#"<a id="unext" href="/?next=99"></a>"#),
    );
    respond(200, listing(&[60, 59], LINKS));
    respond(
        200,
        posted(&[(60, now() - 2 * DAY), (59, now() - 40 * DAY)]),
    );
    let page = discover(Site::Ex, Feed::Newest, &Query::default(), None, &filters)?;
    assert_eq!(page.rows.len(), 1);
    assert_eq!(page.rows[0].url, "https://exhentai.org/g/59/abc/");
    assert_eq!((&page.paging.first, &page.paging.previous), (&None, &None));
    assert_eq!(page.paging.next.as_deref(), Some("next=50-2"));
    let requests = sent();
    assert_eq!(requests[0].uri(), "https://exhentai.org/");
    assert_eq!(
        requests[1].uri().to_string(),
        format!("https://exhentai.org/?next=99&seek={day}")
    );
    Ok(())
}

#[test]
fn newer_books_end_where_the_period_ends() -> Result<()> {
    sign_in_to_exhentai();
    let filters = Advanced {
        newer: "7d".into(),
        ..Default::default()
    };
    respond(200, listing(&[60, 59], LINKS));
    respond(200, posted(&[(60, now() - DAY), (59, now() - 10 * DAY)]));
    let page = discover(
        Site::Ex,
        Feed::Newest,
        &Query::default(),
        Some("next=61"),
        &filters,
    )?;
    assert_eq!(page.rows.len(), 1);
    assert_eq!(page.rows[0].url, "https://exhentai.org/g/60/abc/");
    assert_eq!((&page.paging.next, &page.paging.last), (&None, &None));
    assert_eq!(page.paging.previous.as_deref(), Some("prev=90"));
    sent();
    let reversed = Advanced {
        newer: "7d".into(),
        older: "30d".into(),
        ..Default::default()
    };
    let q = Query::default();
    assert!(discover(Site::Ex, Feed::Newest, &q, None, &reversed).is_err());
    assert!(discover(Site::Ex, Feed::Favorites, &q, None, &filters).is_err());
    assert!(sent().is_empty());
    Ok(())
}

#[test]
fn the_chosen_nhentai_server_comes_first_and_a_broken_one_is_replaced() -> Result<()> {
    respond(
        200,
        r#"{"image_servers":["https://i7.nhentai.net","https://i8.nhentai.net"],"thumb_servers":["https://t7.nhentai.net","https://t8.nhentai.net"]}"#,
    );
    let servers = nh_servers()?;
    assert_eq!(
        servers,
        ["https://i7.nhentai.net", "https://i8.nhentai.net"]
    );
    let path = |n: usize| format!("galleries/780/{n}.png");
    let pages: Vec<_> = (1..=3)
        .map(|n| json!({"number":n,"path":path(n)}))
        .collect();
    respond(
        200,
        json!({"id":780,"num_pages":3,"title":{"english":"Coast"},"cover":{"path":"galleries/780/cover.png"},"tags":[],"pages":pages})
            .to_string(),
    );
    let mut picture = Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(2, 1).write_to(&mut picture, image::ImageFormat::Png)?;
    let picture = picture.into_inner();
    let book = Gallery {
        site: Site::Nh,
        url: "https://nhentai.net/g/780/".into(),
        title: "Coast".into(),
        cover: String::new(),
        pages: 3,
        tags: vec![],
    };
    use_nh_server(Some(&servers[1]));
    respond(200, picture.clone());
    gallery::page(&book, 1)?;
    respond(503, "");
    respond(200, picture.clone());
    assert_eq!(gallery::page(&book, 2)?, picture);
    use_nh_server(None);
    respond(200, picture);
    gallery::page(&book, 3)?;
    let asked: Vec<_> = sent()[2..]
        .iter()
        .map(|request| request.uri().to_string())
        .collect();
    assert_eq!(
        asked,
        [
            format!("https://i8.nhentai.net/{}", path(1)),
            format!("https://i8.nhentai.net/{}", path(2)),
            format!("https://i7.nhentai.net/{}", path(2)),
            format!("https://i7.nhentai.net/{}", path(3)),
        ]
    );
    Ok(())
}
