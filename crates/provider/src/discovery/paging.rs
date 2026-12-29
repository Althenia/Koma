use super::*;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Paging {
    pub first: Option<String>,
    pub previous: Option<String>,
    pub next: Option<String>,
    pub last: Option<String>,
    pub numbered: Option<(u32, u32)>,
    pub position: Option<(u64, u64)>,
    pub by_date: bool,
}

const FIRST: &str = "first";

impl Paging {
    pub fn at_page(&self, page: u32) -> Option<String> {
        let (_, pages) = self.numbered?;
        (1..=pages).contains(&page).then(|| page.to_string())
    }

    pub fn at_date(&self, date: &str) -> Option<String> {
        let near = self.next.as_ref().or(self.previous.as_ref())?;
        (self.by_date && valid_seek(date)).then(|| format!("{near}&seek={date}"))
    }

    pub fn counted(page: u32, pages: u32) -> Self {
        Self {
            first: (page > 1).then(|| "1".to_owned()),
            previous: (page > 1).then(|| (page - 1).to_string()),
            next: (page < pages).then(|| (page + 1).to_string()),
            last: (page < pages).then(|| pages.to_string()),
            numbered: Some((page, pages)),
            ..Self::default()
        }
    }

    pub(super) fn linked(site: Site, doc: &Html) -> Self {
        let link = |selector: &str| {
            doc.select(&css(selector))
                .find_map(|a| gallery::same_site(site, a.attr("href")?).ok())
        };
        let cursor = |id: &str, name: &str| {
            link(id)?
                .query_pairs()
                .find(|(key, value)| key == name && valid_gallery(value))
                .map(|(_, value)| format!("{name}={value}"))
        };
        let previous = cursor("#uprev, #dprev", "prev");
        let next = cursor("#unext, #dnext", "next");
        Self {
            first: link("#ufirst, #dfirst").map(|_| FIRST.to_owned()),
            last: cursor("#ulast, #dlast", "prev"),
            by_date: previous.is_some() || next.is_some(),
            previous,
            next,
            ..Self::default()
        }
    }

    pub(super) fn ranked(doc: &Html, board: u8, page: u32) -> Self {
        let links = css(".ptt a[href]");
        let listed = doc.select(&links).filter_map(|a| {
            let link = gallery::on_host(transport::FORUM_HOST, a.attr("href")?).ok()?;
            let value = |name: &str| {
                link.query_pairs()
                    .find_map(|(key, value)| (key == name).then(|| value.parse::<u32>()))
            };
            let here = link.path() == "/toplist.php" && value("tl")?.ok()? == u32::from(board);
            let number = value("p").unwrap_or(Ok(0)).ok()?.checked_add(1)?;
            here.then_some(number)
        });
        Self::counted(page, listed.max().unwrap_or(page).max(page))
    }
}

pub(super) fn page_number(cursor: Option<&str>) -> Result<u32> {
    cursor
        .unwrap_or("1")
        .parse()
        .ok()
        .filter(|page| *page > 0)
        .context("Invalid page number")
}

pub(super) fn at_start(cursor: Option<&str>) -> bool {
    cursor.is_none_or(|cursor| cursor == FIRST)
}

pub(super) fn forum_cursor(feed: Feed, cursor: Option<&str>) -> Result<Vec<(&str, &str)>> {
    let Some(cursor) = cursor.filter(|cursor| *cursor != FIRST) else {
        return Ok(Vec::new());
    };
    ensure!(
        matches!(feed, Feed::Newest | Feed::Watched | Feed::Favorites),
        "No more pages"
    );
    let mut terms: Vec<(&str, &str)> = Vec::new();
    for term in cursor.split('&') {
        let (name, value) = term.split_once('=').context("Invalid page cursor")?;
        match name {
            "next" | "prev" if terms.is_empty() => {
                ensure!(valid_gallery(value), "Invalid page cursor");
            }
            "seek" if terms.iter().all(|(name, _)| *name != "seek") => ensure!(
                valid_seek(value),
                "Choose a valid date no later than today (YYYY-MM-DD)."
            ),
            _ => bail!("Invalid page cursor"),
        }
        terms.push((name, value));
    }
    Ok(terms)
}

pub(super) fn valid_gallery(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .split('-')
            .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
}
