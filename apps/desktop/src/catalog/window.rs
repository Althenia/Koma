use super::*;
use anyhow::{Context, Result, ensure};
use koma_domain::BOOKS_PER_PAGE;
use koma_provider::SearchPage;

// A cursor belongs to the provider. A slice within that response belongs to Koma.
// Never append local offsets to a provider URL or manufacture an ExHentai cursor.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(super) struct Slice {
    pub(super) skip: usize,
    pub(super) backward: bool,
    pub(super) stride: Option<u32>,
}

#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub struct WindowPage {
    pub(super) start: Slice,
    // The same books must be excluded on refresh, even after a backward turn
    // or eviction of the preceding window from the history.
    pub(super) adjacent: Vec<String>,
    pub(super) previous: Option<(Option<String>, Slice)>,
    pub(super) next: Option<(Option<String>, Slice)>,
    pub(super) sources: Vec<String>,
}

impl Search {
    pub fn paged(&self) -> bool {
        matches!(
            self.feed,
            Feed::Newest | Feed::Favorites | Feed::Watched | Feed::Tagged(_)
        )
    }
}

impl Request {
    /// Build the whole result window before replacing the visible page. A failed
    /// second read must retry this same window, not publish a truncated first half.
    pub fn load_with(
        &self,
        now: u64,
        mut fetch: impl FnMut(Option<&str>) -> Result<SearchPage>,
    ) -> Result<Page> {
        let size = self.size;
        ensure!(BOOKS_PER_PAGE.contains(&size), "Invalid gallery page size.");
        let mut page = Page::default();
        page.window.start = self.slice;
        let mut seen: HashSet<_> = self.adjacent.iter().cloned().collect();
        if !self.search.paged() {
            let data = fetch(self.cursor.as_deref())?;
            page.paging = data.paging.clone();
            page.append(data, &mut seen, 0, usize::MAX);
        } else if self.site == Site::Nh {
            self.numbered(size as u64, &mut page, &mut seen, &mut fetch)?;
        } else {
            self.linked(size, &mut page, &mut seen, &mut fetch)?;
        }
        if self.search.sifts(self.site) {
            page.read = Some(page.rows.len());
            page.rows.retain(|g| {
                self.search
                    .keeps(g, page.facts.get(&g.url).copied().unwrap_or_default(), now)
            });
        }
        let visible: HashSet<_> = page.rows.iter().map(|g| &g.url).collect();
        page.facts.retain(|url, _| visible.contains(url));
        page.gallery_tags.retain(|url, _| visible.contains(url));
        Ok(page)
    }

    fn numbered(
        &self,
        size: u64,
        page: &mut Page,
        seen: &mut HashSet<String>,
        fetch: &mut impl FnMut(Option<&str>) -> Result<SearchPage>,
    ) -> Result<()> {
        let changed = "Results changed. Choose an available page or refresh.";
        let at = self.cursor.as_deref().unwrap_or("1").parse::<u32>()?;
        let start = u64::from(at.checked_sub(1).context(changed)?) * size;
        let mut stride = self.slice.stride.map(u64::from);
        let mut number = stride.map_or(1, |width| start / width + 1);
        let mut last_slot = start;
        let mut exact_range = true;
        loop {
            let cursor = number.to_string();
            let mut data =
                fetch((number != 1 || self.cursor.is_some()).then_some(cursor.as_str()))?;
            page.window.sources.push(cursor);
            let Some((source, pages)) = data.paging.numbered else {
                ensure!(start == 0 && number == 1, changed);
                page.append(data, seen, 0, usize::MAX);
                return Ok(());
            };
            if source == 1
                && pages == 1
                && start == 0
                && data.rows.is_empty()
                && data.slots.is_none()
            {
                page.append(data, seen, 0, usize::MAX);
                return Ok(());
            }
            let (per, slots) = data.slots.take().context(changed)?;
            let width = u64::from(per);
            ensure!(
                width > 0 && stride.is_none_or(|n| width == n) && number == u64::from(source),
                changed
            );
            stride = Some(width);
            page.window.start.stride = Some(per);
            let offset = (number - 1) * width;
            exact_range &= data.paging.position.is_some();
            let through = data.paging.position.map_or(offset + width, |(_, end)| end);
            let end = if number == u64::from(pages) {
                through
            } else {
                u64::from(pages) * width
            };
            let total = match data.count {
                Some(ResultCount::Exact(total)) => total.min(end),
                _ => end,
            };
            ensure!(start < total, changed);
            let last = u32::try_from(total.div_ceil(size)).context(changed)?;
            page.paging = Paging::counted(at, last);
            data.rows.retain(|g| {
                slots
                    .get(&g.url)
                    .is_some_and(|i| (start..start + size).contains(&(offset + u64::from(*i))))
            });
            last_slot = last_slot.max(through.min(total).min(start + size));
            page.append(data, seen, 0, usize::MAX);
            if offset + width >= (start + size).min(total) {
                break;
            }
            number += 1;
        }
        if exact_range && last_slot > start {
            page.paging.position = Some((start + 1, last_slot));
        }
        Ok(())
    }

    fn linked(
        &self,
        size: usize,
        page: &mut Page,
        seen: &mut HashSet<String>,
        fetch: &mut impl FnMut(Option<&str>) -> Result<SearchPage>,
    ) -> Result<()> {
        let backward = self.slice.backward;
        let mut skip = self.slice.skip;
        let mut cursor = self.cursor.clone();
        let mut visited = HashSet::new();
        // Bound work even on sparse or circular listings. Always leave the next
        // untouched provider link accessible when a window has to end early.
        for index in 0..8 {
            let here = cursor.take();
            let mut data = fetch(here.as_deref())?;
            if let Some(link) = &here {
                visited.insert(link.clone());
                page.window.sources.push(link.clone());
            }
            if index == 0 {
                page.paging = data.paging.clone();
            }
            let length = data.rows.len();
            if backward {
                data.rows.reverse();
            }
            if skip > 0 && skip < length {
                let prior = (
                    here.clone(),
                    Slice {
                        backward: !backward,
                        skip: length - skip,
                        stride: None,
                    },
                );
                if backward {
                    page.window.next = Some(prior);
                } else {
                    page.window.previous = Some(prior);
                }
            }
            let edge = if backward {
                page.paging.first = data.paging.first.take();
                page.paging.previous = data.paging.previous.take();
                &mut page.paging.previous
            } else {
                page.paging.last = data.paging.last.take();
                page.paging.next = data.paging.next.take();
                &mut page.paging.next
            };
            edge.take_if(|link| visited.contains(link.as_str()));
            cursor = edge.clone();
            let walked = page.append(data, seen, skip, size);
            if walked < length {
                let more = if backward {
                    &mut page.window.previous
                } else {
                    &mut page.window.next
                };
                *more = Some((
                    here,
                    Slice {
                        skip: walked,
                        ..self.slice
                    },
                ));
            }
            if index > 0 || skip > 0 || walked < length {
                page.paging.position = None;
            }

            if page.rows.len() >= size || cursor.is_none() || length == 0 || walked < length {
                break;
            }
            skip = 0;
        }
        if backward {
            page.rows.reverse();
        }
        Ok(())
    }
}

impl Page {
    // Return the position in the provider response, counting overlaps even
    // though only distinct books consume a place in the visible window.
    fn append(
        &mut self,
        data: SearchPage,
        seen: &mut HashSet<String>,
        skip: usize,
        limit: usize,
    ) -> usize {
        if self.rows.is_empty() {
            self.count = data.count;
            self.lists = data.lists;
            self.announcement = data.announcement;
        } else if self.count != data.count {
            self.count = None;
        }
        if let Some((lo, hi)) = data.added {
            let (min, max) = self.added.unwrap_or((lo, hi));
            self.added = Some((min.min(lo), max.max(hi)));
        }
        let mut walked = skip;
        for book in data.rows.into_iter().skip(skip) {
            if self.rows.len() == limit {
                break;
            }
            walked += 1;
            if seen.insert(identity(&book)) {
                self.rows.push(book);
            }
        }
        self.facts.extend(data.facts);
        self.gallery_tags
            .extend(data.gallery_tags.into_iter().map(|(url, entries)| {
                let tags = entries
                    .into_iter()
                    .map(|(id, entry)| match entry {
                        Some(entry) => GalleryTag {
                            id,
                            tag: Some(entry.tag),
                            slug: entry.slug,
                            aliases: entry.aliases,
                        },
                        None => GalleryTag {
                            id,
                            tag: None,
                            slug: String::new(),
                            aliases: vec![],
                        },
                    })
                    .collect();
                (url, tags)
            }));
        walked
    }
}
