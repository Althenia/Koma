use super::*;
use crate::ui::community::DetailsPane;

/// The details of a book while its provider tab is not shown: the chosen details tab,
/// its scroll, the earlier versions you came through and what was already read.
pub(in crate::ui) struct DetailMemo {
    url: String,
    scroll: ScrollHandle,
    preview: usize,
    pane: DetailsPane,
}

impl Desk {
    /// Put the open book's details aside. Reads still running for them stop, and their
    /// late answers find a newer generation.
    pub(in crate::ui) fn keep_detail(&mut self) -> DetailMemo {
        self.stop_book_reads();
        self.reader.refreshing = false;
        self.reader.confirm = None;
        let generation = self.community.pane.generation.wrapping_add(1);
        let mut pane = std::mem::take(&mut self.community.pane);
        pane.reading = None;
        pane.following = false;
        self.community.pane.generation = generation;
        DetailMemo {
            url: std::mem::take(&mut self.reader.detail),
            scroll: std::mem::replace(&mut self.reader.detail_scroll, ScrollHandle::new()),
            preview: self.reader.preview,
            pane,
        }
    }

    /// Show kept details again as they were, reading only what never arrived.
    pub(in crate::ui) fn bring_detail(
        &mut self,
        memo: DetailMemo,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.stop_book_reads();
        let generation = self.community.pane.generation.wrapping_add(1);
        self.community.pane = memo.pane;
        self.community.pane.generation = generation;
        self.reader.detail = memo.url;
        self.reader.detail_scroll = memo.scroll;
        self.reader.preview = memo.preview;
        self.reader.refreshing = false;
        self.reader.confirm = None;
        let Some(g) = self.active.clone().filter(|g| g.url == self.reader.detail) else {
            return;
        };
        self.check_account();
        self.community.select(&g.url, cx);
        if self.community.pane.data.is_none() && g.site != Site::Local {
            self.fetch_details(false, cx);
        }
        let tab = self.community.pane.tab;
        self.open_tab(tab, w, cx);
    }
}
