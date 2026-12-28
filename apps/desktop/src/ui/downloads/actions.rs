use super::*;

impl Desk {
    pub(super) fn refresh_download_tags(&mut self, only: Option<&str>) {
        if !self.download_account_ready() || !self.can_modify_downloads() {
            return;
        }
        let mut seen = HashSet::new();
        let books = self
            .lib
            .transfers
            .iter()
            .map(|j| (&j.gallery.url, &j.gallery))
            .chain(
                self.lib
                    .transfer_options
                    .archives
                    .iter()
                    .map(|a| (&a.book.url, &a.source)),
            )
            .filter(|(id, g)| only.is_none_or(|u| u == *id) && seen.insert(g.url.clone()))
            .map(|(_, g)| g.clone())
            .collect::<Vec<_>>();
        let total = books.len();
        if total == 0 {
            return;
        }
        self.transfers.operation = Some(Operation::Tags);
        let tx = self.tx.clone();
        thread::spawn(move || {
            let records = net::refresh_downloads_with(books, net::metadata);
            let _ = tx.send_blocking(Event::Transfer(TransferEvent::Refresh(records, total)));
        });
    }
    pub(super) fn recover_saved_downloads(&mut self) {
        if !self.can_modify_downloads() {
            return;
        }
        self.transfers.operation = Some(Operation::Recover);
        let folder = self.downloads_dir();
        let tx = self.tx.clone();
        thread::spawn(move || {
            let result = net::recover_downloads(&folder).map_err(|e| e.to_string());
            let _ = tx.send_blocking(Event::Transfer(TransferEvent::Recovery(result)));
        });
    }
    pub(super) fn check_download_version(&mut self, g: Gallery) {
        if !self.download_account_ready() || !self.can_modify_downloads() {
            return;
        }
        self.transfers.operation = Some(Operation::Version);
        let tx = self.tx.clone();
        thread::spawn(move || {
            let result = net::download_update(&g).map_err(|e| e.to_string());
            let _ = tx.send_blocking(Event::Transfer(TransferEvent::Version(g.url, result)));
        });
    }
    pub(super) fn forget_tasks(&mut self, urls: &HashSet<String>, files: bool) {
        self.transfers
            .queue
            .act_many(&mut self.lib, urls.iter().map(String::as_str), Dismiss);
        let archives = self
            .lib
            .transfer_options
            .archives
            .iter()
            .filter(|a| urls.contains(&a.book.url))
            .map(|a| a.book.url.clone())
            .collect::<HashSet<_>>();
        self.lib
            .transfer_options
            .archives
            .retain(|a| !archives.contains(&a.book.url));
        if files {
            self.lib.entries.retain(|g| !archives.contains(&g.url));
            for list in [
                &mut self.lib.history,
                &mut self.lib.favorites,
                &mut self.lib.later,
            ] {
                list.retain(|id| !archives.contains(id));
            }
            self.lib.progress.retain(|id, _| !archives.contains(id));
        } else {
            self.lib.transfer_options.hidden_local.extend(
                self.lib
                    .entries
                    .iter()
                    .filter(|g| g.site == Site::Local && urls.contains(&g.url))
                    .map(|g| g.url.clone()),
            );
        }
        for selected in &mut self.transfers.selected {
            selected.retain(|id| !urls.contains(id));
        }
        self.transfers.menu = None;
    }
    pub(super) fn review_removal(&mut self, urls: &[String], files: bool) {
        if !self.can_modify_downloads() {
            return;
        }
        if self.transfers.writing {
            self.status = "Wait for recovery data to finish saving.".into();
            return;
        }
        let selected = urls.iter().collect::<HashSet<_>>();
        let mut records = vec![];
        for job in &self.lib.transfers {
            if job
                .plan
                .previous
                .as_ref()
                .is_some_and(|old| selected.contains(&old.url))
                && job.state != Cancelled
            {
                self.status = "This copy is still needed for an update.".into();
                return;
            }
            if !selected.contains(&job.gallery.url) {
                continue;
            }
            if job.state.pending() {
                self.status = "Cancel unfinished tasks before removing them.".into();
                return;
            }
            records.push(DownloadMetadata::Gallery(job.clone()));
        }
        for archive in &self.lib.transfer_options.archives {
            if selected.contains(&archive.book.url) {
                records.push(DownloadMetadata::Archive(archive.clone()));
            }
        }
        let local = if self.transfers.tab == DownloadTab::Local && !files {
            self.lib
                .entries
                .iter()
                .filter(|g| {
                    g.site == Site::Local
                        && selected.contains(&g.url)
                        && !self.lib.transfer_options.hidden_local.contains(&g.url)
                })
                .count()
        } else {
            0
        };
        if records.len() + local != selected.len() {
            self.status = "Selection changed. No downloads were removed.".into();
            return;
        }
        let folder = self.downloads_dir();
        let tx = self.tx.clone();
        if files {
            self.transfers.operation = Some(Operation::CheckFiles);
            thread::spawn(move || {
                let review = net::preview_deletion(&records, &folder).map_err(|e| e.to_string());
                let _ = tx.send_blocking(Event::Transfer(TransferEvent::Reviewed(review)));
            });
        } else {
            let urls = urls.to_vec();
            self.transfers.operation = Some(Operation::Remove);
            thread::spawn(move || {
                let jobs = records
                    .iter()
                    .filter_map(|r| match r {
                        DownloadMetadata::Gallery(job) => Some((&job.gallery.url, job)),
                        _ => None,
                    })
                    .collect::<HashMap<_, _>>();
                let results = urls
                    .into_iter()
                    .map(|url| {
                        let result = jobs.get(&url).map_or(Ok(()), |job| {
                            net::discard_download(job, &folder).map_err(|e| e.to_string())
                        });
                        (url, result)
                    })
                    .collect();
                let _ = tx.send_blocking(Event::Transfer(TransferEvent::Removed(results, false)));
            });
        }
    }
    fn remove_reviewed(&mut self, preview: net::DeletionPreview) {
        let urls = preview.urls().collect::<HashSet<_>>();
        let folder = self.downloads_dir();
        let eligible = self
            .lib
            .transfers
            .iter()
            .filter(|j| {
                urls.contains(j.gallery.url.as_str()) && j.state == Completed && j.folder == folder
            })
            .count()
            + self
                .lib
                .transfer_options
                .archives
                .iter()
                .filter(|a| urls.contains(a.book.url.as_str()))
                .count();
        if self.transfers.writing
            || eligible != urls.len()
            || self.lib.transfers.iter().any(|j| {
                j.plan
                    .previous
                    .as_ref()
                    .is_some_and(|old| urls.contains(old.url.as_str()))
                    && j.state != Cancelled
            })
        {
            self.status = "Downloads changed. Review the files again.".into();
            return;
        }
        self.transfers.operation = Some(Operation::Remove);
        let tx = self.tx.clone();
        thread::spawn(move || {
            let result = preview
                .delete()
                .into_iter()
                .map(|(url, result)| (url, result.map_err(|e| e.to_string())))
                .collect();
            let _ = tx.send_blocking(Event::Transfer(TransferEvent::Removed(result, true)));
        });
    }
    fn accept_download(&mut self) {
        if matches!(
            self.transfers.confirm,
            Some(Confirmation::Redo(..) | Confirmation::Upgrade(..))
        ) && !self.download_account_ready()
        {
            return;
        }
        if !self.can_modify_downloads() {
            return;
        }
        let Some(action) = self.transfers.confirm.take() else {
            return;
        };
        match action {
            Confirmation::Group(name) => {
                self.lib.remove_transfer_group(&name);
                self.transfers.group = None;
                self.save();
                self.persist_downloads();
            }
            Confirmation::Upgrade(url, new) => {
                if self.lib.queue_upgrade(&url, &new) {
                    self.pump_downloads();
                } else {
                    self.status = "Already queued or in use. No copies changed.".into();
                }
            }
            Confirmation::Redo(urls, repair) => {
                let count = self
                    .lib
                    .redownload_many(urls.iter().map(String::as_str), repair);
                self.transfers.notice = format!(
                    "Queued {count} of {} downloads. Existing copies stay available.",
                    urls.len()
                );
                self.pump_downloads();
            }
            Confirmation::Remove(urls) => self.review_removal(&urls, false),
            Confirmation::Delete(preview) => self.remove_reviewed(preview),
            Confirmation::Cancel(urls) => self.apply_transfer(&urls, Cancel),
        }
    }
    pub(super) fn confirm_download(&self, confirmation: &Confirmation, cx: &Context<Self>) -> Div {
        let (message, action, danger) = match confirmation {
            Confirmation::Group(name) => (
                format!("Remove group “{name}”? Books become ungrouped. No files are deleted."),
                "Remove group",
                false,
            ),
            Confirmation::Redo(ids, Some(n)) => (
                format!(
                    "Fetch page {n} again for {} book? All other pages come from your ZIP.",
                    ids.len()
                ),
                "Replace page",
                false,
            ),
            Confirmation::Redo(ids, None) => (
                format!(
                    "Download {} galleries again? Keep the last complete ZIP as a previous copy.",
                    ids.len()
                ),
                "Download again",
                false,
            ),
            Confirmation::Upgrade(_, new) => (
                format!(
                    "Update to “{}” ({} pages)? Keep the old ZIP and move your reading position and shelves after verification.",
                    new.title, new.pages
                ),
                "Update gallery",
                false,
            ),
            Confirmation::Remove(ids) => (
                format!(
                    "Remove {} tasks? Incomplete pages will be discarded. Finished files and library entries stay.",
                    ids.len()
                ),
                "Remove tasks only",
                false,
            ),
            Confirmation::Cancel(ids) => (
                format!(
                    "Cancel {} downloads and discard their incomplete pages? Finished ZIPs stay.",
                    ids.len()
                ),
                "Cancel downloads",
                true,
            ),
            Confirmation::Delete(preview) => (
                format!(
                    "Permanently delete {} selected files, their Koma metadata and tasks? Only the listed files are included. Online library entries stay.",
                    preview.paths().len()
                ),
                "Delete files permanently",
                true,
            ),
        };
        let mut review = div().flex().flex_col().gap_2();
        let targets = match confirmation {
            Confirmation::Delete(preview) => preview.paths().len(),
            Confirmation::Remove(ids) | Confirmation::Cancel(ids) | Confirmation::Redo(ids, _) => {
                ids.len()
            }
            _ => 0,
        };
        if targets > 0 {
            let pages = targets.div_ceil(GROUP_PAGE);
            let current = self.transfers.review_page.min(pages.saturating_sub(1));
            let offset = current * GROUP_PAGE;
            if let Confirmation::Delete(preview) = confirmation {
                review = review.children(
                    preview
                        .paths()
                        .skip(offset)
                        .take(GROUP_PAGE)
                        .map(|path| meta(path.display().to_string(), self.theme())),
                );
            } else if let Confirmation::Remove(ids)
            | Confirmation::Cancel(ids)
            | Confirmation::Redo(ids, _) = confirmation
            {
                let shown = ids
                    .iter()
                    .skip(offset)
                    .take(GROUP_PAGE)
                    .collect::<HashSet<_>>();
                let titles = self
                    .lib
                    .entries
                    .iter()
                    .chain(self.lib.transfers.iter().map(|j| &j.gallery))
                    .chain(self.lib.transfer_options.archives.iter().map(|a| &a.book))
                    .filter(|g| shown.contains(&g.url))
                    .map(|g| (&g.url, &g.title))
                    .collect::<HashMap<_, _>>();
                review = review.children(
                    ids.iter()
                        .skip(offset)
                        .take(GROUP_PAGE)
                        .map(|id| meta(titles.get(id).copied().unwrap_or(id), self.theme())),
                );
            }
            if pages > 1 {
                let mut buttons = row().flex_wrap().child(meta(
                    format!("Review · {} of {pages}", current + 1),
                    self.theme(),
                ));
                for (step, label) in [(-1, "Previous"), (1, "Next")] {
                    if let Some(next) = current.checked_add_signed(step).filter(|p| *p < pages) {
                        buttons = buttons.child(self.button(
                            cx,
                            format!("files-{step}"),
                            ButtonKind::Secondary,
                            label,
                            move |s, _, _| {
                                s.transfers.review_page = next;
                                s.transfers.scroll.scroll_to_top_of_item(0);
                            },
                        ));
                    }
                }
                review = review.child(buttons);
            }
        }
        div()
            .flex()
            .flex_col()
            .p_3()
            .gap_2()
            .bg(rgb(self.theme().surface_1))
            .child(message)
            .child(review)
            .child(
                row()
                    .flex_wrap()
                    .child(self.button(
                        cx,
                        "stop-confirm",
                        ButtonKind::Secondary,
                        "Go back",
                        |s, _, _| s.transfers.confirm = None,
                    ))
                    .child(self.button(
                        cx,
                        "accept-confirm",
                        if danger {
                            ButtonKind::Danger
                        } else {
                            ButtonKind::Primary
                        },
                        action,
                        |s, _, _| s.accept_download(),
                    )),
            )
    }
    pub(super) fn move_selection(&mut self, destination: &str) {
        if !self.can_modify_downloads() {
            return;
        }
        let selected = self
            .transfers
            .selection()
            .iter()
            .cloned()
            .collect::<Vec<_>>();
        if self.lib.move_downloads(&selected, destination) {
            self.transfers.selection_mut().clear();
            self.save();
            self.persist_downloads();
        } else {
            self.status = "Selection changed. Select the rows to move again.".into();
        }
    }
    pub(super) fn edit_download_group(
        &mut self,
        old: Option<&str>,
        w: &Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_modify_downloads() {
            return;
        }
        let name = self.transfers.name.read(cx).content.trim().to_owned();
        let changed = match old {
            Some(from) => self.lib.rename_transfer_group(from, &name),
            None => self.lib.add_transfer_group(&name),
        };
        if changed {
            self.transfers.group_page = self
                .lib
                .transfer_options
                .groups
                .iter()
                .position(|g| g == &name)
                .unwrap_or_default()
                / GROUP_PAGE;
            self.transfers.choose_group(Some(name));
            self.transfers
                .name
                .update(cx, |field, cx| field.set("", w, cx));
            self.save();
            self.persist_downloads();
        } else {
            self.status = "Choose a unique group name of 1–48 characters.".into();
        }
    }
}
