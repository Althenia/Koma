use super::*;
use std::io::{BufReader, Read};

pub fn original_link(g: &Gallery, n: usize, html: &str) -> Result<String> {
    ensure!(
        g.site == Site::Ex && (1..=g.pages).contains(&n),
        "Invalid original page"
    );
    let (id, _) = identity(g)?;
    let doc = Html::parse_document(html);
    let link = doc
        .select(&css("#i6 a[href*='fullimg.php?']"))
        .next()
        .context("Original unavailable. Check permission or select the regular version.")?;
    let label = link.text().collect::<String>().to_lowercase();
    ensure!(
        !label.contains("gp") && !label.contains("credit"),
        "Original requires GP. No purchase made."
    );
    let url = same_site(g.site, link.attr("href").unwrap_or_default())?;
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
    Ok(url.into())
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
    let link = same_site(g.site, &page_link(g, n)?)?;
    let url = original_link(g, n, &request(g.site, link.path())?)?;
    let token = account::session(g.site)?;
    let (k, v) = account::header(g.site, &token).context("Sign in for originals.")?;
    let (agent, _, generation) = connection::snapshot()?;
    ensure!(session == scope(g.site)?, "Sign-in changed. Refresh first.");
    let mut response = agent
        .get(&url)
        .header(k, account::confidential(&v)?)
        .call()
        .map_err(|e| match e {
            ureq::Error::StatusCode(509) => anyhow::anyhow!("Image quota exceeded. Retry later."),
            ureq::Error::StatusCode(401 | 403) => {
                anyhow::anyhow!("Access denied for this original.")
            }
            ureq::Error::StatusCode(429) => anyhow::anyhow!("Rate limit reached. Retry later."),
            _ => anyhow::anyhow!("Cannot load the original. Check your connection."),
        })?;
    ensure!(
        generation == connection::snapshot()?.2 && session == scope(g.site)?,
        "Connection changed. Refresh first."
    );
    if matches!(response.status().as_u16(), 302 | 303) {
        let target = response
            .headers()
            .get("location")
            .and_then(|v| v.to_str().ok())
            .context("Original redirect unavailable")?;
        let host = Url::parse(target)?;
        ensure!(
            host.host_str().is_some_and(|h| [
                "hath.network",
                "ehgt.org",
                "exhentai.org",
                "e-hentai.org"
            ]
            .iter()
            .any(|root| h == *root || h.ends_with(&format!(".{root}"))))
                && !host.path().contains(".php"),
            "Untrusted original host"
        );
        return media_into(target, out);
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
