use super::*;

pub const DOWNLOAD_PAGE_SIZE: usize = 24;

pub struct DownloadRow<'a> {
    pub book: &'a Gallery,
    pub job: Option<&'a TransferRecord>,
    pub group: &'a str,
    pub saved_only: bool,
}

pub struct DownloadPage<'a> {
    pub rows: Vec<DownloadRow<'a>>,
    pub total: usize,
    pub number: usize,
    pub pages: usize,
    pub counts: HashMap<&'a str, usize>,
}

impl TransferRecord {
    pub fn can_choose_quality(&self) -> bool {
        matches!(self.gallery.site, Site::Eh | Site::Ex)
            && matches!(
                self.state,
                TransferState::Queued
                    | TransferState::Paused
                    | TransferState::Cancelled
                    | TransferState::Failed(_)
            )
            && self.done == 0
            && self.plan.previous.is_none()
            && !self.plan.redo
            && !self.recovering
    }
}

impl Library {
    pub fn download_page(
        &self,
        tab: DownloadTab,
        group: Option<&str>,
        matches: impl Fn(&Gallery) -> bool,
        number: usize,
        offline: impl Fn(&Gallery) -> bool,
    ) -> DownloadPage<'_> {
        self.download_listing(tab, group, matches, Some(number), offline)
    }
    pub fn matching_downloads(
        &self,
        tab: DownloadTab,
        group: Option<&str>,
        matches: impl Fn(&Gallery) -> bool,
    ) -> HashSet<String> {
        self.download_listing(tab, group, matches, None, |_| false)
            .rows
            .into_iter()
            .map(|r| r.book.url.clone())
            .collect()
    }
    fn download_listing(
        &self,
        tab: DownloadTab,
        group: Option<&str>,
        matches: impl Fn(&Gallery) -> bool,
        number: Option<usize>,
        offline: impl Fn(&Gallery) -> bool,
    ) -> DownloadPage<'_> {
        let options = &self.transfer_options;
        let mut items = Vec::new();
        let mut counts = HashMap::new();
        let mut grouped: HashMap<&str, Vec<DownloadRow<'_>>> = HashMap::new();
        let mut saved = Vec::new();
        match tab {
            DownloadTab::Galleries => {
                let mut tracked = HashSet::new();
                for j in &self.transfers {
                    tracked.insert(&j.gallery.url);
                    if group.is_none_or(|name| name == j.group) && matches(&j.gallery) {
                        grouped.entry(&j.group).or_default().push(DownloadRow {
                            book: &j.gallery,
                            job: Some(j),
                            group: &j.group,
                            saved_only: false,
                        });
                    }
                }
                if group.is_none() {
                    for g in &self.entries {
                        if g.site != Site::Local
                            && !tracked.contains(&g.url)
                            && offline(g)
                            && matches(g)
                        {
                            saved.push(DownloadRow {
                                book: g,
                                job: None,
                                group: "",
                                saved_only: true,
                            });
                        }
                    }
                }
            }
            DownloadTab::Archives => {
                for a in &options.archives {
                    if group.is_none_or(|name| name == a.group) && matches(&a.book) {
                        grouped.entry(&a.group).or_default().push(DownloadRow {
                            book: &a.book,
                            job: None,
                            group: &a.group,
                            saved_only: false,
                        });
                    }
                }
            }
            DownloadTab::Local => {
                let archives = options
                    .archives
                    .iter()
                    .map(|a| &a.book.url)
                    .collect::<HashSet<_>>();
                let mut known = HashMap::new();
                for g in &self.entries {
                    if g.site == Site::Local
                        && !archives.contains(&g.url)
                        && !options.hidden_local.contains(&g.url)
                        && matches(g)
                    {
                        known.insert(&g.url, g);
                    }
                }
                for key in options
                    .local_order
                    .iter()
                    .chain(self.entries.iter().map(|g| &g.url))
                {
                    if let Some(g) = known.remove(key) {
                        items.push(DownloadRow {
                            book: g,
                            job: None,
                            group: "",
                            saved_only: false,
                        });
                    }
                }
            }
        }
        for name in std::iter::once("").chain(options.groups.iter().map(String::as_str)) {
            if let Some(mut members) = grouped.remove(name) {
                counts.insert(name, members.len());
                if number.is_some()
                    && options.collapsed_groups.contains(name)
                    && !options.groups.is_empty()
                {
                    members.truncate(1);
                }
                items.append(&mut members);
            }
        }
        for (_, mut unmatched) in grouped {
            items.append(&mut unmatched);
        }
        items.extend(saved);
        let total = items.len();
        let pages = total.div_ceil(DOWNLOAD_PAGE_SIZE);
        let limit = if number.is_some() {
            DOWNLOAD_PAGE_SIZE
        } else {
            total
        };
        let number = number.unwrap_or_default().min(pages.saturating_sub(1));
        let rows = items
            .into_iter()
            .skip(number * DOWNLOAD_PAGE_SIZE)
            .take(limit)
            .collect();
        DownloadPage {
            rows,
            total,
            number,
            pages,
            counts,
        }
    }
}
