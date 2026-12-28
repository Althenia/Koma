use super::*;
use net::usage::{INTERVALS, Report, Review, Section, next_notice};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Default)]
pub(super) struct Usage {
    pub(super) provider: Option<Task<()>>,
    pending: HashMap<Section, Arc<()>>,
    reports: HashMap<Section, Arc<Report>>,
    errors: HashMap<Section, String>,
    timer: Option<Task<()>>,
    review: Option<(Section, Review)>,
    sending: Option<Section>,
    avatars: HashMap<Section, Arc<Image>>,
}

impl Usage {
    pub(super) fn submitting(&self) -> bool {
        self.sending.is_some()
    }
    pub(super) fn cancel_review(&mut self) {
        self.review = None;
    }
}
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

const EVENT_NOTICE: &str = "Look in Settings → Sources for details.";

enum Operation {
    Read,
    Scheduled,
    Select(u32),
    Submit(Review),
}

impl Desk {
    pub(super) fn schedule_usage(&mut self, cx: &mut Context<Self>) {
        self.usage.timer = None;
        if !self.lib.show_dawn && !self.lib.show_encounters {
            return;
        }
        let Some(first) = next_notice(now(), self.lib.last_notice_check, self.lib.reminder_minutes)
        else {
            return;
        };
        let interval = u64::from(self.lib.reminder_minutes.unwrap_or_default()) * 60;
        let mut delay = Duration::from_secs(first);
        let executor = cx.background_executor().clone();
        self.usage.timer = Some(cx.spawn(async move |this, cx| {
            loop {
                executor.timer(delay).await;
                delay = Duration::from_secs(interval);
                if this
                    .update(cx, |s, cx| {
                        if !s.lock.locked() && !s.settings.changing_account() {
                            s.request_usage(Section::Events, Operation::Scheduled, cx);
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        }));
    }

    fn request_usage(&mut self, section: Section, operation: Operation, cx: &mut Context<Self>) {
        let write = matches!(operation, Operation::Submit(_) | Operation::Select(_));
        let scheduled = matches!(operation, Operation::Scheduled);
        if self.usage.pending.contains_key(&section)
            || self.usage.submitting()
            || self.lock.locked()
        {
            return;
        }
        if !scheduled {
            self.usage.cancel_review();
        }
        if write {
            self.usage.sending = Some(section);
            if section == Section::Quota {
                self.usage.pending.remove(&Section::Exchange);
                self.usage.reports.remove(&Section::Exchange);
                self.usage.errors.remove(&Section::Exchange);
            }
        }
        if section == Section::Events && self.lib.reminder_minutes.is_some() {
            self.lib.last_notice_check = now();
            self.save();
            if !scheduled {
                self.schedule_usage(cx);
            }
        }
        let token = Arc::new(());
        self.usage.pending.insert(section, token.clone());
        self.usage.errors.remove(&section);
        let previous = self.usage.reports.get(&section).cloned();
        let no_images = self.lib.no_images;
        let task = cx.background_spawn(async move {
            match operation {
                Operation::Submit(review) => review.confirm(),
                Operation::Select(id) => match previous.as_deref() {
                    Some(Report::Profiles(profiles)) => net::usage::select_profile(profiles, id),
                    _ => anyhow::bail!("Refresh profiles first."),
                },
                _ => net::usage::load(section, no_images),
            }
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |s, cx| {
                if !s
                    .usage
                    .pending
                    .get(&section)
                    .is_some_and(|t| Arc::ptr_eq(t, &token))
                {
                    return;
                }
                s.usage.pending.remove(&section);
                if let Some(avatar) = s.usage.avatars.remove(&section) {
                    ImageSource::Image(avatar).remove_asset(cx);
                }
                if write {
                    s.usage.sending = None;
                }
                match result {
                    Ok(mut report) => {
                        if let Report::Identity { avatar, .. } = &mut report
                            && let Some(bytes) = avatar.take()
                            && !s.lib.no_images
                            && !s.lock.locked()
                        {
                            s.usage.avatars.insert(
                                section,
                                Arc::new(Image::from_bytes(ImageFormat::Png, bytes)),
                            );
                        }
                        if let Report::Events(events) = &report
                            && !s.lock.locked()
                            && (!scheduled || s.lib.reminder_minutes.is_some())
                        {
                            let day = now() / 86400;
                            let previous = (s.lib.last_dawn, s.lib.last_encounter);
                            let (message, next) = events.reminders(
                                day,
                                (s.lib.show_dawn, s.lib.show_encounters),
                                previous,
                            );
                            if let Some(message) = message {
                                if scheduled {
                                    s.status = format!("{message}. {EVENT_NOTICE}");
                                }
                                (s.lib.last_dawn, s.lib.last_encounter) = next;
                                s.save();
                            }
                        }
                        if write && !s.lock.locked() {
                            s.status = if section == Section::Quota {
                                "E-Hentai confirmed zero image usage."
                            } else {
                                "Display profile verified."
                            }
                            .into();
                        }
                        if write && matches!(section, Section::Profile(_)) {
                            s.catalog.reset();
                            s.search_pool.clear();
                            s.suggestion_tags.clear();
                            s.shelves[1].reset();
                            s.community = community::Community::new(cx);
                            s.clear_images(cx);
                            s.invalidate();
                        }
                        s.usage.reports.insert(section, Arc::new(report));
                    }
                    Err(error) => {
                        s.usage.reports.remove(&section);
                        s.usage.errors.insert(section, error.to_string());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn usage_row(&self, section: Section, name: &str, cx: &Context<Self>) -> Div {
        let t = self.theme();
        let mut line = row().flex_wrap();
        if self.usage.pending.contains_key(&section) {
            return line.child(meta(format!("Loading {name}…"), t).text_color(rgb(t.attention)));
        }
        if self.usage.submitting() {
            return line.child(meta(format!("{name} · Waiting for the provider"), t));
        }
        let error = self.usage.errors.get(&section);
        let report = self.usage.reports.get(&section).map(Arc::as_ref);
        let label = if error.is_some() {
            "Retry"
        } else if report.is_some() {
            "Refresh"
        } else {
            "Check"
        };
        line = line.child(self.button(
            cx,
            format!("usage-{section:?}"),
            ButtonKind::Secondary,
            format!("{label} {name}"),
            move |s, _, c| s.request_usage(section, Operation::Read, c),
        ));
        if let Some(error) = error {
            return line.child(meta(error.clone(), t).text_color(rgb(t.danger)));
        }
        let Some(report) = report else { return line };
        match report {
            Report::Profiles(profiles) => {
                let mut profile_row = row().flex_wrap();
                for (id, name) in &profiles.names {
                    let id = *id;
                    let selected = id == profiles.active;
                    if selected {
                        profile_row = profile_row
                            .child(meta(format!("Current: {name}"), t).text_color(rgb(t.info)));
                    } else {
                        profile_row = profile_row.child(self.button(
                            cx,
                            format!("usage-profile-{section:?}-{id}"),
                            ButtonKind::Secondary,
                            format!("Use {name}"),
                            move |s, _, c| s.request_usage(section, Operation::Select(id), c),
                        ));
                    }
                }
                let mut details = vec![];
                if let Some(layout) = &profiles.layout {
                    details.push(format!("Display: {layout}"));
                }
                if let Some(prefer) = profiles.japanese {
                    details.push(
                        if prefer {
                            "Japanese titles preferred"
                        } else {
                            "Default titles"
                        }
                        .to_string(),
                    );
                }
                if let Some(size) = &profiles.thumbnail {
                    details.push(format!("Thumbnails: {size}"));
                }
                if let Some(n) = profiles.rows {
                    details.push(format!("Rows: {n}"));
                }
                let site = profiles.site;
                profile_row = profile_row.child(self.button(
                    cx,
                    format!("profile-settings-{section:?}"),
                    ButtonKind::Quiet,
                    format!("Create or edit on {}", site.name()),
                    move |s, _, c| {
                        s.provider_page(&format!("https://{}/uconfig.php", site.host()), c)
                    },
                ));
                let mut group = column()
                    .gap(px(8.))
                    .child(line)
                    .child(profile_row)
                    .children(self.review_control(section, report, cx));
                if !details.is_empty() {
                    group = group.child(meta(details.join(" · "), t));
                }
                group
            }
            Report::Identity { name, .. } => {
                if !self.lib.no_images
                    && let Some(avatar) = self.usage.avatars.get(&section)
                {
                    line = line.child(
                        img(avatar.clone())
                            .size(px(32.))
                            .object_fit(ObjectFit::Contain),
                    );
                }
                line.child(name.clone())
            }
            Report::Quota(quota) => {
                let left = quota.remaining();
                line = line.child(format!("{} of {} used", quota.used, quota.limit));
                if left == 0 {
                    line = line.child(meta("Quota exhausted", t).text_color(rgb(t.attention)));
                } else {
                    line = line.child(meta(format!("{left} remaining"), t));
                }
                if let Some(price) = quota.reset_gp {
                    column()
                        .gap(px(8.))
                        .child(line)
                        .child(
                            row()
                                .flex_wrap()
                                .child(meta(format!("Reset quote: {price} GP"), t))
                                .child(self.button(
                                    cx,
                                    "review-image-limit",
                                    ButtonKind::Secondary,
                                    "Review reset on E-Hentai",
                                    |s, _, c| s.provider_page("https://e-hentai.org/home.php", c),
                                )),
                        )
                        .children(self.review_control(section, report, cx))
                } else {
                    line.child(meta("No reset quote or permission available.", t))
                }
            }
            Report::Exchange(amounts) => line.child(format!(
                "GP: {} · Credits: {}",
                amounts.gp.as_deref().unwrap_or("unavailable"),
                amounts.credits.as_deref().unwrap_or("unavailable")
            )),
            Report::Hath(hath) => line.child(format!("{hath} Hath")),
            Report::Events(news) => {
                let mut summary = column().gap(px(8.)).child(line);
                if self.lib.show_dawn {
                    summary = summary.child(meta(
                        news.dawn.as_ref().map_or_else(
                            || "No Dawn announcement.".to_owned(),
                            |notice| format!("Dawn: {notice}"),
                        ),
                        t,
                    ));
                }
                if self.lib.show_encounters {
                    if let Some(url) = &news.encounter {
                        let url = url.clone();
                        summary = summary.child(
                            row()
                                .flex_wrap()
                                .child(meta("Encounter available", t))
                                .child(self.button(
                                    cx,
                                    "open-encounter",
                                    ButtonKind::Secondary,
                                    "Open HentaiVerse",
                                    move |s, _, c| s.provider_page(&url, c),
                                )),
                        );
                    } else {
                        summary = summary.child(meta("No HentaiVerse encounter.", t));
                    }
                }
                summary
            }
        }
    }

    fn review_control(
        &self,
        section: Section,
        report: &Report,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        report.review()?;
        let reset = section == Section::Quota;
        if let Some((target, armed)) = &self.usage.review
            && *target == section
        {
            return Some(
                column()
                    .gap_1()
                    .child(
                        meta(armed.description(), self.theme())
                            .text_color(rgb(self.theme().attention)),
                    )
                    .child(
                        row()
                            .flex_wrap()
                            .child(self.button(
                                cx,
                                format!("cancel-{section:?}"),
                                ButtonKind::Quiet,
                                "Cancel",
                                |s, _, _| s.usage.cancel_review(),
                            ))
                            .child(self.button(
                                cx,
                                format!("confirm-{section:?}"),
                                if reset {
                                    ButtonKind::Danger
                                } else {
                                    ButtonKind::Primary
                                },
                                if reset {
                                    "Confirm reset and cost"
                                } else {
                                    "Confirm creation"
                                },
                                move |s, _, c| {
                                    if let Some((target, review)) = s.usage.review.take()
                                        && target == section
                                    {
                                        s.request_usage(section, Operation::Submit(review), c);
                                    }
                                },
                            )),
                    )
                    .into_any_element(),
            );
        }
        Some(self.button(
            cx,
            format!("review-{section:?}"),
            ButtonKind::Secondary,
            if reset {
                "Review reset in Koma"
            } else {
                "Create Koma profile"
            },
            move |s, _, _| {
                if !s.usage.submitting()
                    && let Some(current) = s.usage.reports.get(&section).and_then(|r| r.review())
                {
                    s.usage.review = Some((section, current));
                }
            },
        ))
    }
    pub(super) fn usage_settings(&self, cx: &Context<Self>) -> AnyElement {
        let t = self.theme();
        let mut panel=column().gap(px(12.)).w_full().flex_shrink_0()
            .child(heading("Provider profiles",18.))
            .child(meta("Profile choices apply to this session, separately for E-Hentai and ExHentai. Switching sites keeps each site's choice. Provider pages may require a separate sign-in.",t));
        panel = panel
            .children(self.close_provider_control(cx))
            .child(self.usage_row(Section::Identity, "forum identity", cx));
        for site in Site::ALL {
            panel = panel.child(self.usage_row(
                Section::Profile(site),
                &format!("{} profile", site.name()),
                cx,
            ));
        }
        panel = panel
            .child(heading("E-Hentai usage and balances", 18.))
            .child(self.usage_row(Section::Quota, "image quota", cx))
            .child(self.usage_row(Section::Exchange, "GP and credits", cx))
            .child(self.usage_row(Section::Hath, "Hath balance", cx))
            .child(heading("E-Hentai reminders", 18.));
        let mut switches = row().flex_wrap();
        for (dawn, on, label) in [
            (true, self.lib.show_dawn, "Dawn"),
            (false, self.lib.show_encounters, "HentaiVerse encounters"),
        ] {
            switches = switches.child(self.button(
                cx,
                format!("notice-type-{dawn}"),
                if on {
                    ButtonKind::Selected
                } else {
                    ButtonKind::Secondary
                },
                format!("{} {label}", if on { "Hide" } else { "Show" }),
                move |s, _, cx| {
                    if dawn {
                        s.lib.show_dawn = !s.lib.show_dawn;
                    } else {
                        s.lib.show_encounters = !s.lib.show_encounters;
                    }
                    s.usage.pending.remove(&Section::Events);
                    s.usage.reports.remove(&Section::Events);
                    s.usage.errors.remove(&Section::Events);
                    if s.status.ends_with(EVENT_NOTICE) {
                        s.status.clear();
                    }
                    s.schedule_usage(cx);
                    s.save();
                },
            ));
        }
        panel = panel.child(switches);
        if self.lib.show_dawn || self.lib.show_encounters {
            let current = self.lib.reminder_minutes.filter(|n| INTERVALS.contains(n));
            let mut times = row().flex_wrap().child(meta(
                "Check while open. Missed checks run once on launch or unlock.",
                t,
            ));
            for interval in std::iter::once(None).chain(INTERVALS.map(Some)) {
                let label =
                    interval.map_or_else(|| "Manually".to_owned(), |n| format!("Every {n} min"));
                times = times.child(self.button(
                    cx,
                    format!("usage-interval-{interval:?}"),
                    if interval == current {
                        ButtonKind::Selected
                    } else {
                        ButtonKind::Secondary
                    },
                    label,
                    move |s, _, cx| {
                        if interval == s.lib.reminder_minutes {
                            return;
                        }
                        s.usage.pending.remove(&Section::Events);
                        s.lib.reminder_minutes = interval;
                        s.schedule_usage(cx);
                        s.save();
                    },
                ));
            }
            panel = panel
                .child(times)
                .child(self.usage_row(Section::Events, "events", cx));
        }
        panel.into_any_element()
    }
}
