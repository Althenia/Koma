use super::{account, connection, css, gallery::identity, request, transport};
use anyhow::{Context, Result, bail, ensure};
use koma_domain::{Gallery, Site, Tag};
use scraper::{ElementRef, Html, Node};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

fn text(el: ElementRef<'_>) -> String {
    el.text().collect::<String>().trim().to_owned()
}
fn find<'a>(el: ElementRef<'a>, selector: &str) -> Option<ElementRef<'a>> {
    el.select(&css(selector)).next()
}
fn label(el: ElementRef<'_>, selector: &str) -> String {
    find(el, selector).map(text).unwrap_or_default()
}
fn value(el: ElementRef<'_>, selector: &str) -> String {
    find(el, selector)
        .and_then(|x| x.attr("value"))
        .unwrap_or_default()
        .to_owned()
}
fn decode(raw: &str) -> Result<Value> {
    let v: Value = serde_json::from_str(raw).context("Invalid provider response")?;
    ensure!(
        v["error"].is_null() && v["success"] != false,
        "The provider rejected the request."
    );
    Ok(v)
}
fn number(v: &Value) -> Result<u64> {
    v.as_u64().filter(|n| *n > 0).context("Invalid provider ID")
}
fn field(v: &Value) -> Result<&str> {
    v.as_str()
        .filter(|s| !s.trim().is_empty())
        .context("Incomplete provider response")
}
fn safe_link(raw: &str) -> Option<String> {
    let url = transport::https(raw).ok()?;
    url.query()
        .is_none()
        .then(|| super::gallery_link(url.as_str()).ok())
        .flatten()
}

#[derive(Clone)]
pub struct Comment {
    pub id: u64,
    pub user_id: Option<u64>,
    pub author: String,
    pub body: String,
    pub when: String,
    pub score: Option<i32>,
    pub votes: String,
    pub own: bool,
    pub vote: i8,
    pub links: Vec<String>,
}

impl Comment {
    fn nh(id: u64, v: &Value) -> Result<Self> {
        ensure!(
            number(&v["gallery_id"])? == id,
            "Comment belongs to another gallery"
        );
        let body = field(&v["body"])?;
        Ok(Self {
            id: number(&v["id"])?,
            user_id: Some(number(&v["poster"]["id"])?),
            author: field(&v["poster"]["username"])?.into(),
            body: body.into(),
            when: v["post_date"]
                .as_u64()
                .filter(|stamp| *stamp < 253_402_300_800)
                .map(|stamp| {
                    httpdate::fmt_http_date(
                        std::time::UNIX_EPOCH + std::time::Duration::from_secs(stamp),
                    )
                })
                .unwrap_or_default(),
            score: None,
            votes: String::new(),
            own: false,
            vote: 0,
            links: body.split_whitespace().filter_map(safe_link).collect(),
        })
    }
    fn forum(el: ElementRef<'_>) -> Result<Self> {
        let content = find(el, ".c6").context("Comment unavailable")?;
        let id = content
            .attr("id")
            .and_then(|v| v.strip_prefix("comment_"))
            .and_then(|s| s.parse::<u64>().ok())
            .filter(|n| *n > 0)
            .context("Invalid comment ID")?;
        let mut body = String::new();
        for node in content.descendants() {
            match node.value() {
                Node::Text(t) => body.push_str(t),
                Node::Element(e) if e.name() == "br" => body.push('\n'),
                _ => {}
            }
        }
        let author = label(el, ".c3 a");
        let user_id = el.select(&css(".c3 a[href]")).find_map(|link| {
            transport::https(link.attr("href")?)
                .ok()?
                .query_pairs()
                .find_map(|(k, v)| {
                    if k == "showuser" {
                        v.parse().ok()
                    } else {
                        None
                    }
                })
        });
        let mut when = label(el, ".c3")
            .split(" by:")
            .next()
            .unwrap_or_default()
            .to_owned();
        if let Some(edited) = find(el, ".c8 strong") {
            when.push_str(&format!(" · Edited {}", text(edited)));
        }
        let vote = el
            .select(&css(".c4 a"))
            .enumerate()
            .find_map(|(n, a)| {
                a.attr("style")?
                    .replace(' ', "")
                    .contains("color:blue")
                    .then_some(if n == 0 { 1 } else { -1 })
            })
            .unwrap_or(0);
        Ok(Self {
            id,
            user_id,
            author,
            body,
            when,
            own: el.select(&css(".c4 a")).any(|a| text(a) == "Edit"),
            score: label(el, ".c5 span").parse().ok(),
            votes: label(el, ".c7"),
            vote,
            links: content
                .select(&css("a[href]"))
                .filter_map(|a| safe_link(a.attr("href")?))
                .collect(),
        })
    }
}

pub fn comment_site(g: &Gallery) -> Result<String> {
    ensure!(g.site == Site::Nh, "Not an nhentai gallery.");
    let (id, _) = identity(g)?;
    Ok(format!("https://nhentai.net/g/{id}/"))
}

pub struct Discussion {
    source: Site,
    gallery_id: u64,
    pub comments: Vec<Comment>,
    pub pages: u32,
    pub total: Option<u64>,
}
impl Discussion {
    pub fn post_nh(
        &self,
        g: &Gallery,
        user: Option<u64>,
        body: &str,
        pow: &str,
        captcha: &str,
        send: impl FnOnce(&str, Value) -> Result<String>,
    ) -> Result<u64> {
        let (id, _) = identity(g)?;
        ensure!(
            self.source == Site::Nh && g.site == Site::Nh && self.gallery_id == id,
            "Comments belong to another gallery."
        );
        let uid = user
            .filter(|n| *n > 0)
            .context("Sign in to nhentai before posting.")?;
        let body = body.trim();
        validate_comment(Site::Nh, body)?;
        ensure!(
            !self
                .comments
                .iter()
                .any(|c| c.user_id == Some(uid) && c.body.trim() == body),
            "This comment is already on the page. Nothing was sent."
        );
        let pow = decode(pow)?;
        let captcha = decode(captcha)?;
        ensure!(
            pow["difficulty"].as_u64() == Some(0)
                && pow["challenge"].is_string()
                && matches!(captcha["provider"].as_str(), Some("" | "none" | "disabled"))
                && captcha["site_key"].as_str() == Some("")
                && [&pow, &captcha]
                    .iter()
                    .all(|v| v.get("captcha_required").is_none_or(|value| value == false)),
            "Verification required. Nothing was sent. Finish on nhentai, then refresh comments."
        );
        let raw = send(
            &format!("/api/v2/galleries/{id}/comments"),
            json!({"body":body,"pow_challenge":"","pow_nonce":""}),
        )?;
        let receipt = decode(&raw)?;
        let posted = Comment::nh(id, &receipt)
            .context("Comment not confirmed. Refresh before trying again.")?;
        ensure!(
            posted.user_id == Some(uid)
                && posted.body == body
                && receipt["post_date"].as_u64().is_some()
                && !self.comments.iter().any(|c| c.id == posted.id),
            "Comment not confirmed. Refresh before trying again."
        );
        Ok(posted.id)
    }
    pub fn confirms(&self, before: &Self, edit: Option<u64>, body: &str) -> bool {
        self.source == before.source
            && self.gallery_id == before.gallery_id
            && self.comments.iter().any(|comment| {
                comment.own
                    && comment.body.trim() == body.trim()
                    && match edit {
                        Some(id) => {
                            comment.id == id
                                && before
                                    .comments
                                    .iter()
                                    .any(|c| c.id == id && c.own && c.body != comment.body)
                        }
                        None => !before.comments.iter().any(|c| c.id == comment.id),
                    }
            })
    }
    pub fn parse(g: &Gallery, page: u32, raw: &str) -> Result<Self> {
        let (id, _) = identity(g)?;
        ensure!(page > 0 && g.site != Site::Local, "Invalid comment page");
        let (comments, pages, total) = if g.site == Site::Nh {
            let v = decode(raw)?;
            let entries = v["result"].as_array().context("Comments unavailable")?;
            let pages = u32::try_from(v["num_pages"].as_u64().context("Missing comment pages")?)?;
            ensure!(
                page <= pages.max(1) && (pages != 0 || entries.is_empty()),
                "Comment page unavailable"
            );
            (
                entries
                    .iter()
                    .map(|v| Comment::nh(id, v))
                    .collect::<Result<Vec<_>>>()?,
                pages,
                v["total"].as_u64(),
            )
        } else {
            ensure!(page == 1, "All comments are on one page");
            let html = Html::parse_document(raw);
            let root = find(html.root_element(), "#cdiv")
                .context("Comments unavailable. Check gallery access.")?;
            let comments = root
                .select(&css(".c1"))
                .map(Comment::forum)
                .collect::<Result<Vec<_>>>()?;
            let count = comments.len() as u64;
            (comments, 1, Some(count))
        };
        let mut seen = HashSet::new();
        ensure!(
            comments.iter().all(|c| seen.insert(c.id))
                && total.is_none_or(|t| t >= comments.len() as u64),
            "Invalid comment page"
        );
        Ok(Self {
            source: g.site,
            gallery_id: id,
            comments,
            pages,
            total,
        })
    }
}

pub fn validate_comment(site: Site, body: &str) -> Result<()> {
    let n = body.trim().chars().count();
    match site {
        Site::Local => bail!("Local books have no provider comments"),
        Site::Nh => ensure!((10..=1000).contains(&n), "Enter 10 to 1,000 characters."),
        _ => ensure!(n >= 3, "Enter at least three characters."),
    }
    Ok(())
}

pub struct Favorite {
    pub category: Option<usize>,
    pub names: Vec<String>,
    pub note: String,
    pub slots: String,
    pub counts: Vec<String>,
    pub published: Option<bool>,
}
impl Favorite {
    pub fn published_first(raw: &str) -> Option<bool> {
        let doc = Html::parse_document(raw);
        match label(
            doc.root_element(),
            ".searchnav option[selected], .sorttype, .searchnav strong",
        )
        .as_str()
        {
            "Published Time" => Some(true),
            "Favorited Time" => Some(false),
            _ => None,
        }
    }
    fn can_save(&self, note: &str) -> Result<()> {
        if self.note.is_empty() && !note.trim().is_empty() {
            let slots = self.slots.to_lowercase();
            let full = slots.contains("no free")
                || slots.contains("no more")
                || slots.starts_with("0 note slots")
                || slots.contains("slots are full");
            ensure!(
                !full,
                "Favorite note slots are full. Free a slot before saving this draft."
            );
        }
        Ok(())
    }
    pub fn parse(site: Site, popup: &str, detail: &str) -> Result<Self> {
        ensure!(site != Site::Local, "No remote favorites for local books");
        if site == Site::Nh {
            let saved = decode(popup)?["favorited"]
                .as_bool()
                .context("Favorite status unavailable")?;
            return Ok(Self {
                category: saved.then_some(0),
                names: vec![],
                note: String::new(),
                slots: String::new(),
                counts: vec![],
                published: None,
            });
        }
        let html = Html::parse_document(popup);
        let names = html
            .select(&css(".nosel > div > div:nth-child(5)"))
            .take(10)
            .map(text)
            .collect::<Vec<_>>();
        ensure!(
            !names.is_empty(),
            "Favorite categories unavailable. Check sign-in."
        );
        let note = find(
            html.root_element(),
            "#galpop textarea,textarea[name=favnote]",
        )
        .context("Favorite note unavailable")?
        .text()
        .collect();
        let slots = html
            .root_element()
            .text()
            .find(|t| t.to_lowercase().contains("note slot"))
            .unwrap_or_default()
            .trim()
            .to_owned();
        let doc = Html::parse_document(detail);
        let fav =
            find(doc.root_element(), "#favoritelink").context("Favorite status unavailable")?;
        let category = if let Some(style) =
            find(doc.root_element(), "#fav > .i").and_then(|x| x.attr("style"))
        {
            let position = style.replace(' ', "");
            let offset = position
                .split_once("position:0px-")
                .and_then(|(_, s)| s.split_once("px"))
                .and_then(|(s, _)| s.parse::<usize>().ok())
                .and_then(|n| n.checked_sub(2))
                .context("Unknown favorite category")?;
            ensure!(
                offset % 19 == 0 && offset / 19 < names.len(),
                "Unknown favorite category"
            );
            Some(offset / 19)
        } else {
            ensure!(
                text(fav).eq_ignore_ascii_case("Add to Favorites"),
                "Unknown favorite status"
            );
            None
        };
        Ok(Self {
            category,
            names,
            note,
            slots,
            counts: vec![],
            published: None,
        })
    }
}

type Tags = Vec<(u64, String)>;
fn nh_tags(v: &Value) -> Result<Tags> {
    let mut ids = HashSet::new();
    v["tags"]
        .as_array()
        .context("Tags unavailable")?
        .iter()
        .map(|t| {
            let id = number(&t["id"])?;
            ensure!(ids.insert(id), "Duplicate tag ID");
            let kind = field(&t["type"])?;
            ensure!(
                super::nhentai::NH_KINDS.contains(&kind),
                "Unknown nhentai tag type."
            );
            Ok((id, format!("{kind}:{}", field(&t["name"])?)))
        })
        .collect()
}
pub fn blocked_tags() -> Result<Vec<(u64, String)>> {
    parse_blacklist(&request(Site::Nh, "/api/v2/blacklist")?)
}

pub fn unblock_tag(tag: u64) -> Result<Vec<(u64, String)>> {
    let scope = transport::scope(Site::Nh)?;
    let session = account::session(Site::Nh)?;
    let (header, value) = account::header(Site::Nh, &session).context("Sign in first.")?;
    let response = super::connection::snapshot()?
        .0
        .post("https://nhentai.net/api/v2/blacklist")
        .header(header, account::confidential(&value)?)
        .header("Content-Type", "application/json")
        .send(json!({"removed":[tag]}).to_string().as_bytes())
        .map_err(|_| anyhow::anyhow!("Change not confirmed. Look again before retrying."))?;
    ensure!(
        response.status().is_success() && scope == transport::scope(Site::Nh)?,
        "Change not confirmed. Look again before retrying."
    );
    let left = blocked_tags()?;
    ensure!(
        left.iter().all(|(id, _)| *id != tag),
        "Change not confirmed. Look again before retrying."
    );
    Ok(left)
}

pub fn parse_blacklist(raw: &str) -> Result<Tags> {
    let v = decode(raw)?;
    let tags = nh_tags(&v)?;
    ensure!(
        v["count"].as_u64() == Some(tags.len() as u64),
        "Incomplete blacklist"
    );
    Ok(tags)
}

fn check_blacklist_ids(raw: &str, blocked: &Tags) -> Result<()> {
    let response = decode(raw)?;
    let ids = response.as_array().context("Blacklist IDs unavailable.")?;
    let selected = ids.iter().map(number).collect::<Result<HashSet<_>>>()?;
    ensure!(
        ids.len() == selected.len()
            && selected.len() == blocked.len()
            && blocked.iter().all(|(id, _)| selected.contains(id)),
        "Blacklist changed. Refresh before modifying tags."
    );
    Ok(())
}

pub fn resolve_blacklist(
    g: &Gallery,
    raw_ids: &str,
    list: &str,
    raw_gallery: &str,
) -> Result<View> {
    ensure!(g.site == Site::Nh, "Blacklist IDs are scoped to nhentai.");
    let (id, _) = identity(g)?;
    let blocked = parse_blacklist(list)?;
    check_blacklist_ids(raw_ids, &blocked)?;
    let gallery = decode(raw_gallery)?;
    ensure!(number(&gallery["id"])? == id, "Wrong gallery.");
    let names: HashMap<_, _> = blocked.iter().map(|(n, name)| (*n, name)).collect();
    let mut available = Vec::new();
    for (n, name) in nh_tags(&gallery)? {
        if let Some(expected) = names.get(&n) {
            ensure!(
                **expected == name,
                "Mismatched blacklist tag. Refresh before modifying tags."
            );
        } else {
            available.push((n, name));
        }
    }
    Ok(View::Blacklist { blocked, available })
}

#[derive(Clone)]
pub struct Watched {
    pub id: u64,
    pub name: String,
    pub weight: i32,
    pub color: String,
    pub watch: bool,
    pub hidden: bool,
}
pub struct TagSet {
    pub selected: Option<u32>,
    pub sets: Vec<(u32, String)>,
    pub enabled: bool,
    pub color: String,
    pub tags: Vec<Watched>,
}
impl TagSet {
    pub fn search(&self, query: &str) -> Vec<&Watched> {
        let text = query.trim().to_lowercase();
        let (namespace, term) = text.split_once(':').unwrap_or(("", &text));
        let mut hits = self
            .tags
            .iter()
            .filter_map(|item| {
                let (ns, name) = item.name.split_once(':').unwrap_or(("temp", &item.name));
                if !namespace.is_empty() && !ns.eq_ignore_ascii_case(namespace.trim()) {
                    return None;
                }
                let tag = Tag::new(ns, name);
                tag.rank(term.trim()).map(|rank| (rank, item))
            })
            .collect::<Vec<_>>();
        hits.sort_by_key(|(rank, _)| *rank);
        hits.into_iter().map(|(_, item)| item).collect()
    }
    pub fn highlights(&self) -> HashMap<Tag, u32> {
        let color = |s: &str| {
            let v = s.trim().trim_start_matches('#');
            matches!(v.len(), 6 | 8)
                .then(|| u32::from_str_radix(v, 16).ok().map(|n| n & 0xffffff))
                .flatten()
        };
        self.tags
            .iter()
            .filter(|item| self.enabled && item.watch && !item.hidden)
            .map(|item| {
                let (ns, name) = item.name.split_once(':').unwrap_or(("temp", &item.name));
                (
                    Tag::new(ns, name),
                    color(&item.color)
                        .or_else(|| color(&self.color))
                        .unwrap_or(0x2a67b3),
                )
            })
            .collect()
    }
    pub fn can_activate(&self) -> bool {
        !self.enabled && self.tags.is_empty()
    }
    pub fn activation_name(&self, name: &str) -> Result<String> {
        let name = name.trim();
        ensure!(
            self.can_activate(),
            "Choose an empty, disabled set. All other sets stay unchanged."
        );
        ensure!(
            !name.is_empty() && !name.chars().any(char::is_control) && name.chars().count() <= 64,
            "Enter a set name of up to 64 characters."
        );
        ensure!(
            !self
                .sets
                .iter()
                .any(|(id, old)| Some(*id) != self.selected && old.eq_ignore_ascii_case(name)),
            "A set already has this name."
        );
        Ok(name.into())
    }
    pub fn parse(raw: &str) -> Result<Self> {
        let doc = Html::parse_document(raw);
        let root = doc.root_element();
        let sets = root
            .select(&css("#tagset_outer select option"))
            .filter_map(|o| {
                Some((
                    o.attr("value")?.parse::<u32>().ok().filter(|v| *v != 0)?,
                    text(o),
                ))
            })
            .collect::<Vec<_>>();
        ensure!(
            !sets.is_empty() && find(root, "#usertags_outer").is_some(),
            "Tag sets unavailable. Check sign-in."
        );
        let selected = find(root, "#tagset_outer select option[selected]")
            .and_then(|e| e.attr("value"))
            .and_then(|v| v.parse().ok());
        let mut ids = HashSet::new();
        ensure!(
            sets.iter().all(|(id, _)| ids.insert(*id))
                && selected.is_none_or(|id| ids.contains(&id)),
            "Malformed provider tag sets"
        );
        let mut tag_ids = HashSet::new();
        let mut tags = vec![];
        for el in root.select(&css("#usertags_outer > div[id^=usertag_]")) {
            let id = el
                .attr("id")
                .and_then(|x| x.strip_prefix("usertag_"))
                .context("Invalid user tag")?
                .parse::<u64>()?;
            if id == 0 {
                continue;
            }
            ensure!(tag_ids.insert(id), "Duplicate provider tag ID");
            let name = find(el, &format!("#tagpreview_{id}"))
                .and_then(|x| x.attr("title"))
                .context("Missing tag name")?
                .to_string();
            tags.push(Watched {
                id,
                name,
                weight: value(el, &format!("#tagweight_{id}")).parse()?,
                color: value(el, &format!("#tagcolor_{id}")),
                watch: find(el, &format!("#tagwatch_{id}[checked]")).is_some(),
                hidden: find(el, &format!("#taghide_{id}[checked]")).is_some(),
            });
        }
        Ok(Self {
            selected,
            sets,
            tags,
            enabled: find(root, "#tagset_enable[checked]").is_some(),
            color: value(root, "#tagcolor"),
        })
    }
}

pub fn watch_colors() -> Result<std::collections::BTreeMap<u32, HashMap<Tag, u32>>> {
    let mut colors = std::collections::BTreeMap::new();
    let site = Site::Ex;
    if account::header(site, &account::session(site)?).is_none() {
        return Ok(colors);
    }
    let scope = transport::scope(site)?;
    let first = TagSet::parse(&request(site, "/mytags?tagset=1")?)?;
    let id = first.selected.unwrap_or(1);
    colors.insert(id, first.highlights());
    ensure!(
        first.sets.len() <= 64,
        "Too many tag sets. Open a set to refresh it separately."
    );
    for (n, _) in first.sets.into_iter().filter(|(n, _)| *n != id) {
        ensure!(
            transport::scope(site)? == scope,
            "Session changed. Refresh your tags."
        );
        let set = TagSet::parse(&request(site, &format!("/mytags?tagset={n}"))?)?;
        ensure!(set.selected.is_none_or(|v| v == n), "Tag set unavailable");
        colors.insert(n, set.highlights());
    }
    ensure!(
        transport::scope(site)? == scope,
        "Session changed. Refresh your tags."
    );
    Ok(colors)
}

pub fn statistics(raw: &str) -> Result<Vec<String>> {
    let doc = Html::parse_document(raw);
    let total = label(doc.root_element(), ".stuffbox > p > strong");
    ensure!(
        total.replace(',', "").parse::<u64>().is_ok(),
        "Statistics unavailable. Check your access."
    );
    let mut lines = vec![format!("{total} total visits")];
    for (period, tr) in ["All time", "Year", "Month", "Day"]
        .into_iter()
        .zip(doc.select(&css(".stuffbox > table > tbody > tr:nth-child(even)")))
    {
        let rank = label(tr, "td:nth-child(4)");
        let score = label(tr, "td:nth-child(5)");
        if matches!(
            rank.as_str(),
            "-" | "—" | "N/A" | "Not on the list" | "Not Ranked"
        ) {
            lines.push(format!("{period} · Unranked"));
        } else if !rank.is_empty() {
            lines.push(format!("{period} · Rank {rank} · Score {score}"));
        }
    }
    if lines.len() == 1 {
        lines.push("Rank unavailable to this account".into());
    }
    for (period, graph) in ["Daily", "Monthly", "Yearly"]
        .into_iter()
        .zip(doc.select(&css("#graphs > div")))
    {
        let cells = |s: &str| graph.select(&css(s)).map(text).collect::<Vec<_>>();
        let labels = cells("tr:nth-child(4) .stdk");
        let visits = cells("tr:nth-child(6) .stdv");
        let hits = cells("tr:nth-child(8) .stdv");
        ensure!(
            labels.len() == visits.len() && labels.len() == hits.len(),
            "Incomplete gallery statistics"
        );
        for ((date, v), h) in labels.into_iter().zip(visits).zip(hits) {
            lines.push(format!(
                "{period} · {date} · {v} visits · {h} image accesses"
            ));
        }
    }
    Ok(lines)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Topic {
    Comments(u32),
    Favorite,
    Statistics,
    Tags,
    TagSet(u32),
    Blacklist,
    RandomFavorite,
}
pub enum View {
    Comments(Discussion),
    Favorite(Favorite),
    RandomFavorite(String),
    Statistics(Vec<String>),
    Tags {
        rating: String,
        tags: Vec<(String, i8)>,
    },
    TagSet(TagSet),
    Blacklist {
        blocked: Tags,
        available: Tags,
    },
}
#[derive(Clone)]
pub enum Change {
    Comment { edit: Option<u64>, body: String },
    Vote(u64, bool),
    Delete(u64),
    Report(u64, String, String),
    Favorite(Option<usize>, String),
    SortFavorites(bool),
    Rate(u8),
    Tag(String, bool),
    Blacklist(u64, bool),
    SaveTag(Watched),
    RemoveTag(u64),
    SetOptions(bool, String),
    ActivateSet(String),
}

pub struct Snapshot {
    pub view: View,
    pub signed_in: bool,
    pub topic: Topic,
    gallery: Gallery,
    scope: u64,
}

pub fn forum_tags(raw: &str) -> Result<View> {
    let html = Html::parse_document(raw);
    let root = html.root_element();
    ensure!(find(root, "#taglist").is_some(), "Gallery tags unavailable");
    let tags = root
        .select(&css("#taglist div[id^=td_]"))
        .filter_map(|a| {
            let name = a.attr("id")?.strip_prefix("td_")?.replace('_', " ");
            let a = find(a, "a")?;
            let vote = match a.attr("class") {
                Some("tup") => 1,
                Some("tdn") => -1,
                _ => 0,
            };
            Some((name, vote))
        })
        .collect();
    Ok(View::Tags {
        rating: label(root, "#rating_label"),
        tags,
    })
}

pub fn random_favorite_link(raw: &str) -> Result<String> {
    let data = decode(raw)?;
    let id = number(data.get("gallery_id").unwrap_or(&data["id"]))
        .context("No random provider favorite available")?;
    Ok(format!("https://nhentai.net/g/{id}/"))
}

pub fn load(g: &Gallery, topic: Topic) -> Result<Snapshot> {
    let (id, key) = identity(g)?;
    let site = g.site;
    let nh = site == Site::Nh;
    let signed_in = account::header(site, &account::session(site)?).is_some();
    ensure!(
        signed_in || matches!(topic, Topic::Comments(_) | Topic::Tags | Topic::Statistics),
        "Sign in to {} in Settings first.",
        site.name()
    );
    let detail = format!("/g/{id}/{key}/");
    let api = format!("/api/v2/galleries/{id}");
    let scope = transport::scope(site)?;
    let view = match topic {
        Topic::Comments(page) => {
            ensure!(page > 0 && (nh || page == 1), "Invalid comment page");
            let path = if nh {
                format!("{api}/comments?page={page}")
            } else {
                format!("{detail}?hc=1")
            };
            let mut d = Discussion::parse(g, page, &request(site, &path)?)?;
            if nh {
                if d.total.is_none() {
                    d.total = request(site, &format!("{api}/comments/count"))
                        .ok()
                        .and_then(|s| s.trim().parse().ok());
                }
                if signed_in
                    && let Ok(raw) = request(site, "/api/v2/user")
                    && let Ok(user) = decode(&raw)
                    && let Ok(uid) = number(&user["id"])
                {
                    for c in &mut d.comments {
                        c.own = c.user_id == Some(uid);
                    }
                }
            }
            View::Comments(d)
        }
        Topic::Favorite if nh => View::Favorite(Favorite::parse(
            site,
            &request(site, &format!("{api}/favorite"))?,
            "",
        )?),
        Topic::Favorite => {
            let popup = request(
                site,
                &format!("/gallerypopups.php?gid={id}&t={key}&act=addfav"),
            )?;
            let mut favorite = Favorite::parse(site, &popup, &request(site, &detail)?)?;
            if let Ok(raw) = request(site, "/favorites.php") {
                favorite.published = Favorite::published_first(&raw);
                favorite.counts = Html::parse_document(&raw)
                    .select(&css(".nosel > .fp > div:first-child"))
                    .take(10)
                    .map(text)
                    .collect();
            }
            View::Favorite(favorite)
        }
        Topic::Statistics if !nh => View::Statistics(statistics(&request(
            Site::Ex,
            &format!("/stats.php?gid={id}&t={key}"),
        )?)?),
        Topic::Tags if !nh => forum_tags(&request(site, &detail)?)?,
        Topic::TagSet(n) if !nh && n > 0 => {
            let set = TagSet::parse(&request(Site::Ex, &format!("/mytags?tagset={n}"))?)?;
            ensure!(
                set.sets.iter().any(|(i, _)| *i == n) && set.selected.is_none_or(|id| id == n),
                "Tag set unavailable"
            );
            View::TagSet(set)
        }
        Topic::RandomFavorite if nh => View::RandomFavorite(random_favorite_link(&request(
            site,
            "/api/v2/favorites/random",
        )?)?),
        Topic::Blacklist if nh => resolve_blacklist(
            g,
            &request(site, "/api/v2/blacklist/ids")?,
            &request(site, "/api/v2/blacklist")?,
            &request(site, &api)?,
        )?,
        _ => bail!("Not available on {}", site.name()),
    };
    ensure!(
        scope == transport::scope(site)?,
        "Session changed. Refresh this view."
    );
    Ok(Snapshot {
        view,
        signed_in,
        topic,
        gallery: g.clone(),
        scope,
    })
}

enum Payload {
    Json(Value),
    Form(Vec<(&'static str, String)>),
    Delete,
    Empty,
    Sort,
}
fn api_credentials(raw: &str) -> Result<Value> {
    let session = account::session(Site::Ex)?;
    let uid = session["cookie"]
        .as_str()
        .and_then(|value| {
            value.split(';').find_map(|item| {
                item.trim()
                    .strip_prefix("ipb_member_id=")?
                    .parse::<u64>()
                    .ok()
            })
        })
        .context("Check your E-Hentai sign-in.")?;
    let html = Html::parse_document(raw);
    for script in html.select(&css("script")) {
        let source = text(script);
        let variable = |name: &str| {
            source.split(';').find_map(|line| {
                let (key, v) = line.trim().split_once('=')?;
                (key.split_whitespace().last() == Some(name))
                    .then(|| v.trim().trim_matches(['\'', '"']))
            })
        };
        if let Some(key) = variable("apikey")
            && !key.is_empty()
        {
            if let Some(owner) = variable("apiuid") {
                ensure!(
                    owner.parse::<u64>().ok() == Some(uid),
                    "Session changed. Check your sign-in."
                );
            }
            return Ok(json!({"apiuid":uid,"apikey":key}));
        }
    }
    bail!("Provider permission unavailable. Refresh your sign-in.")
}
fn checked_color(raw: &str) -> Result<String> {
    let s = raw.trim().strip_prefix('#').unwrap_or(raw.trim());
    ensure!(
        matches!(s.len(), 0 | 6 | 8) && s.bytes().all(|b| b.is_ascii_hexdigit()),
        "Use six or eight hexadecimal digits for the color, or leave it blank."
    );
    Ok(s.to_owned())
}
fn check_tag(name: &str) -> Result<()> {
    ensure!(
        koma_domain::public_text(name)
            && name.split_once(':').is_some_and(|(ns, term)| !ns.is_empty()
                && ns.bytes().all(|c| c.is_ascii_lowercase())
                && !matches!(ns, "local" | "uploader")
                && !term.trim().is_empty()
                && !term.contains(':'))
            && !name.contains([',', '\n', '\r', '\0'])
            && name.len() <= 256,
        "Enter one tag, including its namespace."
    );
    Ok(())
}

impl Snapshot {
    fn send(&self, site: Site, path: &str, payload: Payload) -> Result<String> {
        let session = account::session(site)?;
        let (k, v) = account::header(site, &session).context("Sign in before submitting")?;
        ensure!(
            self.scope == transport::scope(self.gallery.site)?
                && session == account::session(site)?,
            "Session changed. Reload before submitting."
        );
        let host = if matches!(self.topic, Topic::TagSet(_)) {
            transport::host(site, path)
        } else {
            site.host()
        };
        let url = format!("https://{host}{path}");
        let (client, _, _) = connection::snapshot()?;
        let form = matches!(payload, Payload::Form(_));
        let v = account::confidential(&v)?;
        let mut response = match payload {
            Payload::Delete => client.delete(&url).header(k, v).call(),
            Payload::Empty => client.post(&url).header(k, v).send_empty(),
            Payload::Json(data) => client.post(&url).header(k, v).send_json(data),
            Payload::Form(data) => client.post(&url).header(k, v).send_form(data),
            Payload::Sort => client.get(&url).header(k, v).call(),
        }
        .map_err(|e| match e {
            ureq::Error::StatusCode(401 | 403) => anyhow::anyhow!(
                "Access denied. Sign in again or complete verification on the provider site."
            ),
            ureq::Error::StatusCode(429) => {
                anyhow::anyhow!("Rate limit reached. Wait before trying again.")
            }
            ureq::Error::StatusCode(n) => anyhow::anyhow!("HTTP {n}. Change not confirmed."),
            _ => anyhow::anyhow!("No confirmation. Refresh before submitting again."),
        })?;
        ensure!(
            response.status().is_success()
                || form && matches!(response.status().as_u16(), 302 | 303),
            "Unexpected redirect. Check sign-in and refresh."
        );
        let raw = response
            .body_mut()
            .with_config()
            .limit(6_000_000)
            .read_to_string()
            .context("No confirmation. Refresh before submitting again.")?;
        if form {
            ensure!(
                !raw.contains("No more tags can be added"),
                "Tag set is full."
            );
            ensure!(
                !raw.to_lowercase().contains("note slots are full"),
                "Favorite note slots are full. Your draft is unchanged."
            );
            ensure!(
                Html::parse_document(&raw)
                    .select(&css("p.br"))
                    .next()
                    .is_none(),
                "The provider rejected the change. Check your input or sign-in."
            );
        }
        Ok(raw)
    }

    pub fn submit(&self, change: Change) -> Result<(String, Result<Snapshot>)> {
        ensure!(self.signed_in, "Sign in before submitting");
        let g = &self.gallery;
        let (id, key) = identity(g)?;
        let site = g.site;
        let nh = site == Site::Nh;
        let detail = format!("/g/{id}/{key}/");
        let gallery_api = |mut body: Value| -> Result<Value> {
            let auth = api_credentials(&request(site, &detail)?)?;
            body["apiuid"] = auth["apiuid"].clone();
            body["apikey"] = auth["apikey"].clone();
            body["gid"] = json!(id);
            body["token"] = json!(key);
            decode(&self.send(site, "/api.php", Payload::Json(body))?)
        };
        let mut next = self.topic;
        let mut message = "Confirmed by provider.".to_string();
        let mut readback = false;
        match (&self.view, &change) {
            (View::Comments(d), Change::Comment { edit, body }) => {
                let body = body.trim();
                validate_comment(site, body)?;
                if nh {
                    ensure!(edit.is_none(), "Editing is unavailable on nhentai");
                    let user = decode(&request(site, "/api/v2/user")?)?;
                    let uid = number(&user["id"])
                        .context("Could not verify the posting account. Nothing was sent.")?;
                    let latest = Discussion::parse(
                        g,
                        1,
                        &request(site, &format!("/api/v2/galleries/{id}/comments?page=1"))?,
                    )?;
                    ensure!(
                        !d.comments
                            .iter()
                            .any(|c| c.user_id == Some(uid) && c.body.trim() == body),
                        "Your comment is already visible. Nothing was sent."
                    );
                    let pow = request(site, "/api/v2/pow?action=comment")?;
                    let captcha = request(site, "/api/v2/captcha")?;
                    latest.post_nh(g, Some(uid), body, &pow, &captcha, |path, payload| {
                        self.send(site, path, Payload::Json(payload))
                    })?;
                    next = Topic::Comments(1);
                } else {
                    let data = if let Some(cid) = edit {
                        ensure!(
                            d.comments
                                .iter()
                                .any(|c| c.id == *cid && c.own && c.body != body),
                            "Select your own comment and change its text."
                        );
                        vec![
                            ("edit_comment", cid.to_string()),
                            ("commenttext_edit", body.into()),
                        ]
                    } else {
                        vec![("commenttext_new", body.into())]
                    };
                    self.send(site, &detail, Payload::Form(data))?;
                    readback = true;
                }
            }
            (View::Comments(d), Change::Vote(cid, up)) if !nh => {
                let direction = if *up { 1 } else { -1 };
                ensure!(
                    d.comments
                        .iter()
                        .any(|c| c.id == *cid && !c.own && c.vote != direction),
                    "This vote is not available"
                );
                let v = gallery_api(
                    json!({"method":"votecomment","comment_id":cid,"comment_vote":direction}),
                )?;
                ensure!(
                    v["comment_id"].as_u64().is_none_or(|n| n == *cid),
                    "Vote returned for the wrong comment."
                );
                let score = v["comment_score"]
                    .as_i64()
                    .context("Vote not confirmed. Refresh first.")?;
                message = format!("Provider score: {score}");
                readback = true;
            }
            (View::Comments(d), Change::Delete(cid)) if nh => {
                ensure!(
                    d.comments.iter().any(|c| c.id == *cid && c.own),
                    "Select your own comment"
                );
                let raw = self.send(site, &format!("/api/v2/comments/{cid}"), Payload::Delete)?;
                ensure!(
                    decode(&raw)?["success"] == true,
                    "Deletion not confirmed. Refresh first."
                );
                next = Topic::Comments(1);
            }
            (View::Comments(d), Change::Report(cid, category, reason)) if nh => {
                ensure!(
                    d.comments.iter().any(|c| c.id == *cid && !c.own),
                    "Select another user's comment"
                );
                ensure!(
                    matches!(
                        category.as_str(),
                        "spam" | "doxxing" | "threats" | "csam" | "other"
                    ) && reason.chars().count() <= 500,
                    "Choose a category and limit the reason to 500 characters."
                );
                let raw = self.send(
                    site,
                    &format!("/api/v2/comments/{cid}/flag"),
                    Payload::Json(json!({"category":category,"reason":reason})),
                )?;
                ensure!(decode(&raw)?["success"] == true, "Report not confirmed");
            }
            (View::Favorite(f), Change::Favorite(category, note)) => {
                ensure!(
                    f.category != *category || f.note != *note && category.is_some(),
                    "No favorite changes to save."
                );
                if nh {
                    ensure!(
                        note.is_empty() && category.is_none_or(|n| n == 0),
                        "nhentai does not support categories or notes"
                    );
                    let payload = if category.is_some() {
                        Payload::Empty
                    } else {
                        Payload::Delete
                    };
                    let raw =
                        self.send(site, &format!("/api/v2/galleries/{id}/favorite"), payload)?;
                    ensure!(
                        Favorite::parse(site, &raw, "")?.category == *category,
                        "Favorite change not confirmed. Refresh first."
                    );
                } else {
                    ensure!(
                        category.is_none_or(|n| n < f.names.len()),
                        "Select a favorite category"
                    );
                    f.can_save(note)?;
                    let cat = category.map_or_else(|| "favdel".to_string(), |n| n.to_string());
                    let apply = if f.category.is_some() {
                        "Apply Changes"
                    } else {
                        "Add to Favorites"
                    };
                    self.send(
                        site,
                        &format!("/gallerypopups.php?gid={id}&t={key}&act=addfav"),
                        Payload::Form(vec![
                            ("favcat", cat),
                            ("favnote", note.clone()),
                            ("apply", apply.into()),
                            ("update", "1".into()),
                        ]),
                    )?;
                    readback = true;
                }
            }
            (View::Favorite(_), Change::SortFavorites(published)) if !nh => {
                let path = if *published {
                    "/favorites.php?inline_set=fs_p"
                } else {
                    "/favorites.php?inline_set=fs_f"
                };
                let raw = self.send(site, path, Payload::Sort)?;
                ensure!(
                    Favorite::published_first(&raw) == Some(*published),
                    "Check the sort order in provider favorites."
                );
            }
            (View::Tags { .. }, Change::Rate(rating)) => {
                ensure!((1..=10).contains(rating), "Select ½ to 5 stars");
                let v = gallery_api(json!({"method":"rategallery","rating":rating}))?;
                let stars = v["rating_usr"]
                    .as_f64()
                    .or_else(|| v["rating_usr"].as_str()?.parse().ok())
                    .context("Rating not confirmed. Refresh first.")?;
                ensure!(
                    stars.is_finite() && (stars * 2.0 - f64::from(*rating)).abs() < 0.001,
                    "Invalid provider rating"
                );
                message = format!("Your rating: {stars} stars");
            }
            (View::Tags { tags, .. }, Change::Tag(name, up)) => {
                check_tag(name)?;
                let vote = if *up { 1 } else { -1 };
                ensure!(
                    !tags.contains(&(name.clone(), vote))
                        && (*up || tags.iter().any(|(t, _)| t == name)),
                    "This tag vote is not available"
                );
                gallery_api(json!({"method":"taggallery","tags":name,"vote":vote}))?;
                readback = true;
            }
            (View::Blacklist { blocked, available }, Change::Blacklist(tag, add)) if nh => {
                let source = if *add { available } else { blocked };
                ensure!(source.iter().any(|(t, _)| t == tag), "Tag not available");
                check_blacklist_ids(&request(site, "/api/v2/blacklist/ids")?, blocked)?;
                let data = if *add {
                    json!({"added":[tag]})
                } else {
                    json!({"removed":[tag]})
                };
                let v = decode(&self.send(site, "/api/v2/blacklist", Payload::Json(data))?)?;
                let count = if *add {
                    blocked.len() + 1
                } else {
                    blocked.len() - 1
                };
                ensure!(
                    v["success"] == true && v["count"].as_u64() == Some(count as u64),
                    "Blacklist change not confirmed. Refresh before trying again."
                );
                readback = true;
            }
            (View::TagSet(set), change) => {
                let Topic::TagSet(n) = self.topic else {
                    bail!("Missing tag set")
                };
                let path = format!("/mytags?tagset={n}");
                let mut form = vec![];
                match change {
                    Change::RemoveTag(id) => {
                        ensure!(set.tags.iter().any(|t| t.id == *id), "Tag not found");
                        form.extend([
                            ("usertag_action", "mass".into()),
                            ("usertag_target", "0".into()),
                            ("modify_usertags[]", id.to_string()),
                        ]);
                    }
                    Change::ActivateSet(name) => {
                        let name = set.activation_name(name)?;
                        let current = TagSet::parse(&request(Site::Ex, &path)?)?;
                        ensure!(
                            current.can_activate()
                                && current.selected == set.selected
                                && current.sets == set.sets
                                && current.color == set.color,
                            "This tag set changed. Refresh before creating a set."
                        );
                        form.extend([
                            ("tagset_action", "update".into()),
                            ("tagset_name", name),
                            ("tagset_enable", "on".into()),
                            ("tagset_color", checked_color(&set.color)?),
                        ]);
                    }
                    Change::SetOptions(enabled, color) => {
                        form.extend([
                            ("tagset_action", "update".into()),
                            ("tagset_name", String::new()),
                            ("tagset_color", checked_color(color)?),
                        ]);
                        if *enabled {
                            form.push(("tagset_enable", "on".into()));
                        }
                    }
                    Change::SaveTag(t) => {
                        check_tag(&t.name)?;
                        ensure!(
                            (-99..=99).contains(&t.weight),
                            "Use a weight between −99 and 99."
                        );
                        ensure!(!(t.watch && t.hidden), "Choose Watch, Hide, or neither.");
                        let color = checked_color(&t.color)?;
                        if t.id == 0 {
                            ensure!(
                                !set.tags.iter().any(|x| x.name == t.name),
                                "Already in this set"
                            );
                            form.extend([
                                ("usertag_action", "add".into()),
                                ("tagname_new", t.name.clone()),
                                ("usertag_target", "0".into()),
                                ("tagweight_new", t.weight.to_string()),
                                ("tagcolor_new", color),
                            ]);
                            if t.watch {
                                form.push(("tagwatch_new", "on".into()));
                            }
                            if t.hidden {
                                form.push(("taghide_new", "on".into()));
                            }
                        } else {
                            ensure!(
                                set.tags.iter().any(|x| x.id == t.id && x.name == t.name),
                                "Tag not in this set"
                            );
                            let auth = api_credentials(&request(Site::Ex, &path)?)?;
                            let data = json!({
                                "method":"setusertag", "apiuid":auth["apiuid"], "apikey":auth["apikey"],
                                "tagcolor":color, "taghide":u8::from(t.hidden), "tagwatch":u8::from(t.watch),
                                "tagid":t.id,"tagweight":t.weight.to_string()
                            });
                            decode(&self.send(Site::Ex, "/api.php", Payload::Json(data))?)?;
                        }
                    }
                    _ => bail!("Unsupported tag action"),
                }
                if !form.is_empty() {
                    self.send(Site::Ex, &path, Payload::Form(form))?;
                }
                readback = true;
            }
            _ => bail!("Unavailable for this provider or view"),
        }
        ensure!(
            self.scope == transport::scope(site)?,
            "Session changed. Check the provider before submitting again."
        );
        let refreshed = load(g, next);
        if readback {
            let fresh = refreshed.as_ref().map_err(|e| {
                anyhow::anyhow!("Change unconfirmed. Refresh before resubmitting. {e}")
            })?;
            let confirmed = match (&fresh.view, &change) {
                (View::Comments(d), Change::Comment { edit, body }) => {
                    matches!(&self.view, View::Comments(old) if d.confirms(old, *edit, body))
                }
                (View::Comments(d), Change::Vote(cid, up)) => d
                    .comments
                    .iter()
                    .any(|c| c.id == *cid && c.vote == if *up { 1 } else { -1 }),
                (View::Favorite(f), Change::Favorite(category, note)) => {
                    ensure!(
                        category.is_none() || &f.note == note,
                        "Note not confirmed. Check available favorite note slots before retrying."
                    );
                    f.category == *category
                }
                (View::Blacklist { blocked, .. }, Change::Blacklist(id, add)) => {
                    blocked.iter().any(|(tag, _)| id == tag) == *add
                }
                (View::Tags { tags, .. }, Change::Tag(name, up)) => {
                    tags.contains(&(name.clone(), if *up { 1 } else { -1 }))
                }
                (View::TagSet(set), Change::SaveTag(t)) => set.tags.iter().any(|x| {
                    (t.id == 0 || x.id == t.id)
                        && x.name == t.name
                        && x.watch == t.watch
                        && x.hidden == t.hidden
                        && x.weight == t.weight
                        && x.color
                            .eq_ignore_ascii_case(t.color.trim_start_matches('#'))
                }),
                (View::TagSet(set), Change::RemoveTag(id)) => !set.tags.iter().any(|t| t.id == *id),
                (View::TagSet(set), Change::ActivateSet(name)) => {
                    set.enabled
                        && set.sets.iter().any(|(id, label)| {
                            Topic::TagSet(*id) == self.topic && label == name.trim()
                        })
                }
                (View::TagSet(set), Change::SetOptions(enabled, color)) => {
                    set.enabled == *enabled
                        && set
                            .color
                            .eq_ignore_ascii_case(color.trim_start_matches('#'))
                }
                _ => false,
            };
            ensure!(
                confirmed,
                "Change not confirmed. Refresh before submitting again."
            );
        }
        Ok((message, refreshed))
    }
}
