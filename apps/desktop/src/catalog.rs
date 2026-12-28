use koma_domain::{Advanced, Gallery, Query, ResultCount, Site, Tag, interleave_results};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SourceState {
    Loading,
    Ready(usize),
    SignIn,
    Failed(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub site: Site,
    pub cursor: Option<String>,
    serial: u64,
    pub page: Option<Box<PageInfo>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GalleryTag {
    pub id: u64,
    pub tag: Option<Tag>,
    pub aliases: Vec<String>,
    pub slug: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PageInfo {
    pub numbered: Option<(u32, u32)>,
    pub range: Option<(u64, u64)>,
    pub ranks: Vec<u32>,
    pub rank: Option<u32>,
    pub by_date: bool,
    pub date: Option<String>,
    pub announcement: Option<String>,
    pub gallery_tags: std::collections::HashMap<String, Vec<GalleryTag>>,
}

struct Source {
    pending: Request,
    state: SourceState,
    next: Option<String>,
    pages: Vec<Gallery>,
    used: std::collections::HashSet<String>,
    ranges: Vec<std::ops::Range<usize>>,
    count: Option<ResultCount>,
    info: Vec<PageInfo>,
    by_url: std::collections::HashMap<String, usize>,
    jumping: bool,
    back: Option<(u64, Box<Source>)>,
}

impl Source {
    fn new(pending: Request) -> Self {
        Self {
            pending,
            state: SourceState::Loading,
            next: None,
            pages: vec![],
            used: Default::default(),
            ranges: vec![],
            count: None,
            info: vec![],
            by_url: Default::default(),
            jumping: false,
            back: None,
        }
    }
}

#[derive(Default)]
pub struct Catalog {
    query: Query,
    serial: u64,
    sources: Vec<Source>,
    items: Vec<Gallery>,
    arrival: Option<u64>,
}

pub type Results = Result<(Vec<Gallery>, Option<String>), String>;

impl Catalog {
    pub fn suspend(&mut self) -> Option<Self> {
        if self.sources.is_empty() {
            return None;
        }
        let serial = self.serial;
        Some(std::mem::replace(
            self,
            Self {
                serial,
                ..Default::default()
            },
        ))
    }
    pub fn resume(&mut self, mut saved: Self) -> Vec<Request> {
        saved.serial = self.serial.max(saved.serial);
        *self = saved;
        let mut pending = Vec::new();
        for source in &mut self.sources {
            if source.state == SourceState::Loading {
                self.serial += 1;
                source.pending.serial = self.serial;
                pending.push(source.pending.clone());
            }
        }
        pending
    }
    pub fn reset(&mut self) {
        self.arrival = None;
        self.sources.clear();
        self.items.clear();
    }

    pub fn select_category(
        &mut self,
        applied: &mut Advanced,
        draft: &mut Advanced,
        bit: Option<u16>,
    ) -> bool {
        let before = applied.excluded;
        match bit {
            Some(bit) => applied.toggle_category(bit),
            None => applied.excluded = 0,
        }
        draft.excluded = applied.excluded;
        if before == applied.excluded {
            return false;
        }
        self.reset();
        true
    }

    pub fn edit(&mut self, query: &Query) {
        if *query != self.query {
            self.reset();
            self.query = query.clone();
        }
    }

    pub fn begin(&mut self, query: &Query) -> Vec<Request> {
        self.reset();
        self.query = query.clone();
        let mut jobs = Vec::new();
        for site in Site::ALL
            .into_iter()
            .filter(|s| query.source.is_none_or(|only| only == *s))
        {
            self.serial += 1;
            let pending = Request {
                site,
                cursor: None,
                serial: self.serial,
                page: None,
            };
            jobs.push(pending.clone());
            self.sources.push(Source::new(pending));
        }
        jobs
    }

    fn source(&self, site: Site) -> Option<&Source> {
        self.sources.iter().find(|s| s.pending.site == site)
    }
    pub fn page(&self, site: Site) -> Option<&PageInfo> {
        self.source(site)?.info.last()
    }
    pub fn page_for(&self, g: &Gallery) -> Option<&PageInfo> {
        let s = self.source(g.site)?;
        s.info.get(*s.by_url.get(&g.url)?)
    }
    pub fn jump(&mut self, site: Site, input: &str) -> Result<Request, String> {
        let p = self.page(site).ok_or("Refresh before jumping.")?;
        let input = input.trim();
        let cursor = if p.by_date {
            if input.len() != 10
                || !input.bytes().enumerate().all(|(n, b)| {
                    if matches!(n, 4 | 7) {
                        b == b'-'
                    } else {
                        b.is_ascii_digit()
                    }
                })
            {
                return Err("Enter a date as YYYY-MM-DD.".into());
            }
            format!("seek:{input}")
        } else {
            let number = input.parse::<u32>().map_err(|_| "Enter a page number.")?;
            if let Some((_, pages)) = p.numbered {
                if !(1..=pages).contains(&number) {
                    return Err(format!("Enter a page from 1 to {pages}."));
                }
                number.to_string()
            } else if number > 0 && p.ranks.contains(&number) {
                (number - 1).to_string()
            } else {
                return Err("Choose a linked page on this board.".into());
            }
        };
        let source = self
            .sources
            .iter_mut()
            .find(|s| s.pending.site == site)
            .ok_or("No matching source.")?;
        if !matches!(source.state, SourceState::Ready(_)) {
            return Err("Wait for the source or finish recovery first.".into());
        }
        self.serial += 1;
        source.jumping = true;
        source.pending = Request {
            site,
            cursor: Some(cursor),
            serial: self.serial,
            page: None,
        };
        source.state = SourceState::Loading;
        Ok(source.pending.clone())
    }
    pub fn jumping(&self, site: Site) -> bool {
        self.source(site).is_some_and(|s| s.jumping)
    }
    pub fn cancel_jump(&mut self, site: Site) -> bool {
        let Some(s) = self
            .sources
            .iter_mut()
            .find(|s| s.pending.site == site && s.jumping)
        else {
            return false;
        };
        s.jumping = false;
        s.state = SourceState::Ready(s.pages.len());
        true
    }
    pub fn take_arrival(&mut self) -> Option<u64> {
        self.arrival.take()
    }
    pub fn return_key(&self, site: Site) -> Option<u64> {
        Some(self.source(site)?.back.as_ref()?.0)
    }
    pub fn back(&mut self, site: Site) -> Option<u64> {
        let s = self.sources.iter_mut().find(|s| s.pending.site == site)?;
        let (key, old) = s.back.take()?;
        *s = *old;
        self.arrival = None;
        self.rebuild();
        Some(key)
    }
    pub fn state(&self, site: Site) -> Option<&SourceState> {
        self.sources
            .iter()
            .find(|s| s.pending.site == site)
            .map(|s| &s.state)
    }

    pub fn items(&self) -> &[Gallery] {
        &self.items
    }

    pub fn no_hits(&self) -> bool {
        !self.sources.is_empty()
            && self
                .sources
                .iter()
                .all(|s| s.state == SourceState::Ready(0) && s.next.is_none())
    }

    pub fn has_more(&self, site: Site) -> bool {
        self.sources.iter().any(|s| {
            s.pending.site == site && s.next.is_some() && matches!(s.state, SourceState::Ready(_))
        })
    }

    pub fn more(&mut self, site: Site) -> Option<Request> {
        self.issue(site, false)
    }
    pub fn retry(&mut self, site: Site) -> Option<Request> {
        self.issue(site, true)
    }

    fn issue(&mut self, site: Site, retry: bool) -> Option<Request> {
        let s = self.sources.iter_mut().find(|s| s.pending.site == site)?;
        match (&s.state, retry) {
            (SourceState::Ready(_), false) if s.next.is_some() => s.pending.cursor = s.next.take(),
            (SourceState::Failed(_) | SourceState::SignIn, true) => {}
            _ => return None,
        }
        self.serial += 1;
        s.pending.serial = self.serial;
        s.state = SourceState::Loading;
        Some(s.pending.clone())
    }

    pub fn ranges(&self, site: Site) -> impl Iterator<Item = (std::ops::Range<usize>, &[Gallery])> {
        self.sources
            .iter()
            .filter(move |s| s.pending.site == site)
            .flat_map(|s| {
                s.ranges
                    .iter()
                    .map(move |r| (r.clone(), &s.pages[r.clone()]))
            })
    }
    pub fn count(&self, site: Site) -> Option<ResultCount> {
        self.sources.iter().find(|s| s.pending.site == site)?.count
    }

    pub fn finish(&mut self, job: Request, result: Results) -> bool {
        self.finish_counted(job, result, None)
    }
    pub fn finish_counted(
        &mut self,
        mut job: Request,
        result: Results,
        count: Option<ResultCount>,
    ) -> bool {
        let info = job.page.take();
        let Some(s) = self
            .sources
            .iter_mut()
            .find(|s| s.pending == job && s.state == SourceState::Loading)
        else {
            return false;
        };
        match result {
            Ok((rows, next)) => {
                if s.jumping {
                    let continuation = rows.is_empty()
                        && next
                            .as_ref()
                            .is_some_and(|n| !n.is_empty() && Some(n) != job.cursor.as_ref());
                    if info.is_none() || (!continuation && !rows.iter().any(|g| g.site == job.site))
                    {
                        s.state = SourceState::Failed(
                            "No usable galleries at that position. Try another destination.".into(),
                        );
                        return true;
                    }
                    s.jumping = false;
                    s.state = SourceState::Ready(s.pages.len());
                    s.back = None;
                    let old = std::mem::replace(s, Source::new(job.clone()));
                    s.back = Some((job.serial, Box::new(old)));
                    self.arrival = Some(job.serial);
                }
                if let Some(cursor) = job.cursor {
                    s.used.insert(cursor);
                }
                s.count = count.or(s.count);
                let mut seen: std::collections::HashSet<String> =
                    s.pages.iter().map(identity).collect();
                let start = s.pages.len();
                s.pages.extend(
                    rows.into_iter()
                        .filter(|g| g.site == job.site && seen.insert(identity(g))),
                );
                if let Some(page) = info {
                    for g in &s.pages[start..] {
                        s.by_url.insert(g.url.clone(), s.info.len());
                    }
                    s.info.push(*page);
                }
                if start < s.pages.len() {
                    s.ranges.push(start..s.pages.len());
                }
                s.next = next.filter(|c| !c.is_empty() && !s.used.contains(c));
                s.state = SourceState::Ready(s.pages.len());
                self.rebuild();
            }
            Err(error) => {
                let lower = error.to_lowercase();
                s.state = if lower
                    .starts_with(&format!("sign in to {}", job.site.name().to_lowercase()))
                    || [
                        "sign-in required",
                        "sign in required",
                        "session expired",
                        "signed out",
                        "http 401",
                    ]
                    .iter()
                    .any(|m| lower.contains(m))
                {
                    SourceState::SignIn
                } else {
                    SourceState::Failed(error)
                };
            }
        }
        true
    }
    fn rebuild(&mut self) {
        let mut pages: Vec<_> = self
            .sources
            .iter_mut()
            .map(|s| (s.pending.site, std::mem::take(&mut s.pages)))
            .collect();
        self.items = interleave_results(&pages);
        for (s, (_, rows)) in self.sources.iter_mut().zip(pages.drain(..)) {
            s.pages = rows;
        }
    }
}

fn identity(g: &Gallery) -> String {
    g.url
        .strip_prefix(&format!("https://{}/g/", g.site.host()))
        .and_then(|p| p.split('/').next()?.parse::<u64>().ok())
        .map_or_else(|| g.url.clone(), |n| n.to_string())
}

pub fn jump_index(input: &str, len: usize) -> Result<usize, String> {
    input
        .trim()
        .parse::<usize>()
        .ok()
        .filter(|n| (1..=len).contains(n))
        .map(|n| n - 1)
        .ok_or_else(|| format!("Enter an index from 1 to {len}."))
}

fn common_tag(tag: &Tag) -> bool {
    matches!(
        (tag.kind.as_str(), tag.name.as_str()),
        (
            "tag",
            "full color" | "story arc" | "webtoon" | "rough translation" | "multi-work series"
        ) | ("language", "english" | "japanese" | "chinese" | "spanish")
    )
}

pub fn ranked_hints(
    query: &Query,
    hits: &[(Site, Tag)],
    vocabulary: &[Tag],
    translated: &[(Tag, u8)],
    chinese_first: bool,
) -> Vec<(Option<Site>, Tag)> {
    ranked_hints_inner(query, hits, vocabulary, translated, chinese_first, None, 8)
}

pub fn ranked_hints_scoped(
    query: &Query,
    hits: &[(Site, Tag)],
    vocabulary: &[Tag],
    translated: &[(Tag, u8)],
    chinese_first: bool,
    namespace_filter: Option<&str>,
) -> Vec<(Option<Site>, Tag)> {
    ranked_hints_inner(
        query,
        hits,
        vocabulary,
        translated,
        chinese_first,
        namespace_filter,
        12,
    )
}

fn ranked_hints_inner(
    query: &Query,
    hits: &[(Site, Tag)],
    vocabulary: &[Tag],
    translated: &[(Tag, u8)],
    chinese_first: bool,
    namespace_filter: Option<&str>,
    limit: usize,
) -> Vec<(Option<Site>, Tag)> {
    let raw = query
        .text
        .trim()
        .trim_start_matches(['+', '-'])
        .trim()
        .to_lowercase();
    let (typed_kind, needle) = raw.split_once(':').unwrap_or(("", &raw));
    let kind = if !typed_kind.is_empty() {
        typed_kind
    } else {
        namespace_filter.unwrap_or("")
    };
    let needle = needle.trim_matches(['"', '$', ' ']);
    if needle.is_empty() {
        return vec![];
    }
    let mut ranked = Vec::new();
    let mut add = |source: Option<Site>, t: &Tag, translation: Option<u8>| {
        if !t.public_tag()
            || (!kind.is_empty()
                && kind != t.kind
                && !(kind == "other" && t.kind == "tag")
                && !(kind == "tag" && t.kind == "other"))
            || query.chips.iter().any(|(c, _)| c == t)
        {
            return;
        }
        let common = common_tag(t);
        let score = if common {
            t.rank(needle)
        } else if t.name == needle {
            Some(0)
        } else if t.name.starts_with(needle) {
            Some(1)
        } else if t.name.contains(needle) {
            Some(2)
        } else {
            None
        };
        let Some(best) = score.into_iter().chain(translation).min() else {
            return;
        };
        let translated = translation == Some(best);
        let origin = if common { None } else { source };
        ranked.push((
            (
                best,
                best != 0 && translated != chinese_first,
                !common,
                t.name.clone(),
                t.kind.clone(),
                origin.map(Site::name),
            ),
            (origin, t.clone()),
        ));
    };
    for (site, tag) in hits {
        if query.source.is_none_or(|s| s == *site) && *site != Site::Local {
            add(Some(*site), tag, None);
        }
    }
    for tag in vocabulary {
        add(None, tag, None);
    }
    for (tag, score) in translated {
        add(Some(query.source.unwrap_or(Site::Eh)), tag, Some(*score));
    }
    ranked.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    let mut seen = std::collections::HashSet::new();
    ranked
        .into_iter()
        .map(|(_, hint)| hint)
        .filter(|hint| seen.insert(hint.clone()))
        .take(limit)
        .collect()
}
