use super::*;
use serde_json::json;
use std::{cell::RefCell, collections::VecDeque};
use ureq::{
    Body,
    http::{Request, Response},
};

#[derive(Default)]
struct Fixture {
    replies: VecDeque<Result<Response<Body>, ureq::Error>>,
    sent: Vec<Request<Vec<u8>>>,
    token: Value,
}

thread_local! {
    static PROVIDER: RefCell<Fixture> = RefCell::default();
}

pub(super) fn session(site: Site) -> Result<Value> {
    let token = PROVIDER.with_borrow(|f| f.token.clone());
    Ok(if account::header(site, &token).is_some() {
        token
    } else {
        Value::Null
    })
}

pub(crate) fn sign_in_to_exhentai() {
    PROVIDER.with_borrow_mut(|f| {
        f.token = json!({"cookie":"ipb_member_id=42; ipb_pass_hash=example; igneous=sample"})
    });
}

pub(super) fn refresh(_: Value) -> Result<()> {
    PROVIDER.with_borrow_mut(|f| f.token = json!({"access_token":"second"}));
    Ok(())
}

pub(super) fn send(_: &Agent, req: Request<Vec<u8>>) -> Result<Response<Body>, ureq::Error> {
    PROVIDER.with_borrow_mut(|f| {
        f.sent.push(req);
        f.replies.pop_front().expect("unexpected network request")
    })
}

pub(crate) fn respond(status: u16, data: impl Into<Vec<u8>>) {
    let mut reply = Response::builder().status(status);
    if status == 429 {
        reply = reply.header("Retry-After", "17");
    }
    PROVIDER.with_borrow_mut(|f| {
        f.replies
            .push_back(Ok(reply.body(Body::builder().data(data)).unwrap()))
    });
}

pub(crate) fn sent() -> Vec<Request<Vec<u8>>> {
    PROVIDER.with_borrow_mut(|f| {
        assert!(f.replies.is_empty(), "expected more provider requests");
        std::mem::take(&mut f.sent)
    })
}

fn png() -> Result<Vec<u8>> {
    let mut out = Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(2, 1).write_to(&mut out, image::ImageFormat::Png)?;
    Ok(out.into_inner())
}

fn filters() -> Query {
    let mut q = Query::default();
    q.add(Tag::new("tag", "full color"), false);
    q.add(Tag::new("language", "japanese"), true);
    q
}

#[test]
fn discovery_distinguishes_empty_access_denied_and_retry() -> Result<()> {
    let q = Query::default();
    assert!(
        search(Site::Ex, &q)
            .unwrap_err()
            .to_string()
            .contains("Sign in")
    );
    assert!(search(Site::Local, &q).is_err());
    assert!(feed_page(Site::Ex, Feed::Popular, &filters(), None).is_err());
    assert!(search_page(Site::Ex, &q, Some("next=1&f_search=else")).is_err());
    assert!(search_page(Site::Nh, &q, Some("0")).is_err());
    assert!(sent().is_empty());
    sign_in_to_exhentai();
    respond(200, "<p>No hits found</p>");
    assert!(search(Site::Ex, &q)?.is_empty());
    respond(200, "<script>No hits found</script>");
    assert!(search(Site::Ex, &q).is_err());
    respond(200, r#"{"num_pages":0,"result":[]}"#);
    assert!(search(Site::Nh, &q)?.is_empty());
    for bad in [
        r#"{"error":"denied"}"#,
        r#"{"result":[{}],"num_pages":1}"#,
        r#"{"result":[{"blacklisted":true}],"num_pages":1}"#,
    ] {
        respond(200, bad);
        assert!(search(Site::Nh, &q).is_err());
    }
    for status in [401, 403, 410, 429] {
        respond(status, "sensitive details");
        let message = search(Site::Nh, &q).unwrap_err().to_string();
        assert!(!message.contains("sensitive details"));
        assert!(message.contains(&status.to_string()));
        if status == 429 {
            assert!(message.contains("17"));
        }
    }
    assert!(
        search(Site::Nh, &q)
            .unwrap_err()
            .to_string()
            .contains("429")
    );
    let requests = sent();
    assert_eq!(requests.len(), 10);
    assert_eq!(
        requests[2].uri(),
        "https://nhentai.net/api/v2/galleries?page=1"
    );
    Ok(())
}

#[test]
fn expired_user_retries_once_and_never_falls_back_to_guest() {
    PROVIDER.with_borrow_mut(|f| f.token = json!({"access_token":"first"}));
    respond(401, "");
    respond(401, "");
    assert!(search(Site::Nh, &Query::default()).is_err());
    let requests = sent();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0].headers()["authorization"], "User first");
    assert_eq!(requests[1].headers()["authorization"], "User second");
    assert_eq!(requests[0].uri(), requests[1].uri());
}

#[test]
fn real_suggestion_contracts_are_isolated_by_namespace_and_source() -> Result<()> {
    respond(200, r#"{"tags":{"1":{"ns":"other","tn":"full color"}}}"#);
    respond(200, r#"[{"type":"tag","name":"full color","id":20905}]"#);
    for site in [Site::Ex, Site::Nh] {
        assert_eq!(
            suggest(site, "full colour")?,
            [Tag::new("tag", "full color")]
        );
    }
    respond(200, r#"[{"type":"artist","name":"Mio Arai","id":5}]"#);
    assert_eq!(
        suggest(Site::Nh, "artist:mio")?,
        [Tag::new("artist", "Mio Arai")]
    );
    respond(200, r#"{"tags":[]}"#);
    assert!(suggest(Site::Ex, "no match")?.is_empty());
    let requests = sent();
    assert_eq!(requests.len(), 4);
    assert_eq!(requests[0].uri(), "https://api.e-hentai.org/api.php");
    assert_eq!(requests[1].uri(), "https://nhentai.net/api/v2/tags/search");
    assert_eq!(
        serde_json::from_slice::<Value>(requests[0].body())?,
        json!({"method":"tagsuggest","text":"full color"})
    );
    assert_eq!(
        serde_json::from_slice::<Value>(requests[2].body())?["type"],
        "artist"
    );
    assert!(requests.iter().all(|r| r.method() == "POST"));
    Ok(())
}

const GDATA: &str = r#"{"gmetadata":[{"gid":42,"token":"abc","filecount":"3","thumb":"https://ehgt.org/t/coast.jpg","title":"Coast","uploader":"Harbor","tags":["artist:Mio Arai","other:full color"]}]}"#;

#[test]
fn shared_forum_credentials_preserve_origin_paging_and_real_metadata() -> Result<()> {
    sign_in_to_exhentai();
    let q = filters();
    respond(
        200,
        r#"<div class="itg gld"><div><a href="https://exhentai.org/g/42/abc/"><div class="glink">Coast</div></a></div></div><a id="unext" href="/?next=42-1"></a>"#,
    );
    respond(200, GDATA);
    let SearchPage { rows, paging, .. } = search_page(Site::Ex, &q, None)?;
    assert_eq!(paging.next.as_deref(), Some("next=42-1"));
    assert_eq!(rows[0].site, Site::Ex);
    assert!(rows[0].tags.contains(&Tag::new("uploader", "Harbor")));
    assert_eq!(rows[0].artist(), Some("mio arai"));
    assert_eq!(rows[0].pages, 3);
    respond(200, "<p>No hits found</p>");
    assert!(
        search_page(Site::Ex, &q, paging.next.as_deref())?
            .rows
            .is_empty()
    );
    respond(
        200,
        r#"<table><tr><td><a href="https://e-hentai.org/g/42/abc/"><div class="glink">Coast</div></a></td></tr></table>"#,
    );
    assert!(search(Site::Ex, &q).is_err());
    respond(
        200,
        r#"<table><tr><td><a href="/g/42/abc/"><div class="glink">Coast</div></a></td></tr></table><table class="ptt"><tr><td><a href="/toplist.php?tl=15&amp;p=1">&gt;</a></td></tr></table>"#,
    );
    respond(200, GDATA);
    let board = feed_page(Site::Ex, Feed::RankDay, &Query::default(), None)?;
    assert_eq!(board.paging.next.as_deref(), Some("2"));
    assert_eq!(board.rows[0].site, Site::Ex);
    assert_eq!(board.rows[0].url, "https://exhentai.org/g/42/abc/");
    let requests = sent();
    assert_eq!(requests[1].uri(), "https://api.e-hentai.org/api.php");
    assert_eq!(
        serde_json::from_slice::<Value>(requests[1].body())?,
        json!({"method":"gdata","gidlist":[[42,"abc"]],"namespace":1})
    );
    assert_eq!(
        requests[2].uri().query(),
        Some("f_search=other%3A%22full+color%24%22+-language%3Ajapanese%24&next=42-1")
    );
    assert_eq!(
        requests[4].uri(),
        "https://e-hentai.org/toplist.php?tl=15&p=0"
    );
    assert_eq!(
        requests[4].headers()["cookie"],
        requests[0].headers()["cookie"]
    );
    Ok(())
}

#[test]
fn exhentai_category_search_keeps_the_mask_on_the_wire_and_never_falls_back() -> Result<()> {
    sign_in_to_exhentai();
    let mut query = Query {
        source: Some(Site::Ex),
        ..Default::default()
    };
    let mut filters = Advanced {
        excluded: 1019,
        ..Default::default()
    };
    respond(200, "<p>No hits found</p>");
    assert!(
        discover(Site::Ex, Feed::Newest, &query, None, &filters)?
            .rows
            .is_empty()
    );
    query.text = "North Coast".into();
    filters.excluded = 516;
    filters.rating = Some(4);
    respond(200, "<p>No hits found</p>");
    discover(Site::Ex, Feed::Watched, &query, Some("next=42-1"), &filters)?;
    filters.excluded = 1023;
    assert!(discover(Site::Ex, Feed::Newest, &query, None, &filters).is_err());
    filters.excluded = 4;
    for site in [Site::Nh, Site::Local] {
        assert!(discover(site, Feed::Newest, &query, None, &filters).is_err());
    }
    respond(403, "Access denied");
    assert!(discover(Site::Ex, Feed::Newest, &query, None, &filters).is_err());
    let requests = sent();
    assert_eq!(requests.len(), 3);
    assert_eq!(requests[0].uri(), "https://exhentai.org/?f_cats=1019");
    assert_eq!(
        requests[1].uri(),
        "https://exhentai.org/watched?f_search=North+Coast&next=42-1&f_cats=516&f_srdd=4"
    );
    assert_eq!(
        requests[2].uri(),
        "https://exhentai.org/?f_search=North+Coast&f_cats=4&f_srdd=4"
    );
    Ok(())
}

#[test]
fn nhentai_page_identity_tag_lookup_and_cdn_recovery() -> Result<()> {
    let q = filters();
    let record = json!({"id":77,"english_title":"Coast","num_pages":2,"tag_ids":[20905,5],"thumbnail":"galleries/45/thumb.webp"});
    respond(
        200,
        json!({"result":[record,{"blacklisted":true}],"num_pages":3}).to_string(),
    );
    respond(
        200,
        r#"[{"id":5,"type":"artist","name":"Mio Arai"},{"id":20905,"type":"tag","name":"full color"}]"#,
    );
    respond(
        200,
        r#"{"thumb_servers":["https://t3.nhentai.net"],"image_servers":["https://i2.nhentai.net","https://i4.nhentai.net"]}"#,
    );
    let SearchPage { rows, paging, .. } = search_page(Site::Nh, &q, Some("2"))?;
    assert_eq!(rows.len(), 1);
    assert_eq!(paging.next.as_deref(), Some("3"));
    let g = &rows[0];
    assert_eq!(g.artist(), Some("mio arai"));
    assert_eq!(g.cover, "https://t3.nhentai.net/galleries/45/thumb.webp");
    assert_eq!(page_link(g, 2)?, "https://nhentai.net/g/77/2/");
    let requests = sent();
    assert_eq!(
        requests[0].uri(),
        "https://nhentai.net/api/v2/search?query=tag%3A%22full+color%22+-language%3Ajapanese&page=2"
    );
    assert_eq!(
        requests[1].uri(),
        "https://nhentai.net/api/v2/tags/ids?ids=5,20905"
    );
    assert_eq!(requests[2].uri(), "https://nhentai.net/api/v2/cdn");
    let mut details = json!({"id":77,"num_pages":2,"title":{"english":"Coast"},"cover":{"path":"galleries/45/cover.webp"},"tags":[],"pages":[{"number":2,"path":"galleries/45/second.webp"},{"number":1,"path":"galleries/45/first.webp"}]});
    respond(200, details.to_string());
    let (book, n) = open_link("https://nhentai.net/g/77/2/")?;
    assert_eq!(n, 2);
    assert_eq!(book.url, g.url);
    let image = png()?;
    respond(503, "");
    respond(200, image.clone());
    assert_eq!(page(g, 1)?, image);
    respond(200, image.clone());
    assert_eq!(page(g, 2)?, image);
    let requests = sent();
    assert_eq!(requests.len(), 4);
    assert_eq!(requests[0].uri(), "https://nhentai.net/api/v2/galleries/77");
    assert_eq!(
        requests[1].uri(),
        "https://i2.nhentai.net/galleries/45/first.webp"
    );
    assert_eq!(
        requests[2].uri(),
        "https://i4.nhentai.net/galleries/45/first.webp"
    );
    assert_eq!(requests[3].uri().path(), "/galleries/45/second.webp");
    details["pages"][0]["number"] = json!(1);
    respond(200, details.to_string());
    assert!(metadata(g).is_err());
    Ok(())
}

#[test]
fn forum_permalinks_skip_other_books_and_quota_placeholders() -> Result<()> {
    sign_in_to_exhentai();
    let link = "https://exhentai.org/s/abcd/42-3";
    respond(
        200,
        r#"<div id="i5"><div class="sb"><a href="https://exhentai.org/g/42/abc/"></a></div></div>"#,
    );
    respond(200, GDATA);
    let (g, n) = open_link("https://e-hentai.org/s/abcd/42-3")?;
    assert_eq!(n, 3);
    respond(
        200,
        r#"<div id="gdt"><a href="/s/aa/42-1"></a><a href="/s/bb/42-2"></a><a href="/s/zz/12-3"></a></div>"#,
    );
    respond(200, r#"<div id="gdt"><a href="/s/abcd/42-3"></a></div>"#);
    assert_eq!(page_link(&g, 3)?, link);
    respond(200, r#"<img id="img" src="https://ehgt.org/g/509.gif">"#);
    assert!(page(&g, 3).unwrap_err().to_string().contains("quota"));
    let requests = sent();
    assert_eq!(requests[3].uri(), "https://exhentai.org/g/42/abc/?p=1");
    assert_eq!(requests[4].uri(), link);
    Ok(())
}

#[test]
fn unsupported_or_foreign_links_do_not_start_a_request() {
    for url in [
        "http://e-hentai.org/g/42/abc/",
        "https://e-hentai.org@gallery.invalid/g/42/abc/",
        "https://e-hentai.org:444/g/42/abc/",
        "https://nhentai.net/g/1/0/",
        "https://exhentai.org/g/42/abc/other",
        "file:///tmp/1",
        "https://nhentai.net/g/1%2F2/",
    ] {
        assert!(open_link(url).is_err());
    }
    assert!(sent().is_empty());
}

#[test]
fn feed_paths_do_not_drop_filters_or_follow_foreign_cursors() -> Result<()> {
    let q = Query::default();
    respond(200, "[]");
    feed_page(Site::Nh, Feed::Popular, &q, None)?;
    respond(200, r#"{"result":[]}"#);
    feed_page(Site::Nh, Feed::Related(11), &q, None)?;
    respond(200, r#"{"result":[],"num_pages":0}"#);
    feed_with_params(
        Site::Nh,
        Feed::Tagged(5),
        &q,
        None,
        &[("sort".into(), "popular-month".into())],
    )?;
    assert!(feed_page(Site::Nh, Feed::Favorites, &q, None).is_err());
    sign_in_to_exhentai();
    respond(
        200,
        r#"<p>No hits found</p><a id="unext" href="https://unrelated.invalid/?next=5"></a>"#,
    );
    let page = feed_with_params(
        Site::Ex,
        Feed::Newest,
        &q,
        None,
        &[("f_spf".into(), "4".into())],
    )?;
    assert_eq!(page.paging, Paging::default());
    let requests = sent();
    assert_eq!(requests.len(), 4);
    assert_eq!(
        requests[0].uri(),
        "https://nhentai.net/api/v2/galleries/popular"
    );
    assert_eq!(
        requests[1].uri(),
        "https://nhentai.net/api/v2/galleries/11/related"
    );
    assert_eq!(
        requests[2].uri(),
        "https://nhentai.net/api/v2/galleries/tagged?tag_id=5&page=1&sort=popular-month"
    );
    assert_eq!(requests[3].uri(), "https://exhentai.org/?f_spf=4");
    Ok(())
}

fn redirect(status: u16, location: &str) {
    PROVIDER.with_borrow_mut(|f| {
        f.replies.push_back(Ok(Response::builder()
            .status(status)
            .header("location", location)
            .body(Body::builder().data(vec![]))
            .unwrap()))
    });
}

#[test]
fn original_download_can_mix_already_full_size_pages_and_explicit_originals() -> Result<()> {
    sign_in_to_exhentai();
    let folder = tempfile::tempdir()?;
    let book = Gallery {
        site: Site::Ex,
        url: "https://exhentai.org/g/197/abc/".into(),
        pages: 2,
        title: "Coast".into(),
        cover: String::new(),
        tags: vec![],
    };
    let mut library = Library::default();
    assert!(library.queue_transfer(&book, folder.path()));
    assert!(library.choose_quality(&book.url, true));
    let (job, control) = TransferQueue::default().next(&mut library).unwrap();
    let first = png()?;
    let hash = sha1_smol::Sha1::from(&first).digest();
    let mut second = Cursor::new(vec![]);
    image::DynamicImage::new_rgb8(4, 5).write_to(&mut second, image::ImageFormat::Png)?;
    respond(
        200,
        r#"<div id="gdt"><a href="/s/a/197-1"></a><a href="/s/b/197-2"></a></div>"#,
    );
    respond(
        200,
        format!(
            r#"<img id="img" src="https://a.hath.network:24080/page.png"><div id="i6"><a href="/?f_shash={hash}">File search</a></div>"#
        ),
    );
    respond(200, first.clone());
    respond(
        200,
        r#"<img id="img" src="https://ehgt.org/small.jpg"><div id="i6"><a href="/fullimg.php?gid=197&amp;page=2&amp;key=ok">Download original</a></div>"#,
    );
    redirect(302, "https://dl.exhentai.org/file.png");
    respond(200, second.get_ref().clone());
    let mut done = vec![];
    assert_eq!(
        run_download(&job, &control, |page| done.push(page)),
        TransferState::Completed
    );
    assert_eq!(done, [1, 2]);
    assert_eq!(read_page(&book, 1, folder.path())?, first);
    assert_eq!(read_page(&book, 2, folder.path())?, second.into_inner());
    let requests = sent();
    assert_eq!(requests.len(), 6);
    assert_eq!(requests[2].uri(), "https://a.hath.network:24080/page.png");
    assert_eq!(
        requests[4].uri(),
        "https://exhentai.org/fullimg.php?gid=197&page=2&key=ok"
    );
    for (index, request) in requests.iter().enumerate() {
        assert_eq!(request.method(), "GET");
        assert_eq!(
            request.headers().contains_key("cookie"),
            !matches!(index, 2 | 5)
        );
    }
    Ok(())
}

#[test]
fn verified_original_uses_the_correct_gallery_hash_and_recovers_a_failed_image_server() -> Result<()>
{
    sign_in_to_exhentai();
    let book = Gallery {
        site: Site::Ex,
        url: "https://exhentai.org/g/199/abc/".into(),
        pages: 2,
        title: "Cliffs".into(),
        cover: String::new(),
        tags: vec![],
    };
    let full = png()?;
    let hash = sha1_smol::Sha1::from(&full).digest();
    respond(
        200,
        format!(
            r#"<div id="gdt"><a href="/s/a/199-1"><div data-orghash="aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"></div></a><a href="/s/b/199-2"><div data-orghash="{hash}"></div></a></div>"#
        ),
    );
    respond(
        200,
        r#"<img id="img" src="https://a.hath.network:24080/a"><a id="loadfail" onclick="return nl('KEY-12')"></a>"#,
    );
    respond(503, "");
    respond(
        200,
        r#"<img id="img" src="https://b.hath.network:17806/b">"#,
    );
    respond(200, full.clone());
    assert_eq!(original_page(&book, 2)?, full);
    let requests = sent();
    assert_eq!(requests.len(), 5);
    assert_eq!(
        requests[3].uri(),
        "https://exhentai.org/s/b/199-2?nl=KEY-12"
    );
    respond(200, r#"<img id="img" src="https://ehgt.org/first.png">"#);
    respond(200, full);
    assert!(original_page(&book, 1).is_err());
    assert_eq!(sent().len(), 2);
    Ok(())
}

#[test]
fn only_trusted_original_files_receive_the_second_request_and_never_the_cookie() -> Result<()> {
    sign_in_to_exhentai();
    let book = Gallery {
        site: Site::Ex,
        url: "https://exhentai.org/g/201/abc/".into(),
        pages: 1,
        title: "Pier".into(),
        cover: String::new(),
        tags: vec![],
    };
    let viewer =
        r#"<div id="i6"><a href="fullimg.php?gid=201&amp;page=1&amp;key=ok">Original</a></div>"#;
    respond(200, r#"<div id="gdt"><a href="/s/b/201-1"></a></div>"#);
    respond(200, viewer);
    redirect(307, "/media/full.png");
    respond(200, png()?);
    assert_eq!(original_page(&book, 1)?, png()?);
    let requests = sent();
    assert_eq!(requests.len(), 4);
    assert_eq!(requests[3].uri(), "https://exhentai.org/media/full.png");
    assert!(!requests[3].headers().contains_key("cookie"));
    // Even an otherwise trusted file URL must be rejected if it carries a username.
    let mut with_username = Url::parse("https://exhentai.org/image")?;
    with_username.set_username("bad").unwrap();
    assert_eq!(with_username.username(), "bad");
    assert_eq!(with_username.host_str(), Some("exhentai.org"));
    for to in [
        "http://ehgt.org/image",
        "https://ehgt.org.example.org/image",
        "//example.org/img",
        "/pay.php",
        with_username.as_str(),
        r"https://dl.exhentai.org\file.png",
        "https://dl.exhentai.org:9000/image",
        "https://dl.exhentai.org/509.gif",
    ] {
        respond(200, viewer);
        redirect(302, to);
        assert!(original_page(&book, 1).is_err(), "{to}");
        assert_eq!(sent().len(), 2);
    }
    respond(200, viewer);
    respond(200, "You have reached the image limit");
    assert_eq!(
        original_page(&book, 1).unwrap_err().to_string(),
        "Image quota exhausted. Try later."
    );
    assert_eq!(sent().len(), 2);
    respond(200, viewer);
    respond(200, png()?);
    assert_eq!(original_page(&book, 1)?, png()?);
    assert_eq!(sent().len(), 2);
    Ok(())
}

#[test]
fn original_download_never_substitutes_a_preview_or_bypasses_a_charge() -> Result<()> {
    sign_in_to_exhentai();
    let g = Gallery {
        site: Site::Ex,
        url: "https://exhentai.org/g/198/abc/".into(),
        pages: 1,
        title: "Bay".into(),
        cover: String::new(),
        tags: vec![],
    };
    let hash = "a".repeat(40);
    let picture = r#"<img id="img" src="https://ehgt.org/preview.png">"#;
    respond(200, r#"<div id="gdt"><a href="/s/a/198-1"></a></div>"#);
    respond(
        200,
        format!(r#"{picture}<div id="i6"><a href="/?f_shash={hash}">File search</a></div>"#),
    );
    respond(200, png()?);
    assert!(original_page(&g, 1).is_err());
    assert_eq!(sent().len(), 3);
    for extra in [
        "",
        r#"<a href="/fullimg.php?gid=198&amp;page=1&amp;key=key">Download original for 10 GP</a><a href="/?f_shash=aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa">File search</a>"#,
    ] {
        respond(200, format!(r#"{picture}<div id="i6">{extra}</div>"#));
        assert!(original_page(&g, 1).is_err());
        assert_eq!(sent().len(), 1);
    }
    Ok(())
}

#[test]
fn forum_image_retry_keeps_the_same_page_and_no_cdn_credentials() -> Result<()> {
    PROVIDER
        .with_borrow_mut(|f| f.token = json!({"cookie":"ipb_member_id=42; ipb_pass_hash=example"}));
    let g = Gallery {
        site: Site::Ex,
        url: "https://exhentai.org/g/12/abc/".into(),
        title: "Coast".into(),
        cover: String::new(),
        pages: 1,
        tags: vec![],
    };
    respond(200, r#"<div id="gdt"><a href="/s/aa/12-1"></a></div>"#);
    respond(
        200,
        r#"<img id="img" src="https://a.hath.network:24080/a"><a id="loadfail" onclick="return nl('KEY-12')"></a>"#,
    );
    respond(503, "");
    respond(
        200,
        r#"<img id="img" src="https://b.hath.network:17806/a">"#,
    );
    let bytes = png()?;
    respond(200, bytes.clone());
    assert_eq!(page(&g, 1)?, bytes);
    let requests = sent();
    assert_eq!(
        requests[3].uri(),
        "https://exhentai.org/s/aa/12-1?nl=KEY-12"
    );
    for i in [2, 4] {
        assert!(!requests[i].headers().contains_key("cookie"));
        assert!(!requests[i].headers().contains_key("authorization"));
    }
    Ok(())
}

#[test]
fn stale_forum_page_is_resolved_again_on_manual_retry() -> Result<()> {
    sign_in_to_exhentai();
    let g = Gallery {
        site: Site::Ex,
        url: "https://exhentai.org/g/91/abc/".into(),
        title: "Coast".into(),
        cover: String::new(),
        pages: 1,
        tags: vec![],
    };
    respond(200, r#"<div id="gdt"><a href="/s/old/91-1"></a></div>"#);
    respond(410, "");
    assert!(page(&g, 1).is_err());
    respond(200, r#"<div id="gdt"><a href="/s/new/91-1"></a></div>"#);
    respond(200, r#"<img id="img" src="https://ehgt.org/a">"#);
    let bytes = png()?;
    respond(200, bytes.clone());
    assert_eq!(page(&g, 1)?, bytes);
    let requests = sent();
    assert_eq!(requests[3].uri(), "https://exhentai.org/s/new/91-1");
    Ok(())
}

#[test]
fn contradictory_metadata_never_appears_as_a_match() {
    sign_in_to_exhentai();
    respond(
        200,
        r#"<table><tr><td><a href="/g/42/abc/"><div class="glink">Coast</div></a></td></tr></table>"#,
    );
    respond(200, GDATA.replace("artist:Mio Arai", "language:japanese"));
    assert!(search(Site::Ex, &filters()).is_err());
    respond(
        200,
        r#"{"result":[{"id":48,"english_title":"Coast","num_pages":2,"tag_ids":[5],"thumbnail":"galleries/45/thumb.webp"}],"num_pages":1}"#,
    );
    respond(200, r#"[{"id":5,"type":"language","name":"japanese"}]"#);
    assert!(search(Site::Nh, &filters()).is_err());
    assert_eq!(sent().len(), 4);
}

#[test]
fn transient_reads_retry_once_without_replaying_denials_or_posts() -> Result<()> {
    sign_in_to_exhentai();
    respond(503, "unavailable");
    respond(200, "<p>No hits found</p>");
    assert!(search(Site::Ex, &Query::default())?.is_empty());
    respond(502, "");
    respond(502, "");
    assert!(search(Site::Ex, &Query::default()).is_err());
    respond(403, "");
    assert!(search(Site::Ex, &Query::default()).is_err());
    respond(503, "");
    assert!(suggest(Site::Ex, "azure").is_err());
    assert_eq!(sent().len(), 6);
    Ok(())
}

#[test]
fn clearing_expired_cache_preserves_fresh_terms_and_distinct_namespaces() -> Result<()> {
    respond(200, r#"[{"type":"group","name":"Sky Train","id":12}]"#);
    let group = suggest(Site::Nh, "group:sky")?;
    connection::clear_pages(true);
    assert_eq!(suggest(Site::Nh, "group:sky")?, group);
    respond(200, r#"[{"type":"artist","name":"Sky Train","id":13}]"#);
    assert_ne!(suggest(Site::Nh, "artist:sky")?, group);
    assert_eq!(sent().len(), 2);
    Ok(())
}

#[test]
fn timeout_recovery_has_a_limit_and_respects_a_dated_retry_after() -> Result<()> {
    let timeout =
        |stage| PROVIDER.with_borrow_mut(|f| f.replies.push_back(Err(ureq::Error::Timeout(stage))));
    timeout(ureq::Timeout::Connect);
    respond(200, r#"{"num_pages":0,"result":[]}"#);
    assert!(search(Site::Nh, &Query::default())?.is_empty());
    timeout(ureq::Timeout::RecvResponse);
    timeout(ureq::Timeout::RecvResponse);
    assert!(
        search(Site::Nh, &Query::default())
            .unwrap_err()
            .to_string()
            .contains("timed out")
    );
    let date = httpdate::fmt_http_date(std::time::SystemTime::now() + Duration::from_secs(300));
    let response = Response::builder()
        .status(503)
        .header("Retry-After", date)
        .body(Body::builder().data(""))?;
    PROVIDER.with_borrow_mut(|f| f.replies.push_back(Ok(response)));
    for _ in 0..2 {
        let msg = search(Site::Nh, &Query::default()).unwrap_err().to_string();
        assert!(msg.contains("503") && !msg.contains("60 seconds"));
    }
    assert_eq!(sent().len(), 5);
    Ok(())
}

#[test]
fn empty_images_and_chargeable_old_originals_distinguish_recovery_without_purchase() {
    respond(200, "");
    let err = media("https://ehgt.org/a/blank.jpg").unwrap_err();
    assert!(err.to_string().contains("Empty image"));
    assert_eq!(sent().len(), 1);
    let warning =
        b"Downloading original files of this gallery requires GP, and you do not have enough.";
    let err = gallery::original_bytes(warning.to_vec()).unwrap_err();
    assert!(err.to_string().contains("Old gallery"));
    assert!(err.to_string().contains("No purchase made"));
    assert!(sent().is_empty());
}

#[test]
fn private_provider_requests_never_print_the_session_in_header_diagnostics() -> Result<()> {
    PROVIDER.with_borrow_mut(|f| {
        f.token = json!({"cookie":"ipb_member_id=42; ipb_pass_hash=synthetic-private-cookie"})
    });
    for feed in [Feed::Newest, Feed::RankDay] {
        respond(200, "<p>No hits found</p>");
        feed_page(Site::Ex, feed, &Query::default(), None)?;
    }
    let requests = sent();
    assert_eq!(requests.len(), 2);
    for req in requests {
        assert!(req.headers()["Cookie"].is_sensitive());
        assert!(!format!("{:?}", req.headers()).contains("synthetic-private-cookie"));
    }
    Ok(())
}

fn nh_category_book(id: u64, tags: &[u64]) -> Value {
    json!({"id":id,"english_title":format!("Book {id}"),"thumbnail":format!("galleries/{id}/thumb.png"),"num_pages":12,"tag_ids":tags})
}

#[test]
fn nhentai_uses_actual_category_tags_without_leaking_hidden_or_filtered_tags() -> Result<()> {
    let mut q = Query {
        source: Some(Site::Nh),
        text: "Ink".into(),
        ..Default::default()
    };
    q.add(Tag::new("language", "english"), false);
    q.add(Tag::new("category", "manga"), false);
    let filters = Advanced {
        min_pages: Some(8),
        order: SearchOrder::Week,
        ..Default::default()
    };
    respond(
        200,
        r#"{"image_servers":["https://i.nhentai.net"],"thumb_servers":["https://t.nhentai.net"],"announcement":{"message":"Notice"}}"#,
    );
    let mut too_short = nh_category_book(5, &[9, 11]);
    too_short["num_pages"] = json!(7);
    let mut hidden = nh_category_book(6, &[99]);
    hidden["blacklisted"] = json!(true);
    let results = [
        nh_category_book(1, &[9, 11]),
        nh_category_book(2, &[9, 12]),
        nh_category_book(3, &[9, 13, 14]),
        nh_category_book(4, &[11]),
        too_short,
        hidden,
        nh_category_book(7, &[9, 13, 11]),
    ];
    respond(
        200,
        json!({"num_pages":2,"per_page":7,"total":9,"result":results}).to_string(),
    );
    respond(
        200,
        json!([
            {"id":14,"type":"artist","name":"manga"},
            {"id":13,"type":"category","name":"doujinshi"},
            {"id":12,"type":"category","name":"artistcg"},
            {"id":11,"type":"category","name":"manga"},
            {"id":9,"type":"language","name":"english"}
        ])
        .to_string(),
    );
    let page = discover(Site::Nh, Feed::Newest, &q, None, &filters)?;
    assert_eq!(
        page.rows
            .iter()
            .map(|g| g.title.as_str())
            .collect::<Vec<_>>(),
        ["Book 1", "Book 7"]
    );
    assert_eq!(page.paging.next.as_deref(), Some("2"));
    assert_eq!(page.paging.numbered, Some((1, 2)));
    assert_eq!((page.count, page.paging.position), (None, None));
    assert_eq!(page.announcement.as_deref(), Some("Notice"));
    assert_eq!(page.gallery_tags.len(), 2);
    for book in &page.rows {
        assert!(page.gallery_tags.contains_key(&book.url));
    }
    let requests = sent();
    assert_eq!(requests.len(), 3);
    assert_eq!(
        requests[1].uri(),
        "https://nhentai.net/api/v2/search?query=Ink+pages%3A%3E%3D8+language%3Aenglish+category%3Amanga&page=1&sort=popular-week"
    );
    assert_eq!(
        requests[2].uri(),
        "https://nhentai.net/api/v2/tags/ids?ids=9,11,12,13,14"
    );
    assert!(
        requests
            .iter()
            .all(|r| !r.headers().contains_key("cookie")
                && !r.headers().contains_key("authorization"))
    );
    Ok(())
}

#[test]
fn nhentai_rejects_foreign_masks_but_keeps_tag_paging_and_metadata_checks() -> Result<()> {
    let mut q = Query::default();
    let filters = Advanced::default();
    for mask in [4, 1019, 1023, 1024, u16::MAX] {
        assert!(
            discover(
                Site::Nh,
                Feed::Newest,
                &q,
                None,
                &Advanced {
                    excluded: mask,
                    ..Default::default()
                }
            )
            .is_err()
        );
    }
    assert!(discover(Site::Ex, Feed::Newest, &q, None, &filters).is_err());
    assert!(sent().is_empty());
    q.add(Tag::new("category", "manga"), false);
    let listing = |tag: u64| {
        json!({"result":[nh_category_book(21,&[tag])],"num_pages":2,"per_page":1,"total":2})
            .to_string()
    };
    let other = r#"[{"id":5,"name":"Western","type":"category"}]"#;
    respond(200, listing(5));
    respond(200, other);
    let page = advanced::search_counted(Site::Nh, Feed::Newest, &q, None, &filters)?;
    assert_eq!(page.paging.next.as_deref(), Some("2"));
    assert!(page.rows.is_empty() && page.gallery_tags.is_empty());
    let requests = sent();
    assert_eq!(requests.len(), 2);
    assert_eq!(
        requests[0].uri(),
        "https://nhentai.net/api/v2/search?query=category%3Amanga&page=1"
    );
    for malformed in [
        r#"{"num_pages":1,"result":[{}]}"#,
        r#"{"num_pages":1,"result":[{"blacklisted":true,"tag_ids":[7]}]}"#,
    ] {
        respond(200, malformed);
        assert!(advanced::search_counted(Site::Nh, Feed::Newest, &q, None, &filters).is_err());
        assert_eq!(sent().len(), 1);
    }
    for tags in [
        "[]",
        r#"[{"id":5,"type":"category","name":"Manga"},{"id":5,"type":"category","name":"Other"}]"#,
    ] {
        respond(200, listing(5));
        respond(200, tags);
        assert!(advanced::search_counted(Site::Nh, Feed::Newest, &q, Some("2"), &filters).is_err());
        assert_eq!(sent().len(), 2);
    }
    respond(200, listing(5));
    respond(200, other);
    respond(
        200,
        r#"{"image_servers":["https://i.nhentai.net"],"thumb_servers":["https://t.nhentai.net"]}"#,
    );
    let all = advanced::search_counted(
        Site::Nh,
        Feed::Newest,
        &Query::default(),
        None,
        &Advanced::default(),
    )?;
    assert_eq!(all.rows.len(), 1);
    assert_eq!(
        (all.count, all.paging.position),
        (Some(ResultCount::Exact(2)), Some((1, 1)))
    );
    assert_eq!(sent().len(), 3);
    Ok(())
}

#[test]
fn forum_categories_are_verified_by_gallery_not_listing_text_or_tag_names() -> Result<()> {
    sign_in_to_exhentai();
    let rows=(1..=4).map(|n| {
        format!(r#"<tr><td>Manga<a href="/g/{n}/abc/"><div class="glink">Book {n}</div></a></td></tr>"#)
    }).collect::<String>();
    let listing = format!(
        r#"<p class="searchtext">Showing 1 - 4 of 7 results</p><table>{rows}</table><a id="unext" href="/?next=4"></a>"#
    );
    let gallery = |gid: u64, category: &str| json!({"gid":gid,"token":"abc","filecount":"5","thumb":"https://ehgt.org/t/coast.jpg","title":"Coast","category":category,"tags":["artist:Manga"]});
    let q = Query::default();
    let filters = Advanced {
        excluded: 1017,
        ..Default::default()
    };
    respond(200, listing.clone());
    let records = [
        gallery(1, "Manga"),
        gallery(2, "Cosplay"),
        gallery(3, "Doujinshi"),
        gallery(4, ""),
    ];
    respond(200, json!({"gmetadata":records}).to_string());
    let result = discover(Site::Ex, Feed::Newest, &q, None, &filters)?;
    assert_eq!(
        result
            .rows
            .iter()
            .map(|g| g.title.as_str())
            .collect::<Vec<_>>(),
        ["Book 1", "Book 3"]
    );
    assert!(
        result
            .rows
            .iter()
            .all(|g| g.site == Site::Ex && g.tags == [Tag::new("artist", "manga")])
    );
    assert_eq!(result.paging.next.as_deref(), Some("next=4"));
    assert_eq!((result.count, result.paging.position), (None, None));
    let requests = sent();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0].uri().query(), Some("f_cats=1017"));
    assert_eq!(requests[1].uri().host(), Some("api.e-hentai.org"));
    assert!(
        requests
            .iter()
            .all(|r| r.headers().contains_key("cookie")
                && !r.headers().contains_key("authorization"))
    );
    let single = r#"<table><tr><td><a href="/g/1/abc/"><div class="glink">Manga</div></a></td></tr></table>"#;
    respond(200, single);
    respond(200, json!({"gmetadata":[gallery(1,"Cosplay")]}).to_string());
    assert!(
        discover(Site::Ex, Feed::Newest, &q, None, &filters)?
            .rows
            .is_empty()
    );
    respond(200, single);
    respond(200, json!({"gmetadata":[gallery(1,"")]}).to_string());
    assert!(discover(Site::Ex, Feed::Newest, &q, None, &filters).is_err());
    assert_eq!(sent().len(), 4);
    Ok(())
}

#[test]
fn raw_forum_category_parameters_cannot_bypass_source_or_result_validation() -> Result<()> {
    let q = Query::default();
    let mask = ("f_cats".to_owned(), "1019".to_owned());
    for (site, feed) in [
        (Site::Nh, Feed::Newest),
        (Site::Ex, Feed::Favorites),
        (Site::Ex, Feed::Popular),
    ] {
        assert!(feed_with_params(site, feed, &q, None, std::slice::from_ref(&mask)).is_err());
    }
    for value in ["1023", "1024", "-1", "invalid"] {
        assert!(
            feed_with_params(
                Site::Ex,
                Feed::Newest,
                &q,
                None,
                &[("f_cats".into(), value.into())]
            )
            .is_err()
        );
    }
    assert!(
        feed_with_params(
            Site::Ex,
            Feed::Newest,
            &q,
            None,
            &[("f_cats".into(), "0".into()), mask.clone()]
        )
        .is_err()
    );
    assert!(sent().is_empty());
    sign_in_to_exhentai();
    let listing = r#"<table><tr><td><a href="/g/42/abc/"><div class="glink">Coast</div></a></td></tr></table>"#;
    respond(200, listing);
    respond(200, GDATA);
    assert_eq!(
        feed_with_params(
            Site::Ex,
            Feed::Newest,
            &q,
            None,
            &[("f_cats".into(), "0".into())]
        )?
        .rows
        .len(),
        1
    );
    respond(200, listing);
    respond(
        200,
        GDATA.replace("\"gid\":42", "\"gid\":42,\"category\":\"Cosplay\""),
    );
    assert!(
        feed_with_params(Site::Ex, Feed::Newest, &q, None, &[mask])?
            .rows
            .is_empty()
    );
    assert_eq!(sent().len(), 4);
    Ok(())
}

#[test]
fn exhentai_and_nhentai_filter_languages_and_untagged_japanese_end_to_end() -> Result<()> {
    sign_in_to_exhentai();
    let ex_listing = r#"<table><tr><td><a href="/g/1/abc/"><div class="glink">One</div></a></td></tr><tr><td><a href="/g/2/abc/"><div class="glink">Two</div></a></td></tr><tr><td><a href="/g/3/abc/"><div class="glink">Three</div></a></td></tr></table>"#;
    let ex_book = |gid: u64, tags: &[&str]| json!({"gid":gid,"token":"abc","filecount":"8","thumb":"https://ehgt.org/t/coast.jpg","title":format!("Book {gid}"),"category":"Manga","tags":tags});

    let jp_orig = Advanced {
        languages: vec!["japanese".into()],
        language_status: LanguageStatus::Original,
        ..Default::default()
    };
    respond(200, ex_listing);
    respond(
        200,
        json!({"gmetadata":[
            ex_book(1, &["artist:a"]),
            ex_book(2, &["language:japanese"]),
            ex_book(3, &["language:japanese", "language:rewrite"])
        ]})
        .to_string(),
    );
    let page = discover(Site::Ex, Feed::Newest, &Query::default(), None, &jp_orig)?;
    assert_eq!(
        page.rows
            .iter()
            .map(|g| g.title.as_str())
            .collect::<Vec<_>>(),
        ["One", "Two"]
    );
    let reqs = sent();
    assert_eq!(
        reqs[0].uri().query(),
        Some("f_search=language%3Ajapanese%24+-language%3Atranslated%24&f_sfl=on")
    );

    let pure_orig = Advanced {
        language_status: LanguageStatus::Original,
        ..Default::default()
    };
    respond(200, ex_listing);
    respond(
        200,
        json!({"gmetadata":[
            ex_book(1, &["artist:a"]),
            ex_book(2, &["language:english", "language:translated"]),
            ex_book(3, &["language:chinese", "language:rewrite"])
        ]})
        .to_string(),
    );
    let page_orig = discover(Site::Ex, Feed::Newest, &Query::default(), None, &pure_orig)?;
    assert_eq!(
        page_orig
            .rows
            .iter()
            .map(|g| g.title.as_str())
            .collect::<Vec<_>>(),
        ["One"]
    );
    let reqs_orig = sent();
    assert_eq!(reqs_orig[0].uri().query(), Some("f_sfl=on"));

    let multi_ex = Advanced {
        languages: vec!["english".into(), "chinese".into()],
        ..Default::default()
    };
    respond(200, ex_listing);
    respond(
        200,
        json!({"gmetadata":[
            ex_book(1, &["language:english", "language:translated"]),
            ex_book(2, &["language:chinese"]),
            ex_book(3, &["language:korean"])
        ]})
        .to_string(),
    );
    let page_multi = discover(Site::Ex, Feed::Newest, &Query::default(), None, &multi_ex)?;
    assert_eq!(
        page_multi
            .rows
            .iter()
            .map(|g| g.title.as_str())
            .collect::<Vec<_>>(),
        ["One", "Two"]
    );
    let reqs_multi = sent();
    assert_eq!(
        reqs_multi[0].uri().query(),
        Some("f_search=%7Elanguage%3Aenglish%24+%7Elanguage%3Achinese%24&f_sfl=on")
    );

    let nh_multi = Advanced {
        languages: vec!["english".into(), "japanese".into()],
        ..Default::default()
    };
    respond(
        200,
        r#"{"image_servers":["https://i.nhentai.net"],"thumb_servers":["https://t.nhentai.net"]}"#,
    );
    respond(
        200,
        json!({
            "num_pages": 1,
            "per_page": 25,
            "total": 3,
            "result": [
                nh_category_book(10, &[1]),
                nh_category_book(11, &[2]),
                nh_category_book(12, &[3])
            ]
        })
        .to_string(),
    );
    respond(
        200,
        json!([
            {"id":1,"type":"language","name":"english"},
            {"id":2,"type":"language","name":"chinese"},
            {"id":3,"type":"language","name":"japanese"}
        ])
        .to_string(),
    );
    let nh_page = discover(Site::Nh, Feed::Newest, &Query::default(), None, &nh_multi)?;
    assert_eq!(
        nh_page
            .rows
            .iter()
            .map(|g| g.title.as_str())
            .collect::<Vec<_>>(),
        ["Book 10", "Book 12"]
    );
    let nh_reqs = sent();
    assert_eq!(
        nh_reqs[1].uri(),
        "https://nhentai.net/api/v2/galleries?page=1"
    );

    let nh_none = Advanced {
        languages: vec!["english".into(), "korean".into()],
        ..Default::default()
    };
    respond(
        200,
        json!({
            "num_pages": 1,
            "per_page": 25,
            "total": 1,
            "result": [nh_category_book(15, &[2])]
        })
        .to_string(),
    );
    respond(
        200,
        json!([{"id":2,"type":"language","name":"chinese"}]).to_string(),
    );
    let empty_nh = discover(Site::Nh, Feed::Newest, &Query::default(), None, &nh_none)?;
    assert!(empty_nh.rows.is_empty());
    let _ = sent();
    Ok(())
}
