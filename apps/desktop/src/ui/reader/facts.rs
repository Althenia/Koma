use crate::frame::grouped;
use koma_domain::Site;
use std::{fs, path::Path};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum BookTab {
    #[default]
    Pages,
    Overview,
    Comments,
    Versions,
    Rate,
    Download,
}

pub fn links(site: Site) -> &'static [BookTab] {
    use BookTab::*;
    match site {
        Site::Nh => &[Pages, Overview, Download, Comments, Versions],
        Site::Local => &[Pages, Overview, Rate],
        _ => &[Pages, Overview, Download, Comments, Versions, Rate],
    }
}

pub fn link_label(
    tab: BookTab,
    site: Site,
    comments: Option<u64>,
    tr: impl Fn(&'static str) -> &'static str,
) -> String {
    match (tab, comments) {
        (BookTab::Comments, Some(1)) => tr("1 comment").into(),
        (BookTab::Comments, Some(count)) => {
            tr("{n} comments").replace("{n}", &grouped(count as usize))
        }
        (BookTab::Comments, None) => tr("Comments").into(),
        (BookTab::Pages, _) => tr("Pages").into(),
        (BookTab::Overview, _) => tr("Overview").into(),
        (BookTab::Versions, _) => tr("Versions").into(),
        (BookTab::Rate, _) if site == Site::Local => tr("Your tags").into(),
        (BookTab::Rate, _) => tr("Rate and tag").into(),
        (BookTab::Download, _) => tr("Download").into(),
    }
}

pub fn read_label(
    on_device: bool,
    progress: Option<usize>,
    tr: impl Fn(&'static str) -> &'static str,
) -> String {
    match progress {
        Some(page) => tr("Read on from {n}").replace("{n}", &page.to_string()),
        None if on_device => tr("Read").into(),
        None => tr("Read online").into(),
    }
}

#[derive(Clone, Copy)]
pub struct Facts<'a> {
    pub site: Site,
    pub category: &'a str,
    pub pages: usize,
    pub rating: &'a str,
    pub ratings: Option<u64>,
    pub favorites: Option<u64>,
    pub added: &'a str,
    pub size: &'a str,
}

impl Facts<'_> {
    pub fn lines(self, tr: impl Fn(&'static str) -> &'static str) -> [String; 2] {
        let mut about = vec![];
        if !self.category.is_empty() {
            about.push(self.category.to_owned());
        }
        if self.pages > 0 {
            about.push(tr("{n} pages").replace("{n}", &grouped(self.pages)));
        }
        if self.site == Site::Nh {
            if let Some(count) = self.favorites {
                about.push(tr("{n} favorites").replace("{n}", &grouped(count as usize)));
            }
        } else if !self.rating.is_empty() {
            about.push(match self.ratings {
                Some(count) => tr("rated {r} by {n}")
                    .replace("{r}", self.rating)
                    .replace("{n}", &grouped(count as usize)),
                None => tr("rated {r}").replace("{r}", self.rating),
            });
        }
        let mut origin = self.site.name().to_owned();
        if !self.added.is_empty() {
            origin.push_str(", ");
            origin.push_str(&tr("added {date}").replace("{date}", self.added));
        }
        if !self.size.is_empty() {
            origin.push_str(", ");
            origin.push_str(self.size);
        }
        [about.join(", "), origin]
    }
}

pub fn disk_size(path: &Path) -> Option<u64> {
    let root = fs::metadata(path).ok()?;
    if !root.is_dir() {
        return Some(root.len());
    }
    let mut total = 0;
    let mut folders = vec![path.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).ok()? {
            let entry = entry.ok()?;
            let found = entry.metadata().ok()?;
            if found.is_dir() {
                folders.push(entry.path());
            } else if found.is_file() {
                total += found.len();
            }
        }
    }
    Some(total)
}

pub const TAG_SEARCHES: [(&str, bool); 2] =
    [("Search with it", false), ("Search without it", true)];

pub fn opens_menu(key: &str, shift: bool) -> bool {
    key == "menu" || key == "f10" && shift
}

pub fn page_span(at: usize, per: usize, total: usize) -> (usize, usize) {
    if total == 0 {
        return (0, 0);
    }
    let per = per.max(1);
    let start = (at.clamp(1, total) - 1) / per * per + 1;
    (start, (start + per - 1).min(total))
}

/// An opened book takes the whole view under the top bar, so its actions,
/// tabs and the download decision never share the height with other books.
pub fn height(viewport: f32) -> f32 {
    (viewport - crate::wall::LEAD).max(0.)
}

/// What one press of Download does.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DownloadStep {
    /// Already saved: show it in Downloads.
    Saved,
    /// Already queued: show its progress.
    Watch,
    /// Settings ask for a quality or group first: show the choices.
    Choose,
    /// Queue it with the saved choices and show its progress.
    Start,
}

pub fn download_step(saved: bool, queued: bool, asks: bool) -> DownloadStep {
    if saved {
        DownloadStep::Saved
    } else if queued {
        DownloadStep::Watch
    } else if asks {
        DownloadStep::Choose
    } else {
        DownloadStep::Start
    }
}
