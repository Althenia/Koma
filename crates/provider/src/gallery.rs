use super::*;
use anyhow::bail;
use std::{collections::BTreeMap, sync::Arc};
use transport::{Cache, Store, Unavailable, https, in_memory, media_into, receive, scope};

pub(super) fn on_host(host: &str, href: &str) -> Result<Url> {
    let url = if href.starts_with('/') && !href.starts_with("//") {
        https(&format!("https://{host}{href}"))?
    } else {
        https(href)?
    };
    ensure!(url.host_str() == Some(host), "Unexpected provider link");
    Ok(url)
}

pub(super) fn same_site(site: Site, href: &str) -> Result<Url> {
    ensure!(site != Site::Local, "Unexpected provider link");
    if href.starts_with('?') {
        return on_host(site.host(), &format!("/{href}"));
    }
    on_host(site.host(), href)
}

fn source(url: &Url) -> Result<Site> {
    if url.host_str() == Some(transport::FORUM_HOST) {
        return Ok(Site::Ex);
    }
    Site::ALL
        .into_iter()
        .find(|site| Some(site.host()) == url.host_str())
        .context("Unsupported gallery source")
}

fn number(raw: &str) -> Result<u64> {
    ensure!(
        raw.bytes().all(|c| c.is_ascii_digit()),
        "Invalid gallery or page number"
    );
    raw.parse::<u64>()
        .ok()
        .filter(|n| *n > 0)
        .context("Invalid gallery or page number")
}

fn key(raw: &str) -> bool {
    !raw.is_empty()
        && raw.len() <= 64
        && raw
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
}

fn gallery_id(site: Site, path: &str) -> Result<(u64, String)> {
    let parts = path.trim_end_matches('/').split('/').collect::<Vec<_>>();
    match parts.as_slice() {
        ["", "g", id] if site == Site::Nh => Ok((number(id)?, String::new())),
        ["", "g", id, token] if site == Site::Ex && key(token) => {
            Ok((number(id)?, token.to_string()))
        }
        _ => bail!("Invalid gallery link"),
    }
}

pub(super) fn identity(g: &Gallery) -> Result<(u64, String)> {
    let url = https(&g.url)?;
    ensure!(
        url.host_str() == Some(g.site.host()),
        "Invalid gallery source"
    );
    gallery_id(g.site, url.path())
}

fn image_id(path: &str) -> Result<(u64, usize)> {
    let Some((key_part, pair)) = path
        .trim_end_matches('/')
        .strip_prefix("/s/")
        .and_then(|s| s.split_once('/'))
    else {
        bail!("Invalid page link")
    };
    ensure!(key(key_part), "Invalid page key");
    let (id, n) = pair.split_once('-').context("Invalid page number")?;
    Ok((number(id)?, usize::try_from(number(n)?)?))
}

pub fn gallery_link(raw: &str) -> Result<String> {
    ensure!(raw.len() <= 2048, "Invalid gallery link");
    let mut url = https(raw.trim())?;
    let site = source(&url)?;
    let path = url.path().trim_end_matches('/');
    if site == Site::Nh && path.split('/').count() == 4 {
        let (base, n) = path.rsplit_once('/').context("Invalid gallery link")?;
        number(n)?;
        gallery_id(site, base)?;
    } else if site != Site::Nh && path.starts_with("/s/") {
        image_id(path)?;
    } else {
        gallery_id(site, path)?;
    }
    url.set_host(Some(site.host()))?;
    url.set_fragment(None);
    url.set_query(None);
    Ok(url.to_string())
}

pub fn open_link(raw: &str) -> Result<(Gallery, usize)> {
    let url = https(raw.trim())?;
    let site = source(&url)?;
    let path = url.path().trim_end_matches('/');
    let (id, n) = if site == Site::Nh && path.split('/').count() == 4 {
        let (base, n) = path.rsplit_once('/').context("Invalid gallery link")?;
        (gallery_id(site, base)?, usize::try_from(number(n)?)?)
    } else if site != Site::Nh && path.starts_with("/s/") {
        let (gid, n) = image_id(path)?;
        let html = Html::parse_document(&request(site, path)?);
        let id = html
            .select(&css("#i5 a[href], #i6 a[href]"))
            .filter_map(|a| same_site(site, a.attr("href")?).ok())
            .filter_map(|u| gallery_id(site, u.path()).ok())
            .find(|(id, _)| *id == gid)
            .context("No matching gallery for this page")?;
        (id, n)
    } else {
        (gallery_id(site, path)?, 0)
    };
    let book = load(site, id)?;
    ensure!(n <= book.pages, "Page outside gallery");
    Ok((book, n))
}

fn load(site: Site, id: (u64, String)) -> Result<Gallery> {
    if site == Site::Nh {
        return Ok(nhentai::details(id.0, true)?.book.clone());
    }
    discovery::forum_metadata(site, std::slice::from_ref(&id))?
        .remove(&id)
        .context("Gallery unavailable. Check access.")
}

pub fn metadata(g: &Gallery) -> Result<Gallery> {
    let id = identity(g)?;
    let book = load(g.site, id)?;
    if g.site != Site::Nh {
        let session = scope(g.site)?;
        LINKS.remove_if(|(s, u, _)| *s == session && u == &book.url);
    }
    Ok(book)
}

#[derive(Clone)]
struct PageLink {
    url: String,
    original_hash: Option<String>,
}

pub(super) fn original_hash(link: scraper::ElementRef<'_>) -> Option<String> {
    static HASH: std::sync::LazyLock<Selector> = std::sync::LazyLock::new(|| css("[data-orghash]"));
    let mut matches = link.select(&HASH);
    let hash = matches.next()?.attr("data-orghash")?;
    (matches.next().is_none() && hash.len() == 40 && hash.bytes().all(|c| c.is_ascii_hexdigit()))
        .then(|| hash.to_ascii_lowercase())
}

type Index = BTreeMap<usize, PageLink>;
static LINKS: Cache<(u64, String, usize), Arc<Index>> = Cache::new();

pub(super) fn clear_links(expired_only: bool) -> usize {
    LINKS.clear(expired_only)
}

fn page_links(g: &Gallery, id: u64, token: &str, p: usize) -> Result<Arc<Index>> {
    let base = format!("/g/{id}/{token}/");
    let url = format!("https://{}{base}", g.site.host());
    LINKS.get(
        (scope(g.site)?, url, p),
        64,
        connection::page_seconds(),
        || {
            let path = if p == 0 {
                base
            } else {
                format!("{base}?p={p}")
            };
            let doc = Html::parse_document(&request(g.site, &path)?);
            let mut links = Index::new();
            for a in doc.select(&css("#gdt a[href]")) {
                if let Some(href) = a.attr("href")
                    && let Ok(u) = same_site(g.site, href)
                    && let Ok((gid, n)) = image_id(u.path())
                    && gid == id
                {
                    links.insert(
                        n,
                        PageLink {
                            url: format!("https://{}{}", g.site.host(), u.path()),
                            original_hash: original_hash(a),
                        },
                    );
                }
            }
            ensure!(
                !links.is_empty(),
                "Pages unavailable. Check gallery access."
            );
            Ok(Arc::new(links))
        },
    )
}

pub fn page_link(g: &Gallery, n: usize) -> Result<String> {
    Ok(linked_page(g, n)?.url)
}

fn linked_page(g: &Gallery, n: usize) -> Result<PageLink> {
    ensure!(n > 0 && n <= g.pages, "Invalid page");
    let (id, token) = identity(g)?;
    if g.site == Site::Nh {
        return Ok(PageLink {
            url: format!("https://nhentai.net/g/{id}/{n}/"),
            original_hash: None,
        });
    }
    let first = page_links(g, id, &token, 0)?;
    if let Some(link) = first.get(&n) {
        return Ok(link.clone());
    }
    let width = first.last_key_value().context("Missing page list")?.0;
    ensure!(n > *width, "Missing page link");
    let rest = page_links(g, id, &token, (n - 1) / width)?;
    rest.get(&n).cloned().context("Missing page link")
}

fn image_source(site: Site, path: &str) -> Result<(String, Option<String>)> {
    let doc = Html::parse_document(&request(site, path)?);
    page_image(&doc)
}

fn page_image(doc: &Html) -> Result<(String, Option<String>)> {
    let source = doc
        .select(&css("img#img"))
        .next()
        .and_then(|a| a.attr("src"))
        .context("Image missing. Check access or quota.")?;
    let reload = doc
        .select(&css("#loadfail"))
        .next()
        .and_then(|a| a.attr("onclick"))
        .and_then(|js| js.split_once("nl('")?.1.split_once("')"))
        .map(|(v, _)| v)
        .filter(|v| key(v))
        .map(str::to_owned);
    Ok((source.to_owned(), reload))
}

pub fn page(g: &Gallery, n: usize) -> Result<Vec<u8>> {
    in_memory(|out| page_into(g, n, out))
}

pub(super) fn page_into(g: &Gallery, n: usize, out: &mut dyn Store) -> Result<()> {
    ensure!(n <= g.pages, "Invalid page");
    let (id, _) = identity(g)?;
    if g.site == Site::Nh {
        return nhentai::image(g, id, n, out);
    }
    if n == 0 {
        return media_into(&g.cover, out);
    }
    let link = same_site(g.site, &page_link(g, n)?)?;
    let (source, reload) = image_source(g.site, link.path()).inspect_err(|_| {
        LINKS.remove_if(|(_, u, _)| u.trim_end_matches('/') == g.url.trim_end_matches('/'));
    })?;
    fetch_image(g.site, link.path(), &source, reload, out)
}

fn fetch_image(
    site: Site,
    path: &str,
    source: &str,
    reload: Option<String>,
    out: &mut dyn Store,
) -> Result<()> {
    match (media_into(source, out), reload) {
        (Err(e), Some(key)) if e.is::<Unavailable>() => {
            let path = format!("{path}?nl={key}");
            let (next, _) = image_source(site, &path)?;
            media_into(&next, out)
        }
        (result, _) => result,
    }
}

mod details;
mod originals;
pub use details::{Details, details, newer, refresh, unavailable};
pub use originals::{original_bytes, original_link, original_page};
pub(super) use originals::{original_into, refusal, source_hash};
