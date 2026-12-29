use super::*;
mod ages;
#[cfg(test)]
mod page_cases;
mod paging;
#[cfg(test)]
mod tests;
use ages::Ages;
pub use nhentai::{
    NH_KINDS, NhConfig, NhTag, NhTags, TagRefs, nh_config, nh_servers, nh_tag_slug, nh_tags,
    use_nh_server,
};
pub use paging::Paging;
use paging::{at_start, forum_cursor, page_number};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Facts {
    pub rating: Option<u16>,
    pub added: Option<u64>,
    pub favorites: Option<u64>,
}

#[derive(Debug, Default)]
pub struct SearchPage {
    pub rows: Vec<Gallery>,
    /// Width of a numbered provider page and original slots before hidden rows were removed.
    pub slots: Option<(u32, HashMap<String, u32>)>,
    pub paging: Paging,
    pub lists: Vec<(String, u64)>,
    pub added: Option<(u64, u64)>,
    pub count: Option<ResultCount>,
    pub gallery_tags: HashMap<String, TagRefs>,
    pub facts: HashMap<String, Facts>,
    pub announcement: Option<String>,
}

use anyhow::bail;
use serde_json::json;
use std::collections::{HashMap, HashSet};
use transport::{Cache, api, scope};
use url::form_urlencoded::Serializer;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Feed {
    Newest,
    Popular,
    Watched,
    Favorites,
    RankDay,
    RankMonth,
    RankYear,
    RankAll,
    Random,
    Related(u64),
    Tagged(u64),
}

impl Feed {
    fn board(self) -> Option<u8> {
        match self {
            Self::RankDay => Some(15),
            Self::RankMonth => Some(13),
            Self::RankYear => Some(12),
            Self::RankAll => Some(11),
            _ => None,
        }
    }
}

pub fn discover(
    site: Site,
    feed: Feed,
    q: &Query,
    cursor: Option<&str>,
    filters: &Advanced,
) -> Result<SearchPage> {
    let request = advanced::compile(site, feed, q, filters)?;
    let announcement = if site == Site::Nh {
        ensure!(
            q.public_terms()
                && q.source.is_none_or(|s| s == site)
                && filters.scope != SearchScope::Notes,
            "This search is outside the selected source."
        );
        nh_config()?.announcement
    } else {
        None
    };
    let mut page = advanced::search_compiled(site, feed, q, cursor, filters, request)?;
    page.announcement = announcement;
    Ok(page)
}

pub fn search(site: Site, q: &Query) -> Result<Vec<Gallery>> {
    Ok(search_page(site, q, None)?.rows)
}

pub fn search_page(site: Site, q: &Query, cursor: Option<&str>) -> Result<SearchPage> {
    feed_page(site, Feed::Newest, q, cursor)
}

pub fn feed_page(site: Site, feed: Feed, q: &Query, cursor: Option<&str>) -> Result<SearchPage> {
    feed_with_params(site, feed, q, cursor, &[])
}

pub fn feed_with_params(
    site: Site,
    feed: Feed,
    q: &Query,
    cursor: Option<&str>,
    params: &[(String, String)],
) -> Result<SearchPage> {
    let mut filters = Advanced::default();
    let mut masks = params.iter().filter(|(key, _)| key == "f_cats");
    if let Some((_, value)) = masks.next() {
        ensure!(
            site == Site::Ex
                && matches!(feed, Feed::Newest | Feed::Watched)
                && masks.next().is_none(),
            "Invalid category parameter."
        );
        filters.excluded = value
            .parse::<u16>()
            .ok()
            .filter(|n| *n < CATEGORY_MASK)
            .context("Invalid category mask.")?;
    }
    counted_feed(site, feed, q, cursor, params, &filters)
}

pub(super) fn counted_feed(
    site: Site,
    feed: Feed,
    q: &Query,
    cursor: Option<&str>,
    params: &[(String, String)],
    filters: &Advanced,
) -> Result<SearchPage> {
    let note = filters.scope == SearchScope::Notes
        && feed == Feed::Favorites
        && q.source == Some(site)
        && site == Site::Ex;
    ensure!(
        note || public_text(&q.text),
        "Private terms cannot be used in a public query."
    );
    ensure!(
        site != Site::Local && q.source.is_none_or(|s| s == site),
        "Source outside search scope"
    );
    ensure!(
        q.is_empty() || matches!(feed, Feed::Newest | Feed::Watched | Feed::Favorites),
        "This feed does not support a search. Clear the filters first."
    );
    for (tag, _) in &q.chips {
        let kind = tag.kind.as_str();
        let shared = matches!(
            kind,
            "tag" | "artist" | "group" | "parody" | "character" | "language"
        );
        let supported = if site == Site::Nh {
            kind == "category"
        } else {
            matches!(
                kind,
                "female"
                    | "male"
                    | "mixed"
                    | "cosplayer"
                    | "other"
                    | "uploader"
                    | "reclass"
                    | "temp"
                    | "location"
            )
        };
        ensure!(
            shared || supported,
            "{} does not support the {kind} filter",
            site.name()
        );
        ensure!(tag.public_tag(), "Invalid tag filter");
    }
    let term = q.compile(site);
    let mut args = Serializer::new(String::new());
    let mut page = 1;
    let path = if site == Site::Nh {
        let path = match feed {
            Feed::Newest if term.is_empty() => "galleries".into(),
            Feed::Newest => {
                args.append_pair("query", &term);
                "search".into()
            }
            Feed::Popular => "galleries/popular".into(),
            Feed::Random => "galleries/random".into(),
            Feed::Related(id) if id > 0 => format!("galleries/{id}/related"),
            Feed::Tagged(id) if id > 0 => {
                args.append_pair("tag_id", &id.to_string());
                "galleries/tagged".into()
            }
            Feed::Favorites => {
                if !term.is_empty() {
                    args.append_pair("q", &term);
                }
                "favorites".into()
            }
            _ => bail!("This feed is not available on nhentai"),
        };
        if matches!(feed, Feed::Newest | Feed::Tagged(_) | Feed::Favorites) {
            page = page_number(cursor)?;
            ensure!(
                feed != Feed::Favorites || page <= 100_000,
                "Invalid page number"
            );
            args.append_pair("page", &page.to_string());
        } else {
            ensure!(cursor.is_none(), "No more pages");
        }
        format!("/api/v2/{path}")
    } else if let Some(board) = feed.board() {
        page = page_number(cursor)?;
        args.append_pair("tl", &board.to_string())
            .append_pair("p", &(page - 1).to_string());
        "/toplist.php".into()
    } else {
        if !term.is_empty() {
            args.append_pair("f_search", &term);
        }
        args.extend_pairs(forum_cursor(feed, cursor)?);
        match feed {
            Feed::Newest => "/",
            Feed::Watched => "/watched",
            Feed::Favorites => "/favorites.php",
            Feed::Popular => "/popular",
            _ => bail!("This feed is not available on {}", site.name()),
        }
        .into()
    };
    for (name, value) in params {
        ensure!(
            !matches!(
                name.as_str(),
                "page"
                    | "next"
                    | "prev"
                    | "seek"
                    | "p"
                    | "tl"
                    | "query"
                    | "q"
                    | "tag_id"
                    | "f_search"
            ) && !name.is_empty()
                && public_text(value),
            "Conflicting provider parameter"
        );
        args.append_pair(name, value);
    }
    let args = args.finish();
    let start = if args.is_empty() {
        path
    } else {
        format!("{path}?{args}")
    };
    if site == Site::Nh {
        return nhentai::listing(&start, feed, q, page, filters);
    }
    let ages = Ages::of(filters)?;
    let mut raw = request(site, &start)?;
    if at_start(cursor)
        && let Some(date) = ages.first_day()
    {
        let paging = Paging::linked(site, &Html::parse_document(&raw));
        if let Some(cursor) = paging.next.as_ref().and(paging.at_date(&date)) {
            let mark = if start.contains('?') { '&' } else { '?' };
            raw = request(site, &format!("{start}{mark}{cursor}"))?;
        }
    }
    let mut result = forum_listing(site, q, &raw, feed, page, filters, &ages)?;
    if at_start(cursor) && ages.first_day().is_some() {
        result.paging.first = None;
        result.paging.previous = None;
    }
    for link in [&mut result.paging.previous, &mut result.paging.next] {
        link.take_if(|link| Some(link.as_str()) == cursor);
    }
    Ok(result)
}

pub fn valid_seek(date: &str) -> bool {
    if date.len() != 10
        || !date.as_bytes().iter().enumerate().all(|(i, c)| {
            if matches!(i, 4 | 7) {
                *c == b'-'
            } else {
                c.is_ascii_digit()
            }
        })
    {
        return false;
    }
    let year = date[..4].parse::<u32>().unwrap_or(0);
    let month = date[5..7].parse::<usize>().unwrap_or(0);
    let day = date[8..].parse::<u32>().unwrap_or(0);
    if !(1970..=9999).contains(&year) || !(1..=12).contains(&month) {
        return false;
    }
    let leap = |y: u32| y.is_multiple_of(4) && (!y.is_multiple_of(100) || y.is_multiple_of(400));
    let days = [
        31,
        if leap(year) { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    if day == 0 || day > days[month - 1] {
        return false;
    }
    let ordinal = (1970..year).map(|y| 365 + u32::from(leap(y))).sum::<u32>()
        + days[..month - 1].iter().sum::<u32>()
        + day
        - 1;
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .is_ok_and(|now| u64::from(ordinal) <= now.as_secs() / 86400)
}

fn forum_listing(
    site: Site,
    q: &Query,
    raw: &str,
    feed: Feed,
    page: u32,
    filters: &Advanced,
    ages: &Ages,
) -> Result<SearchPage> {
    let doc = Html::parse_document(raw);
    let board = feed.board();
    let host = if board.is_some() {
        transport::FORUM_HOST
    } else {
        site.host()
    };
    let rows = forum_rows(host, &doc)?;
    let mut paging = match board {
        Some(board) => Paging::ranked(&doc, board, page),
        None => Paging::linked(site, &doc),
    };
    let mut range = None;
    let count = doc.select(&css(".searchtext,.searchwarn")).find_map(|el| {
        let label = el
            .text()
            .collect::<String>()
            .to_lowercase()
            .replace(',', "");
        let (prefix, _) = label
            .split_once(" result")
            .or_else(|| label.split_once(" galler"))?;
        let written = prefix.split_whitespace().next_back()?;
        let digits = written.trim_end_matches('+');
        let amount = digits.parse().ok()?;
        if let Some((shown, _)) = prefix.split_once(" of ") {
            let pair = shown
                .trim_start_matches("showing ")
                .replace(['–', '—'], "-");
            if let Some((left, right)) = pair.split_once('-')
                && let (Ok(first), Ok(last)) =
                    (left.trim().parse::<u64>(), right.trim().parse::<u64>())
                && first > 0
                && last >= first
            {
                range = Some((first, last));
            }
        }
        Some(
            if digits != written
                || prefix.contains("about")
                || prefix.contains("approx")
                || prefix.contains("over ")
            {
                ResultCount::Approximate(amount)
            } else {
                ResultCount::Exact(amount)
            },
        )
    });
    let mut found = vec![];
    let mut misses = 0;
    let mut posted = Vec::new();
    let mut facts = HashMap::new();
    for group in rows.chunks(25) {
        let ids = group
            .iter()
            .map(gallery::identity)
            .collect::<Result<Vec<_>>>()?;
        let mut batch = forum_batch(site, &ids, filters)?;
        misses += batch.category_misses;
        posted.extend(batch.facts.values().filter_map(|known| known.added));
        for (g, key) in group.iter().zip(ids) {
            if let Some(mut book) = batch.books.remove(&key) {
                let known = batch.facts.get(&key).copied().unwrap_or_default();
                if known.added.is_some_and(|at| !ages.hold(at)) {
                    misses += 1;
                    continue;
                }
                book.title.clone_from(&g.title);
                if book.cover.is_empty() {
                    book.cover.clone_from(&g.cover);
                }
                if matches_chips(&book, q) {
                    facts.insert(book.url.clone(), known);
                    found.push(book);
                }
            }
        }
    }
    ensure!(
        rows.is_empty() || !found.is_empty() || misses == rows.len() || paging.next.is_some(),
        "No gallery metadata matched the requested filters. Retry or adjust filters."
    );
    let added = span(posted);
    if let Some((oldest, newest)) = added {
        if ages.too_old(oldest) {
            paging.next = None;
        }
        if ages.too_new(newest) {
            paging.previous = None;
        }
    }
    paging.last.take_if(|_| ages.has_end());
    let reliable_count = !ages.limited() && (filters.excluded == 0 || found.len() == rows.len());
    paging.position = range.filter(|_| reliable_count);
    Ok(SearchPage {
        rows: found,
        slots: None,
        paging,
        added,
        facts,
        lists: if feed == Feed::Favorites {
            favorite_lists(&doc)
        } else {
            Vec::new()
        },
        count: count.filter(|_| reliable_count),
        ..Default::default()
    })
}

pub(super) fn span(times: impl IntoIterator<Item = u64>) -> Option<(u64, u64)> {
    times.into_iter().fold(None, |span, at| {
        let (oldest, newest) = span.unwrap_or((at, at));
        Some((at.min(oldest), at.max(newest)))
    })
}

fn favorite_lists(doc: &Html) -> Vec<(String, u64)> {
    let words = |cell: scraper::ElementRef| cell.text().collect::<String>().trim().to_owned();
    doc.select(&css(".fp"))
        .filter_map(|list| {
            let cells: Vec<_> = list.child_elements().map(words).collect();
            let [count, _, name] = cells.as_slice() else {
                return None;
            };
            Some((name.clone(), count.replace(',', "").parse().ok()?))
        })
        .take(10)
        .collect()
}

pub(super) fn matches_chips(g: &Gallery, q: &Query) -> bool {
    q.chips.iter().all(|(tag, excluded)| {
        let has = if *excluded {
            g.tags.contains(tag)
        } else if tag.kind == "language" && tag.name == "japanese" && g.site == Site::Ex {
            g.tags.contains(tag) || g.effective_language() == Some("japanese")
        } else if tag.kind == "language"
            && matches!(tag.name.as_str(), "textless narrative" | "speechless")
        {
            g.tags.contains(tag) || g.effective_language() == Some("textless narrative")
        } else {
            g.tags.contains(tag)
        };
        has != *excluded
    })
}

pub(super) fn forum_rows(host: &str, doc: &Html) -> Result<Vec<Gallery>> {
    let mut seen = HashSet::new();
    let mut rows = vec![];
    let titles = css(".glink");
    let links = css("a[href]");
    let imgs = css("img");
    let labels = css("[title]");
    for row in doc.select(&css("tr,.itg.gld > div")) {
        let Some(title) = row.select(&titles).next() else {
            continue;
        };
        let title = title.text().collect::<String>().trim().to_string();
        if title.is_empty() {
            continue;
        }
        let Some(url) = row
            .select(&links)
            .filter_map(|e| e.attr("href"))
            .find_map(|s| {
                gallery::on_host(host, s)
                    .ok()
                    .filter(|u| u.path().starts_with("/g/"))
            })
        else {
            continue;
        };
        let cover = row
            .select(&imgs)
            .find_map(|x| x.attr("data-src").or_else(|| x.attr("src")))
            .unwrap_or_default();
        let pages = row
            .text()
            .find_map(|x| x.trim().split_once(" page")?.0.parse().ok())
            .unwrap_or_default();
        let tags = row
            .select(&labels)
            .filter_map(|x| {
                let (kind, name) = x.attr("title")?.split_once(':')?;
                kind.chars()
                    .all(|c| c.is_ascii_lowercase())
                    .then(|| Tag::new(kind, name))
            })
            .collect();
        let book = Gallery {
            site: Site::Ex,
            url: format!("https://{}{}", Site::Ex.host(), url.path()),
            title,
            cover: cover.into(),
            pages,
            tags,
        };
        if let Ok(key) = gallery::identity(&book)
            && seen.insert(key)
        {
            rows.push(book);
        }
    }
    if rows.is_empty() {
        let empty = doc.select(&css("p")).any(|p| {
            matches!(
                p.text().collect::<String>().trim(),
                "No hits found" | "No hits found." | "No favorites found" | "No favorites found."
            )
        });
        ensure!(
            empty && doc.select(&titles).next().is_none(),
            "No listing available. Check your sign-in and access."
        );
    }
    Ok(rows)
}

pub(super) fn forum_metadata(
    site: Site,
    ids: &[(u64, String)],
) -> Result<HashMap<(u64, String), Gallery>> {
    Ok(forum_batch(site, ids, &Advanced::default())?.books)
}

fn forum_facts(item: &Value) -> Facts {
    let (rating, posted) = (&item["rating"], &item["posted"]);
    Facts {
        rating: rating
            .as_f64()
            .or_else(|| text(rating).parse().ok())
            .filter(|rating| (0. ..=5.).contains(rating))
            .map(|rating| (rating * 100.).round() as u16),
        added: posted.as_u64().or_else(|| text(posted).parse().ok()),
        favorites: None,
    }
}

#[derive(Default)]
struct ForumBatch {
    books: HashMap<(u64, String), Gallery>,
    category_misses: usize,
    facts: HashMap<(u64, String), Facts>,
}

fn forum_batch(site: Site, ids: &[(u64, String)], filters: &Advanced) -> Result<ForumBatch> {
    let mut budget = 10;
    let mut result = ForumBatch::default();
    let mut seen = HashSet::new();
    let mut batches = vec![ids];
    while let Some(ids) = batches.pop() {
        let raw = transport::fetch(
            site,
            "/api.php",
            Some(&json!({"method":"gdata","gidlist":ids,"namespace":1})),
        )?;
        let data: Value = serde_json::from_str(&raw).context("Invalid gallery metadata")?;
        if let Some(error) = data.get("error") {
            let message = text(error).to_lowercase();
            ensure!(
                message.contains("invalid token") || message.contains("invalid gallery token"),
                "Provider rejected gallery metadata. Check access."
            );
            if ids.len() > 1 {
                ensure!(
                    budget > 0,
                    "Multiple gallery tokens were rejected. Refresh the feed."
                );
                budget -= 1;
                let (left, right) = ids.split_at(ids.len() / 2);
                batches.extend([right, left]);
            }
            continue;
        }
        for item in data["gmetadata"]
            .as_array()
            .context("Missing gallery metadata")?
        {
            let Some(id) = item["gid"].as_u64() else {
                continue;
            };
            let key = (id, text(&item["token"]).to_string());
            if !item["error"].is_null() || !ids.contains(&key) {
                continue;
            }
            let known = forum_facts(item);
            result.facts.insert(key.clone(), known);
            if filters.rating.is_some_and(|min| {
                known
                    .rating
                    .is_none_or(|rating| rating < u16::from(min) * 100)
            }) || filters.torrent
                && item["torrentcount"]
                    .as_u64()
                    .or_else(|| text(&item["torrentcount"]).parse().ok())
                    .is_none_or(|n| n == 0)
                || filters.expunged && item["expunged"] != true
            {
                continue;
            }
            let pages = text(&item["filecount"]).parse().unwrap_or_default();
            let title = ["title", "title_jpn"]
                .iter()
                .map(|k| text(&item[*k]))
                .find(|t| !t.is_empty())
                .unwrap_or_default();
            let Some(raw_tags) = item["tags"].as_array() else {
                continue;
            };
            if pages == 0 || title.is_empty() || raw_tags.iter().any(|v| text(v).is_empty()) {
                continue;
            }
            if filters.excluded != 0 {
                if !seen.insert(key.clone()) {
                    result.books.remove(&key);
                    continue;
                }
                let category = text(&item["category"]);
                if !filters.matches_category(category) {
                    if !category.is_empty() {
                        result.category_misses += 1;
                    }
                    continue;
                }
            }
            let mut tags: Vec<_> = raw_tags
                .iter()
                .map(|v| {
                    let (k, n) = text(v).split_once(':').unwrap_or(("temp", text(v)));
                    Tag::new(k, n)
                })
                .collect();
            let uploader = text(&item["uploader"]);
            if !matches!(uploader, "" | "(Disowned)") {
                tags.push(Tag::new("uploader", uploader));
            }
            let url = format!("https://{}/g/{id}/{}/", site.host(), key.1);
            let title = Html::parse_fragment(title).root_element().text().collect();
            result.books.insert(
                key,
                Gallery {
                    site,
                    url,
                    title,
                    tags,
                    pages,
                    cover: text(&item["thumb"]).into(),
                },
            );
        }
    }
    Ok(result)
}

type Hint = (Site, u64, String, String, String);
static SUGGESTIONS: Cache<Hint, Vec<Tag>> = Cache::new();

pub(super) fn clear_suggestions(expired_only: bool) -> usize {
    SUGGESTIONS.clear(expired_only)
}

pub fn suggest(site: Site, input: &str) -> Result<Vec<Tag>> {
    suggest_localized(site, input, "")
}

pub fn suggest_localized(site: Site, input: &str, locale: &str) -> Result<Vec<Tag>> {
    ensure!(
        site != Site::Local && public_text(input),
        "Private terms cannot be used in suggestions."
    );
    let raw = input
        .trim()
        .trim_start_matches(['+', '-'])
        .trim()
        .to_lowercase();
    let (namespace, term) = raw.split_once(':').unwrap_or(("", &raw));
    let namespace = namespace.trim();
    ensure!(
        namespace.is_empty() || crate::advanced::namespace(site, namespace),
        "Unsupported suggestion namespace."
    );
    let term = term
        .trim_matches(['"', '$', ' '])
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if term.is_empty() {
        return Ok(vec![]);
    }
    let needle = [
        "full color",
        "english",
        "japanese",
        "chinese",
        "spanish",
        "webtoon",
        "story arc",
        "rough translation",
        "multi-work series",
    ]
    .into_iter()
    .find(|n| {
        Tag::new("tag", n).rank(&term) == Some(0)
            && (namespace.is_empty()
                || if matches!(*n, "english" | "japanese" | "chinese" | "spanish") {
                    namespace == "language"
                } else {
                    matches!(namespace, "tag" | "other")
                })
    })
    .unwrap_or(&term);
    let key = (
        site,
        scope(site)?,
        locale.to_owned(),
        namespace.to_owned(),
        needle.to_owned(),
    );
    SUGGESTIONS.get(key, 128, connection::page_seconds().min(300), || {
        let mut tags = vec![];
        if site == Site::Nh {
            let mut body = json!({"query":needle,"limit":25});
            if !namespace.is_empty() {
                body["type"] = json!(namespace);
            }
            let data = api(site, "/api/v2/tags/search", Some(&body))?;
            for t in data.as_array().context("Invalid suggestions")? {
                tags.push(nhentai::tag(t)?);
            }
        } else {
            let query = if namespace.is_empty() {
                needle.into()
            } else {
                format!("{namespace}:{needle}")
            };
            let data = api(
                site,
                "/api.php",
                Some(&json!({"method":"tagsuggest","text":query})),
            )?;
            if let Some(map) = data["tags"].as_object() {
                for t in map.values() {
                    ensure!(!text(&t["tn"]).is_empty(), "Invalid tag suggestion");
                    tags.push(Tag::new(text(&t["ns"]), text(&t["tn"])));
                }
            } else {
                ensure!(
                    data["tags"].as_array().is_some_and(Vec::is_empty),
                    "Invalid suggestions"
                );
            }
        }
        let mut seen = HashSet::new();
        tags.retain(|t| {
            t.public_tag()
                && (namespace.is_empty()
                    || t.kind == namespace
                    || namespace == "other" && t.kind == "tag")
                && seen.insert(t.clone())
        });
        Ok(tags)
    })
}
