use anyhow::{Context, Result, ensure};
use koma_domain::*;
use scraper::{Html, Selector};
use serde_json::Value;
use std::{
    io::{Cursor, Read, Write},
    path::Path,
    time::Duration,
};
use ureq::{
    Agent,
    tls::{RootCerts, TlsConfig, TlsProvider},
};
use url::Url;

pub mod account;

const MAX_IMAGE_BYTES: u64 = 40_000_000;
const MAX_IMAGE_DIMENSION: u32 = 16_384;
const MAX_IMAGE_PIXELS: u64 = 100_000_000;

fn agent() -> Agent {
    Agent::config_builder()
        .max_redirects(0)
        .timeout_global(Some(Duration::from_secs(25)))
        .user_agent("Koma/0.1 (Windows desktop reader)")
        .tls_config(
            TlsConfig::builder()
                .provider(TlsProvider::NativeTls)
                .root_certs(RootCerts::PlatformVerifier)
                .build(),
        )
        .build()
        .into()
}

fn validate_image(bytes: &[u8]) -> Result<image::ImageFormat> {
    let reader = image::ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    let format = reader.format().context("Unsupported image format")?;
    let (w, h) = reader.into_dimensions()?;
    ensure!(
        w > 0
            && h > 0
            && w <= MAX_IMAGE_DIMENSION
            && h <= MAX_IMAGE_DIMENSION
            && u64::from(w) * u64::from(h) <= MAX_IMAGE_PIXELS,
        "Image dimensions out of bounds"
    );
    Ok(format)
}

fn request(site: Site, path: &str) -> Result<String> {
    let url = format!("https://{}{path}", site.host());
    let client = agent();
    for retry in [false, true] {
        let token = account::session(site)?;
        let mut req = client.get(&url);
        if let Some((k, v)) = account::header(site, &token) {
            req = req.header(k, v)
        }
        match req.call() {
            Ok(mut r) => {
                ensure!(r.status().is_success(), "Sign-in required");
                return Ok(r
                    .body_mut()
                    .with_config()
                    .limit(6_000_000)
                    .read_to_string()?);
            }
            Err(ureq::Error::StatusCode(401)) if site == Site::Nh && !retry && !token.is_null() => {
                account::refresh(token)?
            }
            Err(ureq::Error::StatusCode(n)) => anyhow::bail!("HTTP {n}"),
            Err(_) => anyhow::bail!("Connection failed"),
        }
    }
    anyhow::bail!("Session expired")
}

fn nh(path: &str) -> Result<Value> {
    Ok(serde_json::from_str(&request(
        Site::Nh,
        &format!("/api/v2/{path}"),
    )?)?)
}

fn css(s: &str) -> Selector {
    Selector::parse(s).expect("static selector")
}

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}

fn eh(site: Site, raw: &str) -> Result<Vec<Gallery>> {
    let html = Html::parse_document(raw);
    let mut rows = vec![];
    for row in html.select(&css("tr")) {
        let Some(title) = row.select(&css(".glink")).next() else {
            continue;
        };
        let Some(url) = row
            .select(&css("a[href]"))
            .filter_map(|a| a.attr("href"))
            .find(|s| s.starts_with(&format!("https://{}/g/", site.host())))
        else {
            continue;
        };
        let cover = row
            .select(&css("img"))
            .find_map(|x| x.attr("data-src").or_else(|| x.attr("src")))
            .unwrap_or_default();
        let pages = row
            .text()
            .find_map(|x| x.trim().split_once(" page")?.0.parse().ok())
            .unwrap_or_default();
        let tags = row
            .select(&css("[title]"))
            .filter_map(|x| {
                let (kind, name) = x.attr("title")?.split_once(':')?;
                kind.chars()
                    .all(|c| c.is_ascii_lowercase())
                    .then(|| Tag::new(kind, name))
            })
            .collect();
        rows.push(Gallery {
            site,
            url: url.into(),
            title: title.text().collect(),
            cover: cover.into(),
            pages,
            tags,
        })
    }
    ensure!(
        !rows.is_empty() || raw.contains("No hits found"),
        "No listing available. Check access."
    );
    Ok(rows)
}

pub fn search(site: Site, q: &Query) -> Result<Vec<Gallery>> {
    let term = q.compile(site);
    let encoded: String = url::form_urlencoded::byte_serialize(term.as_bytes()).collect();
    if site != Site::Nh {
        return eh(site, &request(site, &format!("/?f_search={encoded}"))?);
    }
    let result = nh(&format!("search?query={encoded}"))?;
    let entries = result["result"].as_array().context("Invalid listing")?;
    let mut tags = std::collections::HashMap::new();
    let ids = |v: &Value| {
        v["tag_ids"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_u64)
            .collect::<Vec<_>>()
    };
    let mut all = entries.iter().flat_map(ids).collect::<Vec<_>>();
    all.sort();
    all.dedup();
    for chunk in all.chunks(100) {
        let list = chunk
            .iter()
            .map(u64::to_string)
            .collect::<Vec<_>>()
            .join(",");
        if let Ok(Value::Array(data)) = nh(&format!("tags/ids?ids={list}")) {
            for t in data {
                if let Some(id) = t["id"].as_u64() {
                    tags.insert(id, Tag::new(text(&t["type"]), text(&t["name"])));
                }
            }
        }
    }
    Ok(entries
        .iter()
        .filter(|e| e["blacklisted"] != true)
        .filter_map(|e| {
            Some(Gallery {
                site,
                url: format!("https://nhentai.net/g/{}/", e["id"].as_u64()?),
                title: e["english_title"]
                    .as_str()
                    .or_else(|| e["japanese_title"].as_str())?
                    .to_owned(),
                cover: format!("https://t1.nhentai.net/{}", text(&e["thumbnail"])),
                pages: e["num_pages"].as_u64()? as usize,
                tags: ids(e)
                    .iter()
                    .filter_map(|id| tags.get(id).cloned())
                    .collect(),
            })
        })
        .collect())
}

fn media(url: &str) -> Result<Vec<u8>> {
    let parsed = Url::parse(url)?;
    let host = parsed.host_str().context("Missing host")?;
    ensure!(
        parsed.scheme() == "https"
            && [
                "ehgt.org",
                "hath.network",
                "nhentai.net",
                "exhentai.org",
                "e-hentai.org"
            ]
            .iter()
            .any(|h| host == *h || host.ends_with(&format!(".{h}"))),
        "Untrusted image host"
    );
    let mut res = agent()
        .get(url)
        .call()
        .map_err(|_| anyhow::anyhow!("Image unavailable"))?;
    ensure!(res.status().is_success(), "Image unavailable");
    let data = res
        .body_mut()
        .with_config()
        .limit(MAX_IMAGE_BYTES)
        .read_to_vec()?;
    validate_image(&data)?;
    Ok(data)
}

pub fn page(g: &Gallery, n: usize) -> Result<Vec<u8>> {
    if n == 0 {
        return media(&g.cover);
    }
    ensure!(n <= g.pages, "Invalid page");
    let u = Url::parse(&g.url)?;
    ensure!(
        u.host_str() == Some(g.site.host()) && u.path().starts_with("/g/"),
        "Invalid gallery"
    );
    if g.site == Site::Nh {
        let info = nh(&format!(
            "galleries/{}",
            u.path()
                .trim_matches('/')
                .split('/')
                .nth(1)
                .context("Missing id")?
        ))?;
        let path = info["pages"][n - 1]["path"].as_str().context("No page")?;
        return media(&format!("https://i1.nhentai.net/{path}"));
    }
    let links = |path: &str| -> Result<Vec<String>> {
        Ok(Html::parse_document(&request(g.site, path)?)
            .select(&css("a[href]"))
            .filter_map(|a| Url::parse(a.attr("href")?).ok())
            .filter(|l| l.host_str() == Some(g.site.host()) && l.path().starts_with("/s/"))
            .map(|l| l.path().to_owned())
            .collect())
    };
    let mut urls = links(u.path())?;
    ensure!(!urls.is_empty(), "Pages unavailable");
    if n > urls.len() {
        urls = links(&format!("{}?p={}", u.path(), (n - 1) / urls.len()))?
    }
    let link = urls
        .iter()
        .find(|x| x.ends_with(&format!("-{n}")))
        .context("Page missing")?;
    let doc = Html::parse_document(&request(g.site, link)?);
    media(
        doc.select(&css("img#img"))
            .next()
            .and_then(|a| a.attr("src"))
            .context("Image missing")?,
    )
}

pub fn archive_path(g: &Gallery, folder: &Path) -> Result<std::path::PathBuf> {
    let id = Url::parse(&g.url)?
        .path()
        .split('/')
        .nth(2)
        .context("Missing gallery ID")?
        .parse::<u64>()?;
    let target = folder.join(format!("{}-{id}.zip", g.site.host()));
    Ok(target)
}

pub fn cleanup_part(g: &Gallery, folder: &Path) {
    if let Ok(target) = archive_path(g, folder) {
        let _ = std::fs::remove_file(target.with_extension("part"));
    }
}

pub fn read_page(g: &Gallery, n: usize, folder: &Path) -> Result<Vec<u8>> {
    let path = archive_path(g, folder)?;
    if !path.exists() {
        return page(g, n);
    }
    let mut zip = zip::ZipArchive::new(std::fs::File::open(path)?)?;
    ensure!(zip.len() == g.pages, "Incomplete archive");
    let entry = zip.by_index(n.max(1) - 1)?;
    ensure!(entry.size() <= MAX_IMAGE_BYTES, "Page too large");
    let mut bytes = Vec::new();
    entry.take(MAX_IMAGE_BYTES + 1).read_to_end(&mut bytes)?;
    ensure!((bytes.len() as u64) <= MAX_IMAGE_BYTES, "Page too large");
    validate_image(&bytes)?;
    Ok(bytes)
}

pub fn archive_from_pages(
    g: &Gallery,
    folder: &Path,
    png: bool,
    mut fetch: impl FnMut(usize) -> Result<Vec<u8>>,
    mut progress: impl FnMut(usize) -> Result<()>,
) -> Result<()> {
    ensure!(g.pages > 0, "No pages");
    std::fs::create_dir_all(folder)?;
    let target = archive_path(g, folder)?;
    ensure!(!target.exists(), "Archive already exists");
    let part = target.with_extension("part");
    let mut z = zip::ZipWriter::new(std::fs::File::create(&part)?);
    for n in 1..=g.pages {
        progress(n - 1)?;
        let mut bytes = fetch(n)?;
        let mut format = validate_image(&bytes)?;
        if png && format == image::ImageFormat::WebP {
            let im = image::load_from_memory(&bytes)?;
            let mut out = Cursor::new(Vec::new());
            format = image::ImageFormat::Png;
            im.write_to(&mut out, format)?;
            bytes = out.into_inner()
        }
        z.start_file(
            format!("{n:04}.{}", format.extensions_str()[0]),
            zip::write::SimpleFileOptions::default(),
        )?;
        z.write_all(&bytes)?;
    }
    progress(g.pages)?;
    z.finish()?.sync_all()?;
    let mut check = zip::ZipArchive::new(std::fs::File::open(&part)?)?;
    ensure!(check.len() == g.pages, "Incomplete archive");
    for n in 0..check.len() {
        let mut f = check.by_index(n)?;
        std::io::copy(&mut f, &mut std::io::sink())?;
    }
    drop(check);
    std::fs::rename(part, target)?;
    Ok(())
}

pub fn archive(
    g: &Gallery,
    folder: &Path,
    png: bool,
    progress: impl FnMut(usize) -> Result<()>,
) -> Result<()> {
    archive_from_pages(g, folder, png, |n| page(g, n), progress)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn listing() {
        let r = eh(
            Site::Eh,
            r#"<table><tr><td><img data-src="https://ehgt.org/example"><a href="https://e-hentai.org/g/42/test/"><div class="glink">Coast</div></a><div title="other:full color">color</div><div>12 pages</div></td></tr></table>"#,
        )
        .unwrap();
        assert_eq!(r[0].pages, 12);
        assert_eq!(r[0].tags[0].name, "full color");
        assert!(eh(Site::Ex, "Login").is_err())
    }

    #[test]
    fn offline_pages_use_only_complete_archives() -> Result<()> {
        let folder = tempfile::tempdir()?;
        let mut g = Gallery {
            site: Site::Nh,
            url: "https://nhentai.net/g/123/".into(),
            pages: 1,
            cover: String::new(),
            title: String::new(),
            tags: vec![],
        };
        let mut zip = zip::ZipWriter::new(std::fs::File::create(archive_path(&g, folder.path())?)?);
        zip.start_file("0001.png", zip::write::SimpleFileOptions::default())?;
        let mut b = Cursor::new(Vec::new());
        image::DynamicImage::new_rgba8(3, 2).write_to(&mut b, image::ImageFormat::Png)?;
        zip.write_all(b.get_ref())?;
        zip.finish()?;
        assert_eq!(read_page(&g, 1, folder.path())?, *b.get_ref());
        assert!(read_page(&g, 2, folder.path()).is_err());
        g.pages = 2;
        assert!(read_page(&g, 1, folder.path()).is_err());
        Ok(())
    }

    #[test]
    fn rejects_unrelated_origin() {
        assert!(media("https://nhentai.net.example.org/x").is_err());
        assert!(media("http://nhentai.net/x").is_err());
    }

    #[test]
    fn archive_webp_conversion_dedup_cancel_and_offline_cover() -> Result<()> {
        let folder = tempfile::tempdir()?;
        let mut webp = Cursor::new(Vec::new());
        image::DynamicImage::new_rgba8(4, 4).write_to(&mut webp, image::ImageFormat::WebP)?;
        let webp_bytes = webp.into_inner();

        let g1 = Gallery {
            site: Site::Eh,
            url: "https://e-hentai.org/g/101/abc/".into(),
            title: "Same Title".into(),
            cover: String::new(),
            pages: 2,
            tags: vec![],
        };
        let g2 = Gallery {
            site: Site::Nh,
            url: "https://nhentai.net/g/202/".into(),
            title: "Same Title".into(),
            cover: String::new(),
            pages: 2,
            tags: vec![],
        };

        assert_ne!(
            archive_path(&g1, folder.path())?,
            archive_path(&g2, folder.path())?
        );

        archive_from_pages(
            &g1,
            folder.path(),
            false,
            |_| Ok(webp_bytes.clone()),
            |_| Ok(()),
        )?;
        let raw_p1 = read_page(&g1, 1, folder.path())?;
        assert_eq!(image::guess_format(&raw_p1)?, image::ImageFormat::WebP);
        let offline_cover = read_page(&g1, 0, folder.path())?;
        assert_eq!(offline_cover, raw_p1);
        assert!(
            archive_from_pages(
                &g1,
                folder.path(),
                false,
                |_| Ok(webp_bytes.clone()),
                |_| Ok(())
            )
            .is_err()
        );

        archive_from_pages(
            &g2,
            folder.path(),
            true,
            |_| Ok(webp_bytes.clone()),
            |_| Ok(()),
        )?;
        let png_p1 = read_page(&g2, 1, folder.path())?;
        assert_eq!(image::guess_format(&png_p1)?, image::ImageFormat::Png);

        let g3 = Gallery {
            site: Site::Nh,
            url: "https://nhentai.net/g/303/".into(),
            title: "Cancel Last".into(),
            cover: String::new(),
            pages: 2,
            tags: vec![],
        };
        let canceled = archive_from_pages(
            &g3,
            folder.path(),
            false,
            |_| Ok(webp_bytes.clone()),
            |done| {
                ensure!(done < 2, "Canceled");
                Ok(())
            },
        );
        assert!(canceled.is_err());
        assert!(!archive_path(&g3, folder.path())?.exists());
        cleanup_part(&g3, folder.path());
        assert!(
            !archive_path(&g3, folder.path())?
                .with_extension("part")
                .exists()
        );
        Ok(())
    }

    #[test]
    fn credential_headers_are_isolated_per_site() {
        let nh_tok = serde_json::json!({"access_token": "tok123", "cookie": "bad=1"});
        let ex_tok = serde_json::json!({"cookie": "ipb_member_id=1; ipb_pass_hash=x", "access_token": "bad"});
        assert_eq!(
            account::header(Site::Nh, &nh_tok),
            Some(("Authorization", "User tok123".into()))
        );
        assert_eq!(
            account::header(Site::Ex, &ex_tok),
            Some(("Cookie", "ipb_member_id=1; ipb_pass_hash=x".into()))
        );
        assert_eq!(account::header(Site::Eh, &nh_tok), None);
        assert_eq!(account::header(Site::Eh, &ex_tok), None);
    }
}
