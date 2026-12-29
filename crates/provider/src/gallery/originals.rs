use super::*;
use std::io::{BufReader, Read};

const NOT_OFFERED: &str = "Original unavailable. Check permission or select the regular version.";

pub fn original_link(g: &Gallery, n: usize, html: &str) -> Result<String> {
    Ok(full_image(g, n, &Html::parse_document(html))?
        .context(NOT_OFFERED)?
        .into())
}

fn full_image(g: &Gallery, n: usize, doc: &Html) -> Result<Option<Url>> {
    ensure!(
        g.site == Site::Ex && (1..=g.pages).contains(&n),
        "Invalid original page"
    );
    let (id, _) = identity(g)?;
    let links = css("#i6 a[href*='fullimg.php']");
    let mut links = doc.select(&links);
    let Some(link) = links.next() else {
        return Ok(None);
    };
    ensure!(links.next().is_none(), "Invalid original link");
    let label = link.text().collect::<String>().to_lowercase();
    ensure!(
        !label.contains("gp") && !label.contains("credit"),
        "Original requires GP. No purchase made."
    );
    let href = link.attr("href").unwrap_or_default();
    let url = if href.starts_with("fullimg.php?") {
        same_site(g.site, &format!("/{href}"))?
    } else {
        same_site(g.site, href)?
    };
    ensure!(
        url.path() == "/fullimg.php" && url.fragment().is_none(),
        "Invalid original link"
    );
    let params = url.query_pairs().collect::<Vec<_>>();
    ensure!(
        params.len() == 3
            && params
                .iter()
                .any(|(k, v)| k == "gid" && v.parse::<u64>() == Ok(id))
            && params
                .iter()
                .any(|(k, v)| k == "page" && v.parse::<usize>() == Ok(n))
            && params.iter().any(|(k, v)| k == "key" && key(v)),
        "Incorrect original page or extra action"
    );
    Ok(Some(url))
}

pub(crate) fn source_hash(site: Site, doc: &Html) -> Result<Option<String>> {
    let links = css("#i6 a[href*='f_shash=']");
    let mut links = doc.select(&links);
    let Some(link) = links.next() else {
        return Ok(None);
    };
    ensure!(links.next().is_none(), NOT_OFFERED);
    let url = same_site(site, link.attr("href").context(NOT_OFFERED)?)?;
    Ok(Some(
        advanced::image_lookup_result(site, url.as_str())?.to_ascii_lowercase(),
    ))
}

// An unscaled page can have no separate original link. Never guess from pixel dimensions:
// only accept the displayed file when it is byte-for-byte the source identified by the site.
fn verified_page(
    site: Site,
    path: &str,
    doc: &Html,
    listed: Option<String>,
    out: &mut dyn Store,
) -> Result<()> {
    let lookup = source_hash(site, doc)?;
    ensure!(
        lookup.is_none() || listed.is_none() || lookup == listed,
        NOT_OFFERED
    );
    let hash = lookup.or(listed).context(NOT_OFFERED)?;
    let (url, reload) = page_image(doc)?;
    fetch_image(site, path, &url, reload, out)?;
    let size = out.seek(std::io::SeekFrom::End(0))?;
    out.rewind()?;
    ensure!(advanced::image_hash(out, size)? == hash, NOT_OFFERED);
    Ok(())
}

pub fn original_bytes(bytes: Vec<u8>) -> Result<Vec<u8>> {
    ensure!(
        !bytes.is_empty(),
        "Provider returned an empty original. Refresh and try again."
    );
    if validate_image(&bytes).is_ok() {
        return Ok(bytes);
    }
    Err(refusal(&bytes[..bytes.len().min(REFUSAL_BYTES)]))
}

const REFUSAL_BYTES: usize = 65_536;

pub(crate) fn refusal(answer: &[u8]) -> anyhow::Error {
    let hint = String::from_utf8_lossy(answer);
    let reason = if hint.contains("during peak hours requires GP") {
        "Original requires GP during peak hours. Try later."
    } else if hint.contains("reached the image limit") || hint.contains("download quota") {
        "Image quota exhausted. Try later."
    } else if hint.contains(
        "Downloading original files of this gallery requires GP, and you do not have enough.",
    ) {
        "Old gallery: original requires GP. No purchase made."
    } else if hint.contains("requires GP") {
        "Original requires GP. No purchase made."
    } else if hint.contains("Invalid token") {
        "Original link expired. Refresh the gallery."
    } else {
        "Original unavailable. Check gallery access."
    };
    anyhow::anyhow!(reason)
}

pub fn original_page(g: &Gallery, n: usize) -> Result<Vec<u8>> {
    in_memory(|out| original_into(g, n, out))
}

pub(crate) fn original_into(g: &Gallery, n: usize, out: &mut dyn Store) -> Result<()> {
    ensure!((1..=g.pages).contains(&n), "Invalid original page");
    if g.site == Site::Nh {
        return page_into(g, n, out);
    }
    let session = scope(g.site)?;
    let page = linked_page(g, n)?;
    let link = same_site(g.site, &page.url)?;
    let raw = request(g.site, link.path())?;
    let doc = Html::parse_document(&raw);
    ensure!(session == scope(g.site)?, "Sign-in changed. Refresh first.");
    let Some(url) = full_image(g, n, &doc)? else {
        verified_page(g.site, link.path(), &doc, page.original_hash, out)?;
        ensure!(session == scope(g.site)?, "Sign-in changed. Refresh first.");
        return Ok(());
    };
    let mut response = transport::original(&url, session)?;
    if response.status().is_redirection() {
        let target = response
            .headers()
            .get("location")
            .and_then(|v| v.to_str().ok())
            .context("Original redirect unavailable")?;
        let host = if target.starts_with('/') && !target.starts_with("//") {
            same_site(g.site, target)?
        } else {
            transport::secure_url(target)?
        };
        ensure!(
            host.host_str().is_some_and(|h| [
                "hath.network",
                "ehgt.org",
                "exhentai.org",
                "e-hentai.org"
            ]
            .iter()
            .any(|root| h == *root || h.ends_with(&format!(".{root}"))))
                && host.fragment().is_none()
                && !host.path().to_ascii_lowercase().contains(".php"),
            "Untrusted original host"
        );
        return media_into(host.as_str(), out);
    }
    ensure!(
        response.status().is_success(),
        "Original access unavailable"
    );
    let size = receive(response.body_mut(), out).context("Cannot read original image")?;
    ensure!(
        size > 0,
        "Provider returned an empty original. Refresh and try again."
    );
    out.rewind()?;
    if validate_picture(BufReader::new(&mut *out)).is_ok() {
        return Ok(());
    }
    out.rewind()?;
    let mut answer = Vec::new();
    out.take(REFUSAL_BYTES as u64).read_to_end(&mut answer)?;
    Err(refusal(&answer))
}
