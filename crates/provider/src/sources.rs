use super::{
    account, css,
    gallery::{identity, same_site},
    local,
    transport::https,
};
use anyhow::{Context, Result, bail, ensure};
use koma_domain::{Gallery, Site};
use scraper::{ElementRef, Html};
use serde_json::Value;
use std::{
    fs,
    hash::{BuildHasher, RandomState},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{
        LazyLock,
        atomic::{AtomicBool, Ordering},
    },
    time::{Instant, SystemTime, UNIX_EPOCH},
};
use ureq::{
    Body,
    http::{Request, Response},
};
use url::Url;

mod bot;
#[cfg(test)]
mod cases;
mod jobs;
mod queue;
use bot::BotRoute;
pub use bot::{Bot, CheckIn, Protocol};
pub use jobs::{ArchiveJob, Progress};
pub use koma_domain::KeptArchive;
pub use queue::{ArchiveQueue, Ask, JobState, open_torrent};

#[cfg(not(test))]
use account::session;
#[cfg(test)]
use tests::{send, session};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Archives,
    Torrents,
}

#[derive(PartialEq, Eq)]
enum Action {
    Unlock { original: bool, price: String },
    Bot(u64),
    Continue(Url),
    Invalidate,
    Hath(String),
    Torrent(Url, String),
    Issue(&'static str),
}

#[derive(PartialEq, Eq)]
pub struct Offer {
    pub title: String,
    pub detail: String,
    pub outdated: bool,
    action: Action,
}

impl Offer {
    fn new(title: impl Into<String>, detail: impl Into<String>, action: Action) -> Self {
        Self {
            title: title.into(),
            detail: detail.into(),
            action,
            outdated: false,
        }
    }
    pub fn magnet(&self) -> Option<String> {
        if let Action::Torrent(_, hash) = &self.action {
            Some(format!("magnet:?xt=urn:btih:{hash}"))
        } else {
            None
        }
    }
    pub fn archive(&self) -> bool {
        matches!(
            self.action,
            Action::Unlock { .. }
                | Action::Continue(_)
                | Action::Issue("zip" | "cbz")
                | Action::Bot(_)
        )
    }
    pub fn archive_price(&self) -> Option<&str> {
        match &self.action {
            Action::Unlock { price, .. } => Some(price),
            _ => None,
        }
    }
    pub fn authorization(&self) -> &'static str {
        match &self.action {
            Action::Bot(_) => "Authorize bot cost and resolve once",
            Action::Unlock { price, .. } if !free(price) => "Authorize {price} and download",
            Action::Invalidate => "Invalidate archive sessions",
            Action::Hath(_) => "Authorize the displayed cost and send to H@H",
            Action::Torrent(..) | Action::Issue("torrent") => "Save torrent file only",
            _ => "Download site archive",
        }
    }
}

pub enum Outcome {
    Book(Gallery),
    Pages(Gallery),
    Torrent(PathBuf),
    Provider(String),
}

pub struct Listing {
    book: Gallery,
    endpoint: Url,
    scope: u64,
    bot: Option<Bot>,
    loaded: Instant,
    balance: String,
    offers: Vec<Offer>,
}

#[derive(Debug)]
struct Expired;
impl std::fmt::Display for Expired {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("File or session expired. Refresh before authorizing another request.")
    }
}

impl std::error::Error for Expired {}

fn check(cancel: &AtomicBool) -> Result<()> {
    ensure!(
        !cancel.load(Ordering::Acquire),
        "Stopped locally. Check the provider before submitting again."
    );
    Ok(())
}

#[cfg(not(test))]
fn send(req: Request<Vec<u8>>) -> Result<Response<Body>> {
    let (mut client, _, generation) = super::connection::snapshot()?;
    if let Some(BotRoute(false)) = req.extensions().get::<BotRoute>() {
        let limits = client.config().timeouts();
        client = super::connection::requests()
            .proxy(None)
            .timeout_global(limits.global)
            .timeout_connect(limits.connect)
            .timeout_resolve(limits.resolve)
            .timeout_recv_response(limits.recv_response)
            .timeout_per_read(client.config().timeout_per_read())
            .tls_config(client.config().tls_config().clone())
            .build()
            .new_agent();
    }
    let request = client
        .configure_request(req)
        .http_status_as_error(false)
        .build();
    let result = if request.method() == "GET" {
        client.run(request.map(|_| ()))
    } else {
        client.run(request)
    };
    ensure!(
        super::connection::snapshot()?.2 == generation,
        "Connection changed. Check provider status before submitting again."
    );
    result.map_err(|_| {
        anyhow::anyhow!("Connection interrupted. Check provider status before submitting again.")
    })
}

type Header = Option<(&'static str, String)>;
static KEYS: LazyLock<RandomState> = LazyLock::new(RandomState::new);
fn auth(site: Site) -> Result<(u64, Header)> {
    let header = account::header(site, &session(site)?);
    ensure!(
        header.is_some(),
        "Sign in to {} to request files.",
        site.name()
    );
    Ok((KEYS.hash_one(&header), header))
}

fn exchange(url: &Url, account: Option<(Site, u64)>, form: Option<&str>) -> Result<Body> {
    let mut req = Request::builder().uri(url.as_str());
    if let Some((site, expected)) = account {
        ensure!(url.host_str() == Some(site.host()), "Unexpected provider");
        let (scope, header) = auth(site)?;
        ensure!(expected == scope, "Account changed. Refresh the choices.");
        if let Some((k, v)) = header {
            req = req.header(k, account::confidential(&v)?);
        }
    }
    if let Some(body) = form {
        req = req.method("POST");
        if !body.is_empty() {
            req = req.header("Content-Type", "application/x-www-form-urlencoded");
        }
    }
    let response = send(
        req.body(form.unwrap_or_default().as_bytes().to_vec())
            .context("Invalid source request")?,
    )?;
    match response.status().as_u16() {
        200 => Ok(response.into_body()),
        401 | 403 => bail!("Access denied. Check your sign-in and download permissions."),
        404 | 410 => Err(Expired.into()),
        429 => bail!("Too many requests. Try again later."),
        n => bail!("Provider returned HTTP {n}. Check provider status before submitting again."),
    }
}

fn text(mut body: Body) -> Result<String> {
    body.with_config()
        .limit(6_000_000)
        .read_to_string()
        .context("Cannot read source information")
}

fn label(el: ElementRef<'_>) -> String {
    el.text()
        .flat_map(str::split_whitespace)
        .collect::<Vec<_>>()
        .join(" ")
}
fn field(el: ElementRef<'_>, selector: &str) -> String {
    el.select(&css(selector))
        .next()
        .map(label)
        .unwrap_or_default()
}

fn archiver(g: &Gallery, raw: &str, id: u64, token: &str) -> Result<Url> {
    let html = Html::parse_document(raw);
    let link = html
        .select(&css("#gd5 a[onclick]"))
        .filter_map(|a| a.attr("onclick")?.split('\'').nth(1))
        .find(|url| url.contains("archiver.php?"))
        .context("Site archive unavailable. Check access.")?;
    let url = same_site(g.site, link)?;
    let mut gid = false;
    let mut key = false;
    ensure!(
        url.path() == "/archiver.php" && url.fragment().is_none(),
        "Invalid archive endpoint"
    );
    for (name, value) in url.query_pairs() {
        match name.as_ref() {
            "gid" if !gid && value.parse::<u64>() == Ok(id) => gid = true,
            "token" if !key && value == token => key = true,
            "or" => {}
            _ => bail!("Mismatched archive endpoint"),
        }
    }
    ensure!(gid && key, "Missing archive identity");
    Ok(url)
}

fn file_url(site: Site, raw: &str, torrent: bool) -> Result<Url> {
    let url = https(raw)?;
    let host = url.host_str().context("Unknown file server")?;
    let allowed = match site {
        Site::Nh => host == "nhentai.net" || host.ends_with(".nhentai.net"),
        Site::Ex if torrent => host == "ehtracker.org" || host == site.host(),
        Site::Ex => {
            host == site.host()
                || host.ends_with(".e-hentai.org")
                || host.ends_with(".exhentai.org")
                || host.ends_with(".hath.network")
        }
        Site::Local => false,
    };
    ensure!(allowed && url.fragment().is_none(), "Untrusted file server");
    Ok(url)
}

fn continuation(site: Site, html: &Html) -> Result<Option<Url>> {
    html.select(&css("#continue > a[href]"))
        .find_map(|a| a.attr("href"))
        .map(|href| file_url(site, href, false))
        .transpose()
}

fn free(value: &str) -> bool {
    matches!(
        value.trim().to_ascii_lowercase().as_str(),
        "free" | "free!" | "0"
    )
}

fn price(value: &str) -> bool {
    let lower = value.trim().to_ascii_lowercase();
    let mut words = lower.split_whitespace();
    free(value)
        || (words
            .next()
            .is_some_and(|n| n.replace(',', "").parse::<u64>().is_ok())
            && matches!(words.next(), Some("gp" | "credits"))
            && words.next().is_none())
}

fn quotes(site: Site, raw: &str) -> Result<(String, Vec<Offer>)> {
    let html = Html::parse_document(raw);
    let mut offers = vec![];
    let balance = html
        .select(&css("#db > p"))
        .map(label)
        .find(|s| s.contains(" GP") || s.contains(" Credits"))
        .unwrap_or_else(|| "Balance unavailable".into());
    if let Some(link) = continuation(site, &html)? {
        offers.push(Offer::new(
            "Existing archive session",
            "Continue without another unlock",
            Action::Continue(link),
        ));
    }
    for panel in html.select(&css("#db > div > div")) {
        let cost = field(panel, "div > strong");
        let size = field(panel, "p > strong");
        if !price(&cost) || size.is_empty() {
            continue;
        }
        let inputs = panel
            .select(&css("form input"))
            .filter_map(|i| i.attr("value"))
            .collect::<Vec<_>>();
        if inputs.iter().any(|v| v.contains("Insufficient Funds"))
            || panel.select(&css("input[disabled]")).next().is_some()
        {
            continue;
        }
        let original = if inputs.iter().any(|v| *v == "org" || v.contains("Original")) {
            true
        } else if inputs.iter().any(|v| *v == "res" || v.contains("Resample")) {
            false
        } else {
            continue;
        };
        offers.push(Offer::new(
            if original {
                "Original archive"
            } else {
                "Resampled archive"
            },
            format!("{size} · {cost}"),
            Action::Unlock {
                original,
                price: cost,
            },
        ));
    }
    for td in html.select(&css("table > tbody > tr > td")) {
        let Some(resolution) = td
            .select(&css("p:first-child a[onclick]"))
            .next()
            .and_then(|a| a.attr("onclick"))
            .and_then(|s| s.split('\'').nth(1))
        else {
            continue;
        };
        let cost = field(td, "p:nth-child(5)");
        if resolution.is_empty()
            || !resolution
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'_')
            || !price(&cost)
        {
            continue;
        }
        offers.push(Offer::new(
            format!("H@H · {}", field(td, "p:first-child")),
            format!("External client · {} · {cost}", field(td, "p:nth-child(3)")),
            Action::Hath(resolution.into()),
        ));
    }
    if html
        .select(&css("input[name=invalidate_sessions], #continue > a[href]"))
        .next()
        .is_some()
    {
        offers.push(Offer::new(
            "Cancel provider sessions",
            "Invalidates existing archive links. A new unlock may cost more.",
            Action::Invalidate,
        ));
    }
    ensure!(
        !offers.is_empty(),
        "No usable archive offers. Check sign-in, funds and gallery access."
    );
    Ok((balance, offers))
}

fn torrents(site: Site, raw: &str) -> Result<Vec<Offer>> {
    let html = Html::parse_document(raw);
    let root = html
        .select(&css("#torrentinfo"))
        .next()
        .context("Torrent list unavailable. Check gallery access.")?;
    let mut offers = vec![];
    for form in root.select(&css("form")) {
        if form.select(&css("tr:nth-child(4) td > a")).next().is_none() {
            continue;
        }
        let Some(link) = form.select(&css("tr:nth-child(3) td > a[href]")).next() else {
            continue;
        };
        let Ok(url) = file_url(site, link.attr("href").unwrap_or_default(), true) else {
            continue;
        };
        let Some(hash) = url
            .path()
            .rsplit('/')
            .next()
            .and_then(|s| s.strip_suffix(".torrent"))
            .filter(|s| s.len() == 40 && s.bytes().all(|c| c.is_ascii_hexdigit()))
            .map(str::to_owned)
        else {
            continue;
        };
        let outdated = form
            .select(&css("tr:first-child td:first-child span:nth-child(2)"))
            .next()
            .and_then(|s| s.attr("style"))
            .is_some_and(|s| s.replace(' ', "").contains("color:red"));
        let mut item = Offer::new(
            label(link),
            format!(
                "{} · {}",
                field(form, "tr:first-child"),
                field(form, "tr:nth-child(2)")
            ),
            Action::Torrent(url, hash),
        );
        item.outdated = outdated;
        offers.push(item);
    }
    offers.sort_by_key(|s| s.outdated);
    Ok(offers)
}

pub fn preview(g: &Gallery, source: Source) -> Result<Listing> {
    let (id, token) = identity(g)?;
    let (scope, _) = auth(g.site)?;
    let account = Some((g.site, scope));
    let (endpoint, balance, offers) = if g.site == Site::Nh {
        let formats: &[&'static str] = if source == Source::Archives {
            &["zip", "cbz"]
        } else {
            &["torrent"]
        };
        let offers = formats
            .iter()
            .map(|format| {
                Offer::new(
                    format.to_uppercase(),
                    "Ask nhentai for a temporary link. Account permissions apply.",
                    Action::Issue(format),
                )
            })
            .collect();
        (
            same_site(g.site, &format!("/api/v2/galleries/{id}/download"))?,
            String::new(),
            offers,
        )
    } else if source == Source::Torrents {
        let url = same_site(g.site, &format!("/gallerytorrents.php?gid={id}&t={token}"))?;
        let offers = torrents(g.site, &text(exchange(&url, account, None)?)?)?;
        (url, String::new(), offers)
    } else {
        let gallery = same_site(g.site, &format!("/g/{id}/{token}/"))?;
        let url = archiver(g, &text(exchange(&gallery, account, None)?)?, id, &token)?;
        let (balance, offers) = quotes(g.site, &text(exchange(&url, account, None)?)?)?;
        (url, balance, offers)
    };
    Ok(Listing {
        book: g.clone(),
        endpoint,
        scope,
        bot: None,
        loaded: Instant::now(),
        balance,
        offers,
    })
}

impl Listing {
    pub fn offers(&self) -> &[Offer] {
        &self.offers
    }
    pub fn preferred(&self, original: bool) -> Option<usize> {
        let place = |wanted: &dyn Fn(&Action) -> bool| {
            self.offers.iter().position(|offer| wanted(&offer.action))
        };
        place(&|action| matches!(action, Action::Continue(_)))
            .or_else(|| place(&|action| matches!(action, Action::Unlock { original: size, .. } if *size == original)))
            .or_else(|| place(&|action| matches!(action, Action::Bot(_) | Action::Issue("zip"))))
    }
    pub fn balance(&self) -> &str {
        &self.balance
    }

    pub fn authorize(
        self,
        index: usize,
        folder: &Path,
        cancel: &AtomicBool,
        progress: impl FnMut(u64),
    ) -> Result<Outcome> {
        let mut progress = progress;
        self.job(index, folder, false)?.run(cancel, 0, false, |p| {
            if let Progress::Bytes(n) = p {
                progress(n)
            }
        })
    }
}

fn download_link(site: Site, page: &Url, cancel: &AtomicBool) -> Result<Url> {
    check(cancel)?;
    let raw = text(exchange(page, None, None)?)?;
    let html = Html::parse_document(&raw);
    let path = html
        .select(&css("#db > p > a[href]"))
        .find_map(|link| link.attr("href"))
        .context("File not ready. Refresh the existing session without paying again.")?;
    let url = file_url(site, page.join(path)?.as_str(), false)?;
    ensure!(page.origin() == url.origin(), "Unexpected archive server");
    Ok(url)
}

pub fn extract(book: &Gallery, cancel: &AtomicBool) -> Result<Gallery> {
    jobs::extract_pages(book, cancel, 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::{cell::RefCell, collections::VecDeque, io::Cursor};

    #[derive(Default)]
    struct Fixture {
        sent: Vec<Request<Vec<u8>>>,
        replies: VecDeque<Vec<u8>>,
        changed: bool,
    }
    thread_local! { static HTTP: RefCell<Fixture> = RefCell::default(); }
    pub(super) fn session(site: Site) -> Result<Value> {
        if HTTP.with_borrow(|f| f.changed) {
            return Ok(Value::Null);
        }
        Ok(if site == Site::Nh {
            json!({"access_token":"sample"})
        } else {
            json!({"cookie":"ipb_member_id=123; ipb_pass_hash=sample"})
        })
    }
    pub(super) fn send(req: Request<Vec<u8>>) -> Result<Response<Body>> {
        HTTP.with_borrow_mut(|f| {
            f.sent.push(req);
            let data = f.replies.pop_front().expect("unexpected source request");
            let status = if data == GONE.as_bytes() { 410 } else { 200 };
            let mut response = Response::new(Body::builder().data(data));
            *response.status_mut() = ureq::http::StatusCode::from_u16(status)?;
            Ok(response)
        })
    }
    pub(super) fn change_login() {
        HTTP.with_borrow_mut(|f| f.changed = true);
    }
    pub(super) const GONE: &str = "410 Gone";
    pub(super) fn reply(data: impl Into<Vec<u8>>) {
        HTTP.with_borrow_mut(|f| f.replies.push_back(data.into()));
    }
    pub(super) fn sent() -> Vec<Request<Vec<u8>>> {
        HTTP.with_borrow_mut(|f| {
            assert!(f.replies.is_empty());
            f.changed = false;
            std::mem::take(&mut f.sent)
        })
    }
    pub(super) fn book(site: Site) -> Gallery {
        let token = if site == Site::Nh { "" } else { "abc/" };
        Gallery {
            site,
            title: "Rain".into(),
            url: format!("https://{}/g/7/{token}", site.host()),
            pages: 1,
            tags: vec![],
            cover: String::new(),
        }
    }
    pub(super) const DETAILS: &str = r#"<div id="gd5"><a onclick="popUp('https://exhentai.org/archiver.php?gid=7&amp;token=abc&amp;or=15')">Archive</a></div>"#;
    pub(super) const QUOTE: &str = r#"<div id="db"><div><div><div><strong>12 GP</strong></div><p><strong>1 MB</strong></p><form><input name="dltype" value="org"><div><input value="Download Original Archive"></div></form></div><div></div><div><div><strong>Free!</strong></div><p><strong>500 KB</strong></p><form><input name="dltype" value="res"><div><input value="Download Resample Archive"></div></form></div></div><p></p><p></p><p>You have 3,500 GP and 8 Credits</p><table><tr><td><p><a onclick="return do_hath('1280')">1280 px</a></p><p></p><p>1 MB</p><p></p><p>3 GP</p></td></tr></table></div>"#;
    pub(super) fn archive() -> Result<Vec<u8>> {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        zip.start_file("1.png", zip::write::SimpleFileOptions::default())?;
        let mut png = Cursor::new(vec![]);
        image::DynamicImage::new_rgb8(2, 2).write_to(&mut png, image::ImageFormat::Png)?;
        zip.write_all(png.get_ref())?;
        Ok(zip.finish()?.into_inner())
    }
    #[test]
    fn preview_is_read_only_and_changed_cost_or_account_stops_authorization() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let g = book(Site::Ex);
        for changed_account in [false, true] {
            reply(DETAILS);
            reply(QUOTE);
            let list = preview(&g, Source::Archives)?;
            assert_eq!(list.offers().len(), 3);
            assert!(list.balance().contains("3,500 GP"));
            assert!(list.offers()[0].detail.contains("12 GP"));
            assert!(sent().iter().all(|r| r.method() == "GET"));
            if changed_account {
                change_login();
            } else {
                reply(QUOTE.replace("12 GP", "100 GP"));
            }
            assert!(
                list.authorize(0, dir.path(), &AtomicBool::new(false), |_| {})
                    .is_err()
            );
            assert!(sent().iter().all(|r| r.method() == "GET"));
        }
        assert_eq!(fs::read_dir(dir.path())?.count(), 0);
        Ok(())
    }
    #[test]
    fn official_zip_is_separate_validated_readable_and_retained_on_extraction() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let g = book(Site::Ex);
        let managed = crate::archive_path(&g, dir.path())?;
        fs::write(&managed, b"saved")?;
        reply(DETAILS);
        reply(QUOTE);
        reply(QUOTE);
        reply(
            r#"<div id="continue"><a href="https://dl.e-hentai.org/archive/start">Get</a></div>"#,
        );
        reply(r#"<div id="db"><p><a href="/archive/download">Go</a></p></div>"#);
        let original = archive()?;
        reply(original.clone());
        let cancel = AtomicBool::new(false);
        let result = preview(&g, Source::Archives)?.authorize(1, dir.path(), &cancel, |_| {})?;
        let Outcome::Book(saved) = result else {
            panic!()
        };
        assert_eq!(saved.site, Site::Local);
        assert_eq!(fs::read(&saved.url)?, original);
        let pages = extract(&saved, &cancel)?;
        assert_eq!(local::read_page(&pages, 1)?, local::read_page(&saved, 1)?);
        assert_eq!(fs::read(&saved.url)?, original);
        assert_eq!(fs::read(managed)?, b"saved");
        let requests = sent();
        assert_eq!(requests[3].method(), "POST");
        assert_eq!(
            requests[3].body(),
            b"dltype=res&dlcheck=Download+Resample+Archive"
        );
        assert_eq!(
            requests[3].headers()["content-type"],
            "application/x-www-form-urlencoded"
        );
        assert!(
            requests[4..]
                .iter()
                .all(|r| !r.headers().contains_key("cookie"))
        );
        reply(DETAILS);
        reply(QUOTE);
        assert!(
            preview(&g, Source::Archives)?
                .authorize(1, dir.path(), &cancel, |_| {})
                .is_err()
        );
        assert!(sent().iter().all(|r| r.method() == "GET"));
        Ok(())
    }
    #[test]
    fn separate_hath_and_session_cancellation_require_one_explicit_form_each() -> Result<()> {
        let dir = tempfile::tempdir()?;
        for (quote, body) in [
            (QUOTE, "hathdl_xres=1280"),
            (
                r#"<div id="db"><form><input name="invalidate_sessions" value="1"></form></div>"#,
                "invalidate_sessions=1",
            ),
        ] {
            reply(DETAILS);
            reply(quote);
            reply(quote);
            reply("<div id='db'><p>Request processed</p></div>");
            let list = preview(&book(Site::Ex), Source::Archives)?;
            let i = list.offers().len() - 1;
            assert!(matches!(
                list.authorize(i, dir.path(), &AtomicBool::new(false), |_| {})?,
                Outcome::Provider(_)
            ));
            let reqs = sent();
            assert_eq!(reqs.iter().filter(|r| r.method() == "POST").count(), 1);
            assert_eq!(reqs.last().unwrap().body(), body.as_bytes());
        }
        Ok(())
    }
    #[test]
    fn torrent_listing_marks_outdated_and_never_launches_a_client() -> Result<()> {
        let hash = "0123456789abcdef0123456789abcdef01234567";
        reply(format!(
            r#"<div id="torrentinfo"><div><form><div><table><tr><td><span>Posted:</span><span style="color:red">Yesterday</span></td><td>Seeds: 4</td></tr><tr><td>Uploader: Guest</td></tr><tr><td><a href="https://ehtracker.org/get/3/{hash}.torrent">Rain</a></td></tr><tr><td><a>Report</a></td></tr></table></div></form></div></div>"#
        ));
        let listing = preview(&book(Site::Ex), Source::Torrents)?;
        assert_eq!(listing.offers().len(), 1);
        let torrent = &listing.offers()[0];
        assert!(torrent.outdated);
        assert_eq!(
            torrent.magnet(),
            Some(format!("magnet:?xt=urn:btih:{hash}"))
        );
        let requests = sent();
        assert_eq!(requests.len(), 1);
        assert_eq!(
            requests[0].uri().to_string(),
            "https://exhentai.org/gallerytorrents.php?gid=7&t=abc"
        );
        Ok(())
    }
    #[test]
    fn nhentai_respects_expiry_target_and_cancellation_without_leaking_credentials() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let g = book(Site::Nh);
        for (host, expiry, fetch) in [
            ("nhentai.net.example.org", 9999999999u64, false),
            ("nhentai.net", 1, false),
            ("files.nhentai.net", 9999999999, true),
        ] {
            let listing = preview(&g, Source::Archives)?;
            assert!(sent().is_empty());
            reply(json!({"url":format!("https://{host}/file"),"expires_at":expiry}).to_string());
            if fetch {
                reply(archive()?);
            }
            let cancel = AtomicBool::new(false);
            assert!(
                listing
                    .authorize(0, dir.path(), &cancel, |_| cancel
                        .store(true, Ordering::Release))
                    .is_err()
            );
            let requests = sent();
            assert_eq!(requests[0].method(), "POST");
            assert_eq!(
                requests[0].uri().to_string(),
                "https://nhentai.net/api/v2/galleries/7/download?format=zip"
            );
            assert_eq!(requests[0].headers()["authorization"], "User sample");
            if fetch {
                assert!(!requests[1].headers().contains_key("authorization"));
            }
            assert_eq!(fs::read_dir(dir.path())?.count(), 0);
        }
        Ok(())
    }
    #[test]
    fn nhentai_torrent_saves_only_the_requested_file_and_does_not_overwrite() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let g = book(Site::Nh);
        let data =
            b"d4:infod6:lengthi1e4:name1:x12:piece lengthi1e6:pieces20:abcdefghij0123456789ee";
        let cancel = AtomicBool::new(false);
        for bytes in [b"<html>Login required</html>".as_slice(), data.as_slice()] {
            reply(
                json!({"url":"https://files.nhentai.net/a.torrent","expires_at":9999999999u64})
                    .to_string(),
            );
            reply(bytes);
            let result = preview(&g, Source::Torrents)?.authorize(0, dir.path(), &cancel, |_| {});
            if bytes == data {
                let Outcome::Torrent(path) = result? else {
                    panic!()
                };
                assert_eq!(fs::read(path)?, data);
            } else {
                assert!(result.is_err());
                assert_eq!(fs::read_dir(dir.path())?.count(), 0);
            }
            let requests = sent();
            assert_eq!(requests[0].uri().query(), Some("format=torrent"));
            assert_eq!(requests.len(), 2);
        }
        assert!(
            preview(&g, Source::Torrents)?
                .authorize(0, dir.path(), &cancel, |_| {})
                .is_err()
        );
        assert!(sent().is_empty());
        assert_eq!(fs::read_dir(dir.path())?.count(), 1);
        Ok(())
    }

    #[test]
    fn foreign_or_mismatched_archiver_cannot_receive_a_request() {
        for bad in [
            DETAILS.replace("exhentai.org", "exhentai.org.invalid"),
            DETAILS.replace("gid=7", "gid=9"),
            DETAILS.replace("token=abc", "token=wrong"),
        ] {
            reply(bad);
            assert!(preview(&book(Site::Ex), Source::Archives).is_err());
            assert_eq!(sent().len(), 1);
        }
    }
}
