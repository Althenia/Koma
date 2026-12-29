use super::*;

pub struct DownloadRow<'a> {
    pub book: &'a Gallery,
    pub job: Option<&'a TransferRecord>,
    pub group: &'a str,
    pub saved_only: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct KeptArchive {
    pub book: Gallery,
    pub offer: String,
    #[serde(default)]
    pub link: Option<String>,
    #[serde(default)]
    pub opened: bool,
    #[serde(default)]
    pub paid: bool,
    #[serde(default)]
    pub saved: Option<Gallery>,
    #[serde(default)]
    pub pages: Option<Gallery>,
}

pub fn saved_when(at: i64, now: i64) -> (bool, String, String) {
    let local = |seconds: i64| {
        let moment = time::OffsetDateTime::from_unix_timestamp(seconds)
            .unwrap_or(time::OffsetDateTime::UNIX_EPOCH);
        moment.to_offset(time::UtcOffset::local_offset_at(moment).unwrap_or(time::UtcOffset::UTC))
    };
    let (then, today) = (local(at), local(now));
    (
        then.date() == today.date(),
        format!("{:02}:{:02}", then.hour(), then.minute()),
        format!("{} {}", then.day(), then.month()),
    )
}

impl TransferRecord {
    pub fn can_choose_quality(&self) -> bool {
        self.gallery.site == Site::Ex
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
    pub fn place_in_line(&self, url: &str) -> Option<usize> {
        let mut waiting: Vec<&TransferRecord> = self
            .transfers
            .iter()
            .filter(|job| job.state == TransferState::Queued)
            .collect();
        waiting.sort_by_key(|job| !job.priority);
        waiting
            .iter()
            .position(|job| job.gallery.url == url)
            .map(|index| index + 1)
    }
    pub fn matching_downloads(
        &self,
        tab: DownloadTab,
        group: Option<&str>,
        matches: impl Fn(&Gallery) -> bool,
        offline: impl Fn(&Gallery) -> bool,
    ) -> HashSet<String> {
        self.download_list(tab, group, matches, offline)
            .into_iter()
            .map(|r| r.book.url.clone())
            .collect()
    }
    pub fn download_list(
        &self,
        tab: DownloadTab,
        group: Option<&str>,
        matches: impl Fn(&Gallery) -> bool,
        offline: impl Fn(&Gallery) -> bool,
    ) -> Vec<DownloadRow<'_>> {
        let options = &self.transfer_options;
        let mut items = Vec::new();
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
        let mut named: Vec<&str> = options.groups.iter().map(String::as_str).collect();
        if options.newest_group_first {
            named.reverse();
        }
        for name in std::iter::once("").chain(named) {
            if let Some(mut members) = grouped.remove(name) {
                items.append(&mut members);
            }
        }
        for (_, mut unmatched) in grouped {
            items.append(&mut unmatched);
        }
        items.extend(saved);
        items
    }
}
