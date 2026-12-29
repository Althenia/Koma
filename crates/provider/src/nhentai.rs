use super::*;
use std::{
    collections::{HashMap, HashSet},
    io::SeekFrom,
    sync::{Arc, Mutex, PoisonError},
    time::Instant,
};
use transport::{Cache, Store, Unavailable, api, https, media_into, scope};

struct Cdn {
    thumbs: Vec<String>,
    originals: Vec<String>,
    seconds_per_byte: Mutex<HashMap<String, f64>>,
}

static CHOSEN: Mutex<Option<String>> = Mutex::new(None);

pub fn use_nh_server(server: Option<&str>) {
    *CHOSEN.lock().unwrap_or_else(PoisonError::into_inner) = server.map(str::to_owned);
}

pub fn nh_servers() -> Result<Vec<String>> {
    Ok(cdn()?.originals.clone())
}

fn server_number(root: &str) -> Option<&str> {
    let label = root.strip_prefix("https://")?.split('.').next()?;
    Some(label.trim_start_matches(|c: char| c.is_ascii_alphabetic()))
}

impl Cdn {
    fn new(thumbs: Vec<String>, originals: Vec<String>) -> Self {
        Self {
            thumbs,
            originals,
            seconds_per_byte: Mutex::default(),
        }
    }

    fn best_first<'a>(&self, roots: &'a [String]) -> Vec<&'a str> {
        let chosen = CHOSEN
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
            .filter(|server| self.originals.contains(server));
        let number = chosen.as_deref().and_then(server_number);
        let speeds = self
            .seconds_per_byte
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let mut order: Vec<&str> = roots.iter().map(String::as_str).collect();
        order.sort_by(|a, b| {
            let rank = |root: &str| {
                (
                    number.is_some() && server_number(root) != number,
                    speeds.get(root).copied().unwrap_or_default(),
                )
            };
            let (a, b) = (rank(a), rank(b));
            a.0.cmp(&b.0).then(a.1.total_cmp(&b.1))
        });
        order
    }

    fn picture(&self, root: &str, path: &str, out: &mut dyn Store) -> Result<()> {
        let started = Instant::now();
        let picture = media_into(&format!("{root}/{path}"), out);
        let speed = match &picture {
            Ok(()) => {
                let bytes = out.seek(SeekFrom::End(0))?;
                started.elapsed().as_secs_f64() / bytes.max(1) as f64
            }
            Err(e) if e.is::<Unavailable>() => f64::INFINITY,
            Err(_) => return picture,
        };
        self.seconds_per_byte
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(root.to_owned(), speed);
        picture
    }
}

fn servers(value: &Value) -> Result<Vec<String>> {
    let mut out = vec![];
    for entry in value.as_array().context("Invalid server list")? {
        let url = https(text(entry))?;
        ensure!(
            url.host_str().is_some_and(|s| s.ends_with(".nhentai.net"))
                && url.path() == "/"
                && url.query().is_none()
                && url.fragment().is_none(),
            "Invalid nhentai server"
        );
        let root = url.origin().ascii_serialization();
        if !out.contains(&root) {
            out.push(root);
        }
    }
    ensure!(!out.is_empty(), "No nhentai servers available");
    Ok(out)
}

pub const NH_KINDS: [&str; 7] = [
    "tag",
    "artist",
    "group",
    "character",
    "parody",
    "language",
    "category",
];

#[derive(Clone, Debug)]
pub struct NhConfig {
    pub announcement: Option<String>,
    pub images: usize,
    pub thumbnails: usize,
}

static CONFIG: Cache<u64, NhConfig> = Cache::new();
fn service_key() -> Result<u64> {
    let key = scope(Site::Nh)?;
    #[cfg(test)]
    let key = {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let mut hasher = DefaultHasher::new();
        (key, std::thread::current().id()).hash(&mut hasher);
        hasher.finish()
    };
    Ok(key)
}
pub fn nh_config() -> Result<NhConfig> {
    let key = service_key()?;
    CONFIG.get(key, 16, connection::page_seconds().min(300), || {
        let data = api(Site::Nh, "/api/v2/config", None)?;
        let originals = servers(&data["image_servers"])?;
        let thumbs = servers(&data["thumb_servers"])?;
        let images = originals.len();
        let thumbnails = thumbs.len();
        CDN.remove(&key);
        CDN.get(key, 16, 900, || Ok(Arc::new(Cdn::new(thumbs, originals))))?;
        let message = text(&data["announcement"]["message"]);
        let announcement = (!message.is_empty()).then(|| message.chars().take(512).collect());
        Ok(NhConfig {
            announcement,
            images,
            thumbnails,
        })
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NhTag {
    pub id: u64,
    pub tag: Tag,
    pub slug: String,
    pub count: Option<u64>,
    pub aliases: Vec<String>,
}

pub struct NhTags {
    pub tags: Vec<NhTag>,
    pub pages: u32,
    pub total: Option<u64>,
}

fn directory_tag(kind: &str, v: &Value) -> Result<NhTag> {
    ensure!(
        v["count"].is_u64() && valid_slug(text(&v["slug"])),
        "Missing tag count or slug."
    );
    resolved_tag(kind, v)
}
fn resolved_tag(kind: &str, v: &Value) -> Result<NhTag> {
    ensure!(
        text(&v["type"]) == kind,
        "Returned tag belongs to another namespace."
    );
    let slug = text(&v["slug"]);
    ensure!(slug.is_empty() || valid_slug(slug), "Invalid tag slug.");
    let aliases = v["aliases"]
        .as_array()
        .into_iter()
        .flatten()
        .map(text)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect();
    Ok(NhTag {
        id: v["id"]
            .as_u64()
            .filter(|n| *n > 0)
            .context("Missing tag ID.")?,
        tag: tag(v)?,
        slug: slug.into(),
        count: v["count"].as_u64(),
        aliases,
    })
}

fn valid_slug(slug: &str) -> bool {
    !matches!(slug, "" | "." | "..")
        && slug.len() <= 512
        && !slug.contains(['/', '\\', '?', '#', '%', ':'])
        && !slug.chars().any(|c| c.is_control() || c.is_whitespace())
}

pub fn nh_tag_slug(kind: &str, slug: &str) -> Result<NhTag> {
    ensure!(
        NH_KINDS.contains(&kind) && valid_slug(slug),
        "Choose a tag type and enter a single slug."
    );
    let mut url = Url::parse("https://nhentai.net/api/v2/tags")?;
    url.path_segments_mut()
        .expect("HTTPS base")
        .extend([kind, slug]);
    let data = api(Site::Nh, url.path(), None)?;
    let hit = directory_tag(kind, &data)?;
    ensure!(hit.slug == slug, "Returned tag has a different slug.");
    Ok(hit)
}

pub fn nh_tags(kind: &str, page: u32, alphabetic: bool) -> Result<NhTags> {
    ensure!(
        NH_KINDS.contains(&kind) && page > 0,
        "Choose a tag type and positive page."
    );
    let order = if alphabetic { "name" } else { "popular" };
    let path = format!("/api/v2/tags/{kind}?sort={order}&page={page}&per_page=25");
    let data = api(Site::Nh, &path, None)?;
    let pages = u32::try_from(
        data["num_pages"]
            .as_u64()
            .context("Missing tag page count.")?,
    )?;
    ensure!(
        page <= pages.max(1),
        "This tag page is no longer available."
    );
    let items = data["result"].as_array().context("Missing tag list.")?;
    ensure!(items.len() <= 25, "Unexpected tag page size.");
    let mut seen = HashSet::new();
    let tags = items
        .iter()
        .filter_map(|item| directory_tag(kind, item).ok())
        .filter(|t| seen.insert(t.id))
        .collect::<Vec<_>>();
    ensure!(items.is_empty() || !tags.is_empty(), "Invalid tag listing.");
    Ok(NhTags {
        tags,
        pages,
        total: data["total"].as_u64(),
    })
}

static CDN: Cache<u64, Arc<Cdn>> = Cache::new();
pub(super) fn clear_pages(expired_only: bool) -> usize {
    MANIFESTS.clear(expired_only) + CDN.clear(expired_only) + CONFIG.clear(expired_only)
}
fn cdn() -> Result<Arc<Cdn>> {
    CDN.get(service_key()?, 16, 900, || {
        let cfg = api(Site::Nh, "/api/v2/cdn", None)?;
        Ok(Arc::new(Cdn::new(
            servers(&cfg["thumb_servers"])?,
            servers(&cfg["image_servers"])?,
        )))
    })
}

fn path(raw: &str) -> Result<&str> {
    let p = raw.strip_prefix('/').unwrap_or(raw);
    ensure!(
        p.starts_with("galleries/")
            && p.split('/').all(|part| !matches!(part, "" | "." | "..")
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))),
        "Invalid media path"
    );
    Ok(p)
}

pub(super) fn tag(v: &Value) -> Result<Tag> {
    let kind = text(&v["type"]);
    let name = text(&v["name"]);
    ensure!(
        NH_KINDS.contains(&kind) && !name.is_empty(),
        "Incomplete nhentai tag"
    );
    Ok(Tag::new(kind, name))
}

fn resolve_tags(rows: &[&Value]) -> Result<HashMap<u64, NhTag>> {
    let mut ids = rows
        .iter()
        .filter_map(|v| v["tag_ids"].as_array())
        .flatten()
        .filter_map(Value::as_u64)
        .filter(|id| *id > 0)
        .collect::<Vec<_>>();
    ids.sort_unstable();
    ids.dedup();
    let mut result = HashMap::new();
    let mut conflicts = HashSet::new();
    for chunk in ids.chunks(100) {
        let list = chunk
            .iter()
            .map(u64::to_string)
            .collect::<Vec<_>>()
            .join(",");
        let data = api(Site::Nh, &format!("/api/v2/tags/ids?ids={list}"), None)?;
        for item in data.as_array().context("Invalid tag list")? {
            let Some(id) = item["id"]
                .as_u64()
                .filter(|n| chunk.contains(n) && !conflicts.contains(n))
            else {
                continue;
            };
            let Ok(tag) = resolved_tag(text(&item["type"]), item) else {
                continue;
            };
            if result.get(&id).is_some_and(|prior| *prior != tag) {
                conflicts.insert(id);
                result.remove(&id);
            } else {
                result.insert(id, tag);
            }
        }
    }
    Ok(result)
}

fn title<'a>(names: &[&'a Value]) -> Option<&'a str> {
    names.iter().copied().map(text).find(|s| !s.is_empty())
}

pub type TagRefs = Vec<(u64, Option<NhTag>)>;
fn row(v: &Value, tags: &HashMap<u64, NhTag>) -> Option<(Gallery, TagRefs)> {
    let id = v["id"].as_u64().filter(|n| *n > 0)?;
    let pages = usize::try_from(v["num_pages"].as_u64()?)
        .ok()
        .filter(|n| *n > 0)?;
    let title = title(&[&v["english_title"], &v["japanese_title"]])?.to_owned();
    let cover = path(text(&v["thumbnail"])).ok()?.into();
    let ids = match v.get("tag_ids") {
        None => &[][..],
        Some(value) => value.as_array()?.as_slice(),
    };
    let mut seen = HashSet::new();
    let refs = ids
        .iter()
        .filter(|v| seen.insert(v.as_u64()))
        .map(|v| {
            let id = v.as_u64().filter(|n| *n > 0)?;
            Some((id, tags.get(&id).cloned()))
        })
        .collect::<Option<TagRefs>>()?;
    let tags = refs
        .iter()
        .filter_map(|(_, t)| t.as_ref().map(|t| t.tag.clone()))
        .collect();
    Some((
        Gallery {
            site: Site::Nh,
            url: format!("https://nhentai.net/g/{id}/"),
            title,
            tags,
            cover,
            pages,
        },
        refs,
    ))
}

pub(super) fn listing(
    url: &str,
    feed: Feed,
    q: &Query,
    page: u32,
    filters: &Advanced,
) -> Result<SearchPage> {
    let data = api(Site::Nh, url, None)?;
    if feed == Feed::Random {
        let id = data["id"]
            .as_u64()
            .filter(|id| *id > 0)
            .context("Missing gallery ID")?;
        return Ok(SearchPage {
            rows: vec![details(id, true)?.book.clone()],
            count: Some(ResultCount::Exact(1)),
            ..Default::default()
        });
    }
    let mut paging = Paging::default();
    let items = match feed {
        Feed::Popular => data.as_array(),
        Feed::Related(_) => data["result"].as_array(),
        _ => {
            let count = data["num_pages"].as_u64().context("Missing page count")?;
            let pages = u32::try_from(count).context("Invalid page count")?;
            let pages = if feed == Feed::Favorites {
                pages.min(100_000)
            } else {
                pages
            };
            ensure!(
                page <= pages.max(1),
                "Results changed. Choose an available page or refresh."
            );
            if pages > 0 {
                paging = Paging::counted(page, pages);
            }
            data["result"].as_array()
        }
    };
    let items = items.context("Invalid nhentai listing")?;
    ensure!(
        paging.numbered.is_some()
            || items.is_empty()
            || matches!(feed, Feed::Popular | Feed::Related(_)),
        "Results changed. Refresh the feed."
    );
    let count = data["total"].as_u64().map(ResultCount::Exact);
    paging.position = if paging.numbered.is_some() && !items.is_empty() {
        let per = data["per_page"].as_u64().unwrap_or(25);
        ensure!(
            per > 0 && items.len() as u64 <= per,
            "Invalid provider page size."
        );
        let offset = u64::from(page - 1)
            .checked_mul(per)
            .context("Page outside range")?;
        let last = offset
            .checked_add(items.len() as u64)
            .context("Page outside range")?;
        ensure!(
            data["total"].as_u64().is_none_or(|n| n >= last),
            "Page exceeds the current total. Refresh the feed."
        );
        Some((offset + 1, last))
    } else {
        None
    };
    if items.is_empty() {
        ensure!(
            paging.next.is_none() && data["total"].as_u64().unwrap_or(0) == 0,
            "Listing changed. Refresh the feed."
        );
        return Ok(SearchPage {
            count,
            paging,
            ..Default::default()
        });
    }
    let visible = items
        .iter()
        .filter(|v| v["blacklisted"].is_null() || v["blacklisted"] == false)
        .collect::<Vec<_>>();
    ensure!(
        !visible.is_empty(),
        "This page is hidden by your nhentai filters."
    );
    let added = discovery::span(visible.iter().filter_map(|v| v["upload_date"].as_u64()));
    let tags = resolve_tags(&visible)?;
    let mut seen = HashSet::new();
    let mut gallery_tags = HashMap::new();
    let mut facts = HashMap::new();
    let mut category_misses = 0;
    let visible_count = visible.len();
    let mut books = visible
        .into_iter()
        .filter(|v| {
            let n = v["num_favorites"].as_u64();
            filters
                .min_favorites
                .is_none_or(|min| n.is_some_and(|n| n >= u64::from(min)))
                && filters
                    .max_favorites
                    .is_none_or(|max| n.is_some_and(|n| n <= u64::from(max)))
                && match feed {
                    Feed::Tagged(id) => v["tag_ids"]
                        .as_array()
                        .is_some_and(|ids| ids.iter().any(|n| n.as_u64() == Some(id))),
                    _ => true,
                }
        })
        .filter_map(|v| {
            let known = discovery::Facts {
                rating: None,
                added: v["upload_date"].as_u64(),
                favorites: v["num_favorites"].as_u64(),
            };
            row(v, &tags).map(|(g, refs)| (g, refs, known))
        })
        .filter_map(|(g, refs, known)| {
            let unresolved = refs.iter().any(|(_, t)| t.is_none());
            if unresolved
                && (q.chips.iter().any(|(_, exclude)| *exclude)
                    || filters.exclude && filters.scope == SearchScope::Tags)
            {
                return None;
            }
            if !discovery::matches_chips(&g, q) {
                return None;
            }
            if filters.excluded != 0
                && !g
                    .tags
                    .iter()
                    .any(|t| t.kind == "category" && filters.matches_category(&t.name))
            {
                if !unresolved {
                    category_misses += 1;
                }
                return None;
            }
            if !seen.insert(g.url.clone()) {
                return None;
            }
            gallery_tags.insert(g.url.clone(), refs);
            facts.insert(g.url.clone(), known);
            Some(g)
        })
        .collect::<Vec<_>>();
    let count = count.filter(|_| category_misses == 0);
    paging.position.take_if(|_| category_misses != 0);
    if books.is_empty() && (paging.next.is_some() || category_misses == visible_count) {
        return Ok(SearchPage {
            count,
            paging,
            ..Default::default()
        });
    }
    ensure!(
        !books.is_empty(),
        "No usable metadata matched the requested filters. Retry or adjust filters."
    );
    let config = cdn()?;
    let root = config.best_first(&config.thumbs)[0];
    for g in &mut books {
        g.cover = format!("{root}/{}", g.cover);
    }
    Ok(SearchPage {
        rows: books,
        paging,
        added,
        count,
        gallery_tags,
        facts,
        ..Default::default()
    })
}

pub(super) struct Manifest {
    pub book: Gallery,
    pub details: gallery::Details,
    pages: Vec<String>,
}

static MANIFESTS: Cache<(u64, u64), Arc<Manifest>> = Cache::new();

pub(super) fn details(id: u64, refresh: bool) -> Result<Arc<Manifest>> {
    let key = (scope(Site::Nh)?, id);
    if refresh {
        MANIFESTS.remove(&key);
    }
    MANIFESTS.get(key, 16, connection::page_seconds(), || {
        let info = api(Site::Nh, &format!("/api/v2/galleries/{id}"), None)?;
        ensure!(
            info["id"].as_u64() == Some(id),
            "Incorrect gallery returned"
        );
        let name = &info["title"];
        let title = title(&[&name["english"], &name["japanese"], &name["pretty"]])
            .context("Missing gallery title")?
            .to_owned();
        let tags = info["tags"]
            .as_array()
            .context("Missing tags")?
            .iter()
            .map(tag)
            .collect::<Result<_>>()?;
        let entries = info["pages"].as_array().context("Missing page list")?;
        ensure!(
            !entries.is_empty() && info["num_pages"].as_u64() == Some(entries.len() as u64),
            "Incomplete page list"
        );
        let mut pages = vec![String::new(); entries.len()];
        for entry in entries {
            let number = entry["number"]
                .as_u64()
                .filter(|n| *n > 0 && *n <= entries.len() as u64)
                .context("Invalid page number")?;
            let slot = &mut pages[number as usize - 1];
            ensure!(slot.is_empty(), "Duplicate page number");
            *slot = path(text(&entry["path"]))?.into();
        }
        let cover = path(text(&info["cover"]["path"]))?;
        let config = cdn()?;
        let book = Gallery {
            site: Site::Nh,
            url: format!("https://nhentai.net/g/{id}/"),
            title,
            cover: format!("{}/{cover}", config.best_first(&config.thumbs)[0]),
            pages: pages.len(),
            tags,
        };
        let details = gallery::Details::nh(&book, &info)?;
        Ok(Arc::new(Manifest {
            book,
            pages,
            details,
        }))
    })
}

pub(super) fn image(g: &Gallery, id: u64, n: usize, out: &mut dyn Store) -> Result<()> {
    let p = if n == 0 {
        let url = https(&g.cover)?;
        ensure!(
            url.host_str().is_some_and(|s| s.ends_with(".nhentai.net")),
            "Invalid cover host"
        );
        path(url.path())?.to_owned()
    } else {
        let manifest = details(id, false)?;
        ensure!(
            manifest.book.pages == g.pages,
            "Gallery changed. Refresh its details."
        );
        manifest.pages[n - 1].clone()
    };
    let config = cdn()?;
    let roots = if n == 0 {
        &config.thumbs
    } else {
        &config.originals
    };
    for root in config.best_first(roots).into_iter().take(2) {
        match config.picture(root, &p, out) {
            Err(e) if e.is::<Unavailable>() => continue,
            result => return result,
        }
    }
    let key = service_key()?;
    CDN.remove(&key);
    CONFIG.remove(&key);
    MANIFESTS.remove(&(scope(Site::Nh)?, id));
    anyhow::bail!(Unavailable)
}
