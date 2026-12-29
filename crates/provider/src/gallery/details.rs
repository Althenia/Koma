use super::*;
use std::time::{Duration, UNIX_EPOCH};

#[derive(Clone, Default)]
pub struct Details {
    pub title: String,
    pub japanese: String,
    pub pretty: String,
    pub category: String,
    pub published: String,
    pub uploader: String,
    pub favorites: Option<u64>,
    pub ratings: Option<u64>,
    pub rating: String,
    pub parent: Option<String>,
    pub newer: Option<String>,
    pub expunged: bool,
    pub size: Option<u64>,
}

pub fn unavailable(raw: &str) -> anyhow::Error {
    let html = Html::parse_document(raw);
    let hint = html
        .select(&css(".d > p, p.br, #message"))
        .next()
        .map(|e| e.text().collect::<String>().trim().to_lowercase())
        .unwrap_or_default();
    if hint.starts_with("this gallery has been removed") {
        anyhow::anyhow!("This gallery was removed by the provider.")
    } else if hint.starts_with("this gallery is unavailable due to a copyright claim") {
        anyhow::anyhow!("This gallery is unavailable due to a copyright claim.")
    } else if hint.contains("access denied")
        || hint.contains("not available in your country")
        || hint.contains("restricted")
    {
        anyhow::anyhow!("Access denied. This gallery is restricted.")
    } else {
        anyhow::anyhow!("Gallery unavailable. Check source access and try again.")
    }
}

fn file_size(value: &str) -> Option<u64> {
    let mut words = value.split_whitespace();
    let amount: f64 = words.next()?.replace(',', "").parse().ok()?;
    let power = match words.next()? {
        "B" => 0,
        "KB" | "KiB" => 1,
        "MB" | "MiB" => 2,
        "GB" | "GiB" => 3,
        "TB" | "TiB" => 4,
        _ => return None,
    };
    let bytes = (amount * f64::from(1024_u32).powi(power)).round();
    (bytes.is_finite() && bytes >= 0.).then_some(bytes as u64)
}

fn published(v: &Value) -> String {
    if let Some(date) = v
        .as_u64()
        .or_else(|| text(v).parse().ok())
        .filter(|n| *n < 253_402_300_800)
    {
        return httpdate::fmt_http_date(UNIX_EPOCH + Duration::from_secs(date));
    }
    text(v).to_owned()
}

impl Details {
    pub fn nh(g: &Gallery, info: &Value) -> Result<Self> {
        ensure!(
            g.site == Site::Nh && info["id"].as_u64() == Some(identity(g)?.0),
            "Incorrect gallery returned"
        );
        let names = &info["title"];
        let category = info["tags"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|t| t["type"] == "category")
            .map(|t| text(&t["name"]))
            .collect::<Vec<_>>()
            .join(", ");
        Ok(Self {
            title: text(&names["english"]).into(),
            japanese: text(&names["japanese"]).into(),
            pretty: text(&names["pretty"]).into(),
            category,
            published: published(&info["upload_date"]),
            favorites: info["num_favorites"].as_u64(),
            ..Self::default()
        })
    }
    pub fn forum(g: &Gallery, raw: &str) -> Result<Self> {
        ensure!(g.site == Site::Ex, "Not a forum gallery");
        let source = identity(g)?;
        let doc = Html::parse_document(raw);
        let label = |selector: &str| {
            doc.select(&css(selector))
                .next()
                .map(|e| e.text().collect::<String>().trim().to_string())
                .unwrap_or_default()
        };
        let title = label("#gn");
        let japanese = label("#gj");
        if title.is_empty() && japanese.is_empty() {
            return Err(unavailable(raw));
        }
        if let Some(canonical) = doc.select(&css("link[rel=canonical][href]")).next() {
            let url = same_site(g.site, canonical.attr("href").unwrap_or_default())?;
            ensure!(
                gallery_id(g.site, url.path())? == source,
                "Different gallery returned. Refresh first."
            );
        }
        let version = |href: &str, newer: bool| -> Result<(u64, String)> {
            let u = same_site(g.site, href)?;
            let (id, token) = gallery_id(g.site, u.path())?;
            ensure!(
                u.query().is_none()
                    && u.fragment().is_none()
                    && if newer { id > source.0 } else { id < source.0 },
                "Incorrect version link"
            );
            Ok((id, format!("https://{}/g/{id}/{token}/", g.site.host())))
        };
        let parent = doc
            .select(&css("#gdd .gdt2 a[href*='/g/']"))
            .next()
            .and_then(|a| a.attr("href"))
            .map(|href| version(href, false))
            .transpose()?
            .map(|(_, url)| url);
        let newer = doc
            .select(&css("#gnd a[href]"))
            .filter_map(|a| a.attr("href"))
            .map(|href| version(href, true))
            .collect::<Result<Vec<_>>>()?
            .into_iter()
            .max_by_key(|v| v.0)
            .map(|v| v.1);
        let uploader = label("#gdn a");
        let favorites = match label("#favcount").as_str() {
            "Never" => Some(0),
            "Once" => Some(1),
            s => s
                .split_whitespace()
                .next()
                .and_then(|n| n.replace(',', "").parse().ok()),
        };
        let expunged = doc
            .select(&css("#gdd .gdt2"))
            .any(|e| e.text().any(|s| s.contains("Expunged")));
        let size = doc
            .select(&css("#gdd tr"))
            .find_map(|row| {
                let name = row.select(&css(".gdt1")).next()?;
                (name.text().collect::<String>().trim() == "File Size:")
                    .then(|| row.select(&css(".gdt2")).next())?
            })
            .and_then(|value| file_size(&value.text().collect::<String>()));
        Ok(Self {
            title,
            japanese,
            category: label("#gdc .cs"),
            published: label("#gdd tr:first-child .gdt2"),
            uploader,
            favorites,
            ratings: label("#rating_count").replace(',', "").parse().ok(),
            rating: label("#rating_label"),
            parent,
            newer,
            expunged,
            size,
            ..Self::default()
        })
    }
}

pub fn details(g: &Gallery) -> Result<Details> {
    let (id, token) = identity(g)?;
    if g.site == Site::Nh {
        return Ok(nhentai::details(id, false)?.details.clone());
    }
    let session = scope(g.site)?;
    let html = request(g.site, &format!("/g/{id}/{token}/"))?;
    ensure!(
        session == scope(g.site)?,
        "Sign-in changed. Refresh the gallery."
    );
    Details::forum(g, &html)
}

pub fn refresh(g: &Gallery) -> Result<(Details, Gallery)> {
    if g.site == Site::Nh {
        let manifest = nhentai::details(identity(g)?.0, true)?;
        return Ok((manifest.details.clone(), manifest.book.clone()));
    }
    let session = scope(g.site)?;
    let data = details(g)?;
    let book = metadata(g)?;
    ensure!(
        session == scope(g.site)?,
        "Session changed. Refresh this gallery again."
    );
    Ok((data, book))
}

pub fn newer(g: &Gallery) -> Result<Option<Gallery>> {
    if g.site != Site::Ex {
        return Ok(None);
    }
    details(g)?
        .newer
        .map(|url| open_link(&url).map(|(book, _)| book))
        .transpose()
}
