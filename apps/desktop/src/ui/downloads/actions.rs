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
        self.transfers.background.run(move || {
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
        self.transfers.background.run(move || {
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
        self.transfers.background.run(move || {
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
            self.transfers.background.run(move || {
                let review = net::preview_deletion(&records, &folder).map_err(|e| e.to_string());
                let _ = tx.send_blocking(Event::Transfer(TransferEvent::Reviewed(review)));
            });
        } else {
            let urls = urls.to_vec();
            self.transfers.operation = Some(Operation::Remove);
            self.transfers.background.run(move || {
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
        self.transfers.background.run(move || {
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
        let t = self.theme();
        let counted = |key: &'static str, n: usize| self.tr(key).replace("{n}", &n.to_string());
        let (message, action, danger) = match confirmation {
            Confirmation::Group(name) => (
                self.tr("Remove group “{name}”? Books become ungrouped. No files are deleted.")
                    .replace("{name}", name),
                "Remove group",
                false,
            ),
            Confirmation::Redo(ids, Some(page)) => (
                counted(
                    "Fetch page {page} again for {n} books? All other pages come from your ZIP.",
                    ids.len(),
                )
                .replace("{page}", &page.to_string()),
                "Replace page",
                false,
            ),
            Confirmation::Redo(ids, None) => (
                counted(
                    "Download {n} galleries again? The last complete ZIP stays as a previous copy.",
                    ids.len(),
                ),
                "Download again",
                false,
            ),
            Confirmation::Upgrade(_, new) => (
                self.tr("Update to “{title}” ({n} pages)? The old ZIP stays, and your reading position and shelves move after it is checked.")
                    .replace("{n}", &new.pages.to_string())
                    .replace("{title}", &new.title),
                "Update gallery",
                false,
            ),
            Confirmation::Remove(ids) => (
                counted(
                    "Remove {n} tasks? Incomplete pages are discarded. Finished files and library entries stay.",
                    ids.len(),
                ),
                "Remove tasks only",
                false,
            ),
            Confirmation::Cancel(ids) => (
                counted(
                    "Cancel {n} downloads and discard their incomplete pages? Finished ZIPs stay.",
                    ids.len(),
                ),
                "Cancel downloads",
                true,
            ),
            Confirmation::Delete(preview) => (
                counted(
                    "Permanently delete {n} files with their Koma records and tasks? Only the listed files are deleted. Online library entries stay.",
                    preview.paths().len(),
                ),
                "Delete files permanently",
                true,
            ),
        };
        let lines: Vec<String> = match confirmation {
            Confirmation::Delete(preview) => preview
                .paths()
                .map(|path| path.display().to_string())
                .collect(),
            Confirmation::Remove(ids) | Confirmation::Cancel(ids) | Confirmation::Redo(ids, _) => {
                let titles = self
                    .lib
                    .entries
                    .iter()
                    .chain(self.lib.transfers.iter().map(|j| &j.gallery))
                    .chain(self.lib.transfer_options.archives.iter().map(|a| &a.book))
                    .map(|g| (g.url.as_str(), g.title.as_str()))
                    .collect::<HashMap<_, _>>();
                ids.iter()
                    .map(|id| {
                        titles
                            .get(id.as_str())
                            .copied()
                            .unwrap_or(id.as_str())
                            .to_owned()
                    })
                    .collect()
            }
            _ => vec![],
        };
        let pages = lines.len().div_ceil(REVIEW_PAGE);
        let current = self.transfers.review_page.min(pages.saturating_sub(1));
        let mut review = column().w_full().gap(px(4.)).children(
            lines
                .into_iter()
                .skip(current * REVIEW_PAGE)
                .take(REVIEW_PAGE)
                .map(|line| meta(line, t).truncate()),
        );
        if pages > 1 {
            let mut turns = row().w_full().gap(px(18.)).child(
                meta(
                    self.tr("{n} of {total}")
                        .replace("{n}", &(current + 1).to_string())
                        .replace("{total}", &pages.to_string()),
                    t,
                )
                .flex_1()
                .min_w_0()
                .truncate(),
            );
            for (step, label) in [(-1, "Previous"), (1, "Next")] {
                if let Some(next) = current.checked_add_signed(step).filter(|p| *p < pages) {
                    turns = turns.child(self.button(
                        cx,
                        format!("review-{step}"),
                        ButtonKind::Quiet,
                        label,
                        move |s, _, _| s.transfers.review_page = next,
                    ));
                }
            }
            // Keep the confirmation and its action buttons still on the short last page.
            review = review
                .min_h(px(REVIEW_PAGE as f32 * 23. + 40.))
                .child(turns.mt_auto());
        }
        column()
            .gap(px(12.))
            .child(div().child(message))
            .child(review)
            .child(
                row()
                    .flex_wrap()
                    .gap(px(26.))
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
                    ))
                    .child(self.button(
                        cx,
                        "stop-confirm",
                        ButtonKind::Quiet,
                        "Go back",
                        |s, _, _| s.transfers.confirm = None,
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
    pub(super) fn edit_download_group(&mut self, w: &Window, cx: &mut Context<Self>) {
        if !self.can_modify_downloads() {
            return;
        }
        let Some(old) = self.transfers.naming.clone() else {
            return;
        };
        let name = self.transfers.name.read(cx).content.trim().to_owned();
        let changed = match &old {
            Some(from) => self.lib.rename_transfer_group(from, &name),
            None => self.lib.add_transfer_group(&name),
        };
        if changed {
            if old.is_some() && self.transfers.group == old {
                self.transfers.choose_group(Some(name));
            }
            self.transfers.naming = None;
            self.transfers.managing = None;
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
