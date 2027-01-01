use super::*;
use crate::ui::settings::actions;
use koma_desktop::{frame, options::neighbor};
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
    collected: Option<u64>,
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

fn identity(site: Site) -> Section {
    if site == Site::Nh {
        Section::Profile(Site::Nh)
    } else {
        Section::Identity
    }
}

const EVENT_NOTICE: &str = "Look in Settings → Sites and accounts for details.";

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
        let looking = next_notice(now(), self.lib.last_notice_check, self.lib.reminder_minutes);
        let Some(first) = looking.or(self.lib.show_dawn.then_some(0)) else {
            return;
        };
        let interval = looking.map_or(3600, |_| {
            u64::from(self.lib.reminder_minutes.unwrap_or_default()) * 60
        });
        let mut delay = Duration::from_secs(first);
        let executor = cx.background_executor().clone();
        self.usage.timer = Some(cx.spawn(async move |this, cx| {
            loop {
                executor.timer(delay).await;
                delay = Duration::from_secs(interval);
                if this
                    .update(cx, |s, cx| {
                        let due = s.lib.reminder_minutes.is_some()
                            || s.usage.collected != Some(now() / 86400);
                        if due && !s.lock.locked() && !s.settings.changing_account() {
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

    pub(super) fn load_account(&mut self, cx: &mut Context<Self>) {
        if self.settings.changing_account() {
            return;
        }
        for (site, section) in [
            (Site::Ex, Section::Identity),
            (Site::Ex, Section::Quota),
            (Site::Nh, Section::Profile(Site::Nh)),
        ] {
            if self.settings.signed_in(site)
                && !self.usage.reports.contains_key(&section)
                && !self.usage.errors.contains_key(&section)
            {
                self.request_usage(section, Operation::Read, cx);
            }
        }
    }

    pub(super) fn load_exhentai(&mut self, cx: &mut Context<Self>) {
        if self.settings.changing_account() || !self.settings.signed_in(Site::Ex) {
            return;
        }
        for section in [Section::Exchange, Section::Hath, Section::Profile(Site::Ex)] {
            if !self.usage.reports.contains_key(&section)
                && !self.usage.errors.contains_key(&section)
            {
                self.request_usage(section, Operation::Read, cx);
            }
        }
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
        if !scheduled && write {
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
                            && (!scheduled || s.lib.reminder_minutes.is_some() || s.lib.show_dawn)
                        {
                            let day = now() / 86400;
                            s.usage.collected = Some(day);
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
                        if write && let Section::Profile(site) = section {
                            s.clear_images(cx);
                            s.reload_site(site, cx);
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

    pub(super) fn usage_name(&self, site: Site) -> Option<String> {
        match self.usage.reports.get(&identity(site)).map(Arc::as_ref) {
            Some(Report::Identity { name, .. }) => Some(name.clone()),
            _ => None,
        }
    }

    pub(super) fn usage_avatar(&self, site: Site) -> Option<AnyElement> {
        let avatar = self.usage.avatars.get(&identity(site))?;
        (!self.lib.no_images).then(|| {
            img(avatar.clone())
                .size(px(32.))
                .object_fit(ObjectFit::Contain)
                .into_any_element()
        })
    }

    pub(super) fn usage_pictures(&self) -> Option<String> {
        match self.usage.reports.get(&Section::Quota).map(Arc::as_ref) {
            Some(Report::Quota(quota)) => Some(format!(
                "{} / {} {}",
                frame::grouped(quota.used as usize),
                frame::grouped(quota.limit as usize),
                self.tr("pictures used today")
            )),
            _ => None,
        }
    }

    fn look(&self, section: Section, cx: &Context<Self>) -> AnyElement {
        let slot = row()
            .min_w(px(92.))
            .min_h(px(44.))
            .flex_none()
            .justify_end();
        if self.usage.pending.contains_key(&section) || self.usage.submitting() {
            return slot
                .child(meta("Loading…", self.theme()).truncate())
                .into_any_element();
        }
        let label = if self.usage.errors.contains_key(&section) {
            "Retry"
        } else if self.usage.reports.contains_key(&section) {
            "Refresh"
        } else {
            "Check"
        };
        slot.child(self.button(
            cx,
            format!("usage-{section:?}"),
            ButtonKind::Secondary,
            label,
            move |s, _, c| s.request_usage(section, Operation::Read, c),
        ))
        .into_any_element()
    }

    fn report(&self, section: Section) -> Option<&Report> {
        self.usage.reports.get(&section).map(Arc::as_ref)
    }

    fn problem(&self, section: Section, otherwise: &'static str) -> String {
        self.usage
            .errors
            .get(&section)
            .cloned()
            .unwrap_or_else(|| self.tr(otherwise).to_owned())
    }

    fn page_link(
        &self,
        cx: &Context<Self>,
        id: &'static str,
        label: &'static str,
        address: String,
    ) -> AnyElement {
        self.button(cx, id, ButtonKind::Secondary, label, move |s, _, c| {
            s.provider_page(&address, c)
        })
    }

    fn quota_row(&self, cx: &Context<Self>) -> Div {
        let t = self.theme();
        let section = Section::Quota;
        let mut control = actions();
        let mut hint = self.problem(section, "");
        if let Some(Report::Quota(quota)) = self.report(section) {
            if let Some(price) = quota.reset_gp {
                hint = format!(
                    "{} {} GP",
                    self.tr("Going back to zero costs"),
                    frame::grouped(price as usize)
                );
            }
            control = control
                .child(div().w(px(126.)).min_w_0().child(meter(
                    quota.used as usize,
                    quota.limit as usize,
                    t,
                )))
                .child(
                    meta(
                        format!(
                            "{} / {}",
                            frame::grouped(quota.used as usize),
                            frame::grouped(quota.limit as usize)
                        ),
                        t,
                    )
                    .w(px(132.))
                    .text_right()
                    .truncate(),
                );
        }
        column()
            .child(setting_row(
                "Pictures loaded today",
                hint,
                control.child(self.look(section, cx)).into_any_element(),
                t,
            ))
            .children(
                self.report(section)
                    .and_then(|report| self.review_control(section, report, cx)),
            )
    }

    fn balance_row(&self, cx: &Context<Self>) -> AnyElement {
        let t = self.theme();
        let mut control = actions();
        if let Some(Report::Exchange(amounts)) = self.report(Section::Exchange) {
            for (amount, unit) in [(&amounts.gp, "GP"), (&amounts.credits, "Credits")] {
                if let Some(amount) = amount {
                    control = control.child(meta(format!("{amount} {unit}"), t));
                }
            }
        }
        if let Some(Report::Hath(hath)) = self.report(Section::Hath) {
            control = control.child(meta(format!("{hath} Hath"), t));
        }
        let hint = self
            .usage
            .errors
            .get(&Section::Exchange)
            .or_else(|| self.usage.errors.get(&Section::Hath))
            .cloned()
            .unwrap_or_default();
        let both = self.button(
            cx,
            "usage-balance",
            ButtonKind::Secondary,
            "Check",
            |s, _, c| {
                s.request_usage(Section::Exchange, Operation::Read, c);
                s.request_usage(Section::Hath, Operation::Read, c);
            },
        );
        setting_row("Balance", hint, control.child(both).into_any_element(), t)
    }

    fn profile_row(&self, cx: &Context<Self>) -> Div {
        let t = self.theme();
        let section = Section::Profile(Site::Ex);
        let mut control = actions();
        if let Some(Report::Profiles(profiles)) = self.report(section) {
            let ids: Vec<u32> = profiles.names.iter().map(|(id, _)| *id).collect();
            let active = profiles.active;
            control = control.child(
                self.pick(
                    cx,
                    "usage-profile",
                    "Profile on the site",
                    profiles
                        .names
                        .iter()
                        .map(|(id, name)| (format!("usage-profile-{id}"), name.clone()))
                        .collect(),
                    ids.iter().position(|id| *id == active).unwrap_or_default(),
                    move |s, i, _, c| {
                        if ids[i] != active {
                            s.request_usage(section, Operation::Select(ids[i]), c);
                        }
                    },
                ),
            );
        }
        let hint = self.problem(
            section,
            "Koma has its own, so your website settings stay as they are",
        );
        column()
            .child(setting_row(
                "Profile on the site",
                hint,
                control.child(self.look(section, cx)).into_any_element(),
                t,
            ))
            .children(
                self.report(section)
                    .and_then(|report| self.review_control(section, report, cx)),
            )
    }

    fn reminders(&self, cx: &Context<Self>) -> Div {
        let t = self.theme();
        let dawn_on = self.lib.show_dawn;
        let encounters_on = self.lib.show_encounters;
        let mut dawn_hint = self.tr("Collected when Koma is open").to_owned();
        let mut encounter = actions();
        if let Some(Report::Events(news)) = self.report(Section::Events) {
            if dawn_on && let Some(notice) = &news.dawn {
                dawn_hint = notice.to_string();
            }
            if encounters_on && let Some(url) = &news.encounter {
                encounter = encounter.child(self.page_link(
                    cx,
                    "open-encounter",
                    "Open HentaiVerse",
                    url.to_string(),
                ));
            }
        }
        let flip = |dawn: bool| {
            move |s: &mut Desk, _: &mut Window, cx: &mut Context<Desk>| {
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
            }
        };
        let dawn = self.switch(cx, "notice-dawn", "Daily reward", dawn_on, flip(true));
        let found = self.switch(
            cx,
            "notice-encounters",
            "HentaiVerse encounters",
            encounters_on,
            flip(false),
        );
        let mut group = column()
            .child(setting_row("Daily reward", dawn_hint, dawn, t))
            .child(setting_row(
                "HentaiVerse encounters",
                self.problem(Section::Events, "Tell me when one is there"),
                encounter.child(found).into_any_element(),
                t,
            ));
        if dawn_on || encounters_on {
            let current = self
                .lib
                .reminder_minutes
                .filter(|n| INTERVALS.contains(n))
                .unwrap_or_default();
            let value = if current == 0 {
                self.tr("Manually").to_owned()
            } else {
                format!("{current} min")
            };
            let every =
                self.sized_stepper(cx, "usage-interval", value, 104., move |s, delta, _, cx| {
                    let values: Vec<u16> = std::iter::once(0).chain(INTERVALS).collect();
                    let next = neighbor(&values, current, delta);
                    s.usage.pending.remove(&Section::Events);
                    s.lib.reminder_minutes = (next > 0).then_some(next);
                    s.schedule_usage(cx);
                    s.save();
                });
            group = group.child(setting_row(
                "Look every",
                "Missed checks run once when Koma starts or unlocks",
                actions()
                    .child(every)
                    .child(self.look(Section::Events, cx))
                    .into_any_element(),
                t,
            ));
        }
        group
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
                    .gap(px(8.))
                    .py(px(8.))
                    .child(
                        meta(armed.description(), self.theme()).text_color(rgb(self.theme().amber)),
                    )
                    .child(
                        actions()
                            .justify_start()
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
                            ))
                            .child(self.button(
                                cx,
                                format!("cancel-{section:?}"),
                                ButtonKind::Secondary,
                                "Cancel",
                                |s, _, _| s.usage.cancel_review(),
                            )),
                    )
                    .into_any_element(),
            );
        }
        Some(
            actions()
                .justify_start()
                .child(self.button(
                    cx,
                    format!("review-{section:?}"),
                    ButtonKind::Secondary,
                    if reset {
                        "Reset"
                    } else {
                        "Create Koma profile"
                    },
                    move |s, _, _| {
                        if !s.usage.submitting()
                            && let Some(current) =
                                s.usage.reports.get(&section).and_then(|r| r.review())
                        {
                            s.usage.review = Some((section, current));
                        }
                    },
                ))
                .into_any_element(),
        )
    }

    pub(super) fn exhentai_page(&self, cx: &Context<Self>) -> Div {
        let t = self.theme();
        let settings = format!("https://{}/uconfig.php", Site::Ex.host());
        column()
            .children(self.close_provider_control(cx))
            .child(self.quota_row(cx))
            .child(self.balance_row(cx))
            .child(self.profile_row(cx))
            .child(self.favorite_list_rows(cx))
            .child(section_title("Watched tags", t))
            .child(self.watched_sets(cx))
            .child(self.reminders(cx))
            .child(setting_row(
                "Website settings",
                "",
                self.page_link(cx, "site-settings", "Open", settings),
                t,
            ))
    }
}
