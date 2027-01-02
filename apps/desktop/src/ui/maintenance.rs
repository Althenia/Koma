use super::*;
use crate::ui::settings::actions;
use koma_desktop::{
    pictures::size_text,
    update::{self, GitHub, Outcome},
};
use koma_domain::maintenance::{FrameLimit, Journal, Level, Note, Notice, Release};
#[cfg(windows)]
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{
    cell::Cell,
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
#[cfg(windows)]
use windows_sys::Win32::Graphics::Gdi::{
    DEVMODEW, ENUM_CURRENT_SETTINGS, EnumDisplaySettingsW, GetMonitorInfoW,
    MONITOR_DEFAULTTONEAREST, MONITORINFOEXW, MonitorFromWindow,
};

const VERSION: &str = env!("CARGO_PKG_VERSION");
const PAGE: usize = 8;

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

pub(super) fn downloads() -> PathBuf {
    root().join("updates")
}

fn program() -> Outcome<PathBuf> {
    std::env::current_exe().map_err(|_| "Koma couldn't find its own folder.")
}

struct Offer {
    release: Release,
    place: Outcome<()>,
}

fn release_source(cx: &App) -> GitHub {
    cx.global::<ReleaseSource>().0.clone()
}

fn look(github: GitHub) -> Outcome<Option<Offer>> {
    let program = program()?;
    let release = github.newest(VERSION, &program)?;
    Ok(release.map(|release| Offer {
        release,
        place: update::check_place(&program),
    }))
}

#[derive(Default)]
struct Loading {
    stop: AtomicBool,
    done: AtomicU64,
    paused: std::sync::Mutex<bool>,
    resumed: std::sync::Condvar,
}

impl Loading {
    fn paused(&self) -> bool {
        *self.paused.lock().unwrap_or_else(|e| e.into_inner())
    }
    fn pause(&self, value: bool) {
        *self.paused.lock().unwrap_or_else(|e| e.into_inner()) =
            value && !self.stop.load(Ordering::Relaxed);
        self.resumed.notify_all();
    }
    fn cancel(&self) {
        self.stop.store(true, Ordering::Relaxed);
        self.pause(false);
    }
    fn progress(&self, done: u64) {
        let lock = self.paused.lock().unwrap_or_else(|e| e.into_inner());
        let _guard = self
            .resumed
            .wait_while(lock, |paused| *paused)
            .unwrap_or_else(|e| e.into_inner());
        if !self.stop.load(Ordering::Relaxed) {
            self.done.store(done, Ordering::Relaxed);
        }
    }
}

impl Drop for Maintenance {
    fn drop(&mut self) {
        if let Step::Loading(loading) = &self.step {
            loading.cancel();
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum FailStage {
    Download,
    Restart,
}

#[derive(Default)]
enum Step {
    #[default]
    Offered,
    Loading(Arc<Loading>),
    Ready {
        later: bool,
    },
    Failed {
        reason: &'static str,
        stage: FailStage,
    },
}

fn update_notice_label(has_offer: bool, later: bool, step: &Step) -> Option<&'static str> {
    match step {
        Step::Loading(loading) => Some(if loading.stop.load(Ordering::Relaxed) {
            "Stopping…"
        } else if loading.paused() {
            "Paused"
        } else {
            "Downloading"
        }),
        Step::Ready { later: false } => Some("Restart now"),
        Step::Ready { later: true } => None,
        Step::Failed { .. } if has_offer && !later => Some("Retry"),
        Step::Offered if has_offer && !later => Some("Update"),
        _ => None,
    }
}

fn download_percent(done: u64, size: u64) -> u8 {
    if size == 0 {
        return 0;
    }
    ((u128::from(done) * 100) / u128::from(size)).min(100) as u8
}

#[cfg(windows)]
fn monitor_id(w: &Window) -> Option<usize> {
    let RawWindowHandle::Win32(handle) = HasWindowHandle::window_handle(w).ok()?.as_raw() else {
        return None;
    };
    let id = unsafe { MonitorFromWindow(handle.hwnd.get() as *mut _, MONITOR_DEFAULTTONEAREST) };
    (!id.is_null()).then_some(id as usize)
}

#[cfg(windows)]
fn refresh_rate(id: usize) -> Option<u32> {
    let mut monitor = MONITORINFOEXW::default();
    monitor.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    let mut mode = DEVMODEW {
        dmSize: size_of::<DEVMODEW>() as u16,
        ..Default::default()
    };
    unsafe {
        if GetMonitorInfoW(id as *mut _, &mut monitor.monitorInfo) == 0
            || EnumDisplaySettingsW(monitor.szDevice.as_ptr(), ENUM_CURRENT_SETTINGS, &mut mode)
                == 0
        {
            return None;
        }
    }
    (mode.dmDisplayFrequency > 1).then_some(mode.dmDisplayFrequency)
}

#[cfg(target_os = "macos")]
#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGMainDisplayID() -> u32;
    fn CGDisplayCopyDisplayMode(display: u32) -> *const core::ffi::c_void;
    fn CGDisplayModeGetRefreshRate(mode: *const core::ffi::c_void) -> f64;
    fn CGDisplayModeRelease(mode: *const core::ffi::c_void);
}

#[cfg(target_os = "macos")]
fn monitor_id(_w: &Window) -> Option<usize> {
    let id = unsafe { CGMainDisplayID() };
    (id != 0).then_some(id as usize)
}

#[cfg(target_os = "macos")]
fn refresh_rate(id: usize) -> Option<u32> {
    let mode = unsafe { CGDisplayCopyDisplayMode(id as u32) };
    if mode.is_null() {
        return None;
    }
    let hz = unsafe { CGDisplayModeGetRefreshRate(mode) };
    unsafe { CGDisplayModeRelease(mode) };
    (hz > 1.0).then_some(hz.round() as u32)
}

enum LogAction {
    Record(Level, Notice, i64),
    Clear,
    Reload,
}

#[derive(Default)]
pub(super) struct Maintenance {
    started: i64,
    hz: Option<u32>,
    observed: Option<(usize, Instant)>,
    frame_pending: Cell<bool>,
    checking: bool,
    result: Option<(i64, Outcome<Option<Offer>>)>,
    step: Step,
    later: bool,
    notes_open: bool,
    sender: Option<Sender<LogAction>>,
    logs: Option<Journal>,
    error: Option<&'static str>,
    page: usize,
    confirm: bool,
    clearing: bool,
}

impl Desk {
    pub(super) fn clear_cached_images(&mut self, cx: &mut App) {
        self.clear_images(cx);
        self.status = "Cleared cached images. Saved books are intact.".into();
    }

    pub(super) fn maintenance_key(&mut self, e: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        if self.tab != 7
            || self.active.is_some()
            || !matches!(
                self.settings.section,
                settings::Section::Storage | settings::Section::Help
            )
            || e.keystroke.key != "i"
            || e.keystroke.modifiers
                != (Modifiers {
                    shift: true,
                    ..Modifiers::secondary_key(cx)
                })
            || e.prefer_character_input
        {
            return false;
        }
        if !e.is_held {
            self.clear_cached_images(cx);
            cx.notify();
        }
        cx.stop_propagation();
        true
    }

    pub(super) fn observe_display(&mut self, w: &Window) {
        if self.tab != 7 {
            self.maintenance.observed = None;
            return;
        }
        let Some(id) = monitor_id(w) else {
            self.maintenance.hz = None;
            self.maintenance.observed = None;
            return;
        };
        if self
            .maintenance
            .observed
            .is_none_or(|(monitor, last)| monitor != id || last.elapsed() >= Duration::from_secs(1))
        {
            self.maintenance.hz = refresh_rate(id);
            self.maintenance.observed = Some((id, Instant::now()));
        }
    }

    /// Ask for one more frame. Callable from render and from event handlers alike:
    /// `Window::request_animation_frame` reads the view being drawn, which does not
    /// exist while a click or key is handled, so closing a tab with motion on ended
    /// the program.
    pub(super) fn animation_frame(&self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(delay) = self.lib.maintenance.frames.interval() else {
            let view = cx.entity_id();
            w.on_next_frame(move |_, cx| cx.notify(view));
            return;
        };
        if self.maintenance.frame_pending.replace(true) {
            return;
        }
        let timer = cx.background_executor().timer(delay);
        cx.spawn(async move |this, cx| {
            timer.await;
            let _ = this.update(cx, |s, cx| {
                s.maintenance.frame_pending.set(false);
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn start_maintenance(&mut self, cx: &mut Context<Self>) {
        if self.maintenance.sender.is_some() {
            return;
        }
        self.maintenance.started = now();
        let (tx, rx) = async_channel::bounded(32);
        self.maintenance.sender = Some(tx);
        cx.spawn(async move |this, cx| {
            while let Ok(action) = rx.recv().await {
                let clear = matches!(action, LogAction::Clear);
                let result = cx
                    .background_executor()
                    .spawn(async move {
                        match action {
                            LogAction::Record(level, notice, at) => {
                                Journal::record(&root(), level, notice, at)
                            }
                            LogAction::Clear => Journal::clear(&root()),
                            LogAction::Reload => Journal::load(&root()),
                        }
                    })
                    .await;
                if this
                    .update(cx, |s, cx| {
                        let m = &mut s.maintenance;
                        if clear {
                            m.clearing = false;
                        }
                        match result {
                            Ok(logs) => {
                                m.page = m.page.min(logs.entries.len().saturating_sub(1) / PAGE);
                                m.logs = Some(logs);
                                m.error = None;
                            }
                            Err(_) => {
                                m.error = Some(if clear {
                                    "Could not clear the log. Check folder access and retry."
                                } else {
                                    "Could not read or save diagnostics. Retry or clear the log."
                                })
                            }
                        }
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        self.queue_log(LogAction::Record(
            self.lib.maintenance.logging,
            Notice::Started,
            self.maintenance.started,
        ));
        if let Some(github) = release_source(cx).on_start(&self.lib.maintenance) {
            self.check_version(github, true, cx);
        }
    }

    fn queue_log(&mut self, action: LogAction) {
        if !self
            .maintenance
            .sender
            .as_ref()
            .is_some_and(|tx| tx.try_send(action).is_ok())
        {
            self.maintenance.clearing = false;
            self.maintenance.error = Some("The log is busy. Retry in a moment.");
        }
    }

    fn note(&mut self, notice: Notice) {
        let level = self.lib.maintenance.logging;
        if level != Level::Off {
            self.queue_log(LogAction::Record(level, notice, now()));
        }
    }

    pub(super) fn note_save_failure(&mut self) {
        self.note(Notice::SaveFailed);
    }

    pub(super) fn update_notice(&self) -> Option<&'static str> {
        let has_offer = matches!(&self.maintenance.result, Some((_, Ok(Some(_)))));
        update_notice_label(has_offer, self.maintenance.later, &self.maintenance.step)
    }

    pub(super) fn open_updates(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.navigate(7, cx);
        self.settings.select(settings::Section::Help, w, cx);
        cx.notify();
    }

    fn check_version(&mut self, github: GitHub, at_start: bool, cx: &mut Context<Self>) {
        if self.maintenance.checking
            || matches!(self.maintenance.step, Step::Loading(_) | Step::Ready { .. })
        {
            return;
        }
        self.maintenance.checking = true;
        self.maintenance.result = None;
        self.maintenance.step = Step::Offered;
        self.maintenance.later = false;
        self.maintenance.notes_open = false;
        let task = cx.background_spawn(async move { look(github) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |s, cx| {
                s.maintenance.checking = false;
                if let Ok(Some(offer)) = &result {
                    s.announce(&offer.release.version, at_start);
                }
                s.note(if result.is_ok() {
                    Notice::Checked
                } else {
                    Notice::CheckFailed
                });
                s.maintenance.result = Some((now(), result));
                cx.notify();
            });
        })
        .detach();
    }

    fn announce(&mut self, version: &str, at_start: bool) {
        if self.lib.announced_update.as_deref() == Some(version)
            || at_start && !self.status.is_empty()
        {
            return;
        }
        if at_start {
            self.status = format!("Koma {version} is available. Open Settings, Updates and help.");
        }
        self.lib.announced_update = Some(version.to_owned());
        self.save();
    }

    fn load_update(&mut self, cx: &mut Context<Self>) {
        let Some((_, Ok(Some(offer)))) = &self.maintenance.result else {
            return;
        };
        if matches!(self.maintenance.step, Step::Loading(_) | Step::Ready { .. }) {
            return;
        }
        let release = offer.release.clone();
        let loading = Arc::new(Loading::default());
        self.maintenance.later = false;
        self.maintenance.step = Step::Loading(loading.clone());
        let working = loading.clone();
        let github = release_source(cx);
        let task = cx.background_spawn(async move {
            update::prepare(
                &github,
                &program()?,
                VERSION,
                &release,
                &downloads(),
                &working.stop,
                |done| working.progress(done),
            )
        });
        let seen = loading.clone();
        cx.spawn(async move |this, cx| {
            let mut shown = 0;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
                let done = seen.done.load(Ordering::Relaxed);
                let going = this.update(cx, |s, cx| {
                    if done != shown {
                        cx.notify();
                    }
                    s.loading(&seen)
                });
                if !going.unwrap_or_default() {
                    break;
                }
                shown = done;
            }
        })
        .detach();
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |s, cx| {
                if s.loading(&loading) {
                    s.maintenance.step = match result {
                        Ok(()) => Step::Ready { later: false },
                        Err(update::STOPPED) => Step::Offered,
                        Err(reason) => {
                            s.maintenance.later = false;
                            Step::Failed {
                                reason,
                                stage: FailStage::Download,
                            }
                        }
                    };
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn loading(&self, this: &Arc<Loading>) -> bool {
        matches!(&self.maintenance.step, Step::Loading(now) if Arc::ptr_eq(now, this))
    }

    fn restart_updated(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.prepare_close(w, cx) {
            return;
        }
        match program().and_then(|program| update::hand_over(&program)) {
            Ok(()) => w.remove_window(),
            Err(reason) => {
                self.maintenance.later = false;
                self.maintenance.step = Step::Failed {
                    reason,
                    stage: FailStage::Restart,
                };
            }
        }
    }

    fn releases_button(&self, cx: &Context<Self>) -> AnyElement {
        self.button(
            cx,
            "updates-page",
            ButtonKind::Secondary,
            "Open releases page",
            |_, _, cx| cx.open_url(update::RELEASES),
        )
    }

    fn dismiss_update(&self, cx: &Context<Self>) -> AnyElement {
        self.button(
            cx,
            "updates-dismiss",
            ButtonKind::Quiet,
            "Dismiss",
            |s, _, _| {
                s.maintenance.result = None;
                s.maintenance.step = Step::Offered;
                s.maintenance.later = false;
                s.maintenance.notes_open = false;
            },
        )
    }

    fn update_rows(&self, cx: &Context<Self>) -> Vec<AnyElement> {
        let t = self.theme();
        let m = &self.maintenance;
        let release = match &m.result {
            Some((_, Ok(Some(offer)))) => &offer.release,
            _ => return vec![],
        };
        let place = match &m.result {
            Some((_, Ok(Some(offer)))) => offer.place,
            _ => Ok(()),
        };
        let size = release.file.size;
        let mut progress = None;
        let mut buttons = actions();
        let hint = match (&m.step, place) {
            (Step::Loading(loading), _) => {
                let done = loading.done.load(Ordering::Relaxed);
                let percent = download_percent(done, size);
                progress = Some(
                    row()
                        .w_full()
                        .gap(px(12.))
                        .child(div().flex_1().min_w_0().child(progress_cells(
                            (done / 1024) as usize,
                            (size / 1024).max(1) as usize,
                            t.accent,
                            t,
                        )))
                        .child(meta(format!("{percent}%"), t).flex_none()),
                );
                let stopping = loading.stop.load(Ordering::Relaxed);
                let paused = loading.paused();
                if !stopping && done < size {
                    let loading = loading.clone();
                    buttons = buttons.child(self.button(
                        cx,
                        if paused {
                            "updates-resume"
                        } else {
                            "updates-pause"
                        },
                        ButtonKind::Secondary,
                        if paused { "Resume" } else { "Pause" },
                        move |_, _, _| loading.pause(!paused),
                    ));
                }
                if !stopping {
                    let loading = loading.clone();
                    buttons = buttons.child(self.button(
                        cx,
                        "updates-stop",
                        ButtonKind::Secondary,
                        "Stop",
                        move |_, _, _| loading.cancel(),
                    ));
                }
                if stopping {
                    self.tr("Stopping…").to_owned()
                } else if paused {
                    self.tr("Paused").to_owned()
                } else if done >= size {
                    self.tr("Checking the download…").to_owned()
                } else {
                    self.tr("{done} of {size}")
                        .replace("{done}", &size_text(done))
                        .replace("{size}", &size_text(size))
                }
            }
            (Step::Ready { later }, _) => {
                if !later {
                    buttons = buttons.child(self.button(
                        cx,
                        "updates-later",
                        ButtonKind::Quiet,
                        "Later",
                        |s, _, _| s.maintenance.step = Step::Ready { later: true },
                    ));
                }
                buttons = buttons.child(self.button(
                    cx,
                    "updates-restart",
                    if *later {
                        ButtonKind::Secondary
                    } else {
                        ButtonKind::Primary
                    },
                    "Restart now",
                    Self::restart_updated,
                ));
                self.tr("Ready. Koma saves your library, then opens again as the new version.")
                    .to_owned()
            }
            (Step::Offered, Err(reason)) => {
                buttons = buttons
                    .child(self.dismiss_update(cx))
                    .child(self.releases_button(cx));
                self.tr(reason).to_owned()
            }
            (Step::Failed { reason, stage }, _) => {
                let stage = *stage;
                buttons = buttons
                    .child(self.dismiss_update(cx))
                    .child(self.releases_button(cx))
                    .child(self.button(
                        cx,
                        "updates-retry",
                        ButtonKind::Primary,
                        "Retry",
                        move |s, w, cx| match stage {
                            FailStage::Download => s.load_update(cx),
                            FailStage::Restart => s.restart_updated(w, cx),
                        },
                    ));
                self.tr(reason).to_owned()
            }
            (Step::Offered, Ok(())) => {
                if !m.later {
                    buttons = buttons.child(self.button(
                        cx,
                        "updates-later",
                        ButtonKind::Quiet,
                        "Later",
                        |s, _, _| s.maintenance.later = true,
                    ));
                }
                buttons = buttons
                    .child(self.dismiss_update(cx))
                    .child(self.releases_button(cx))
                    .child(self.button(
                        cx,
                        "updates-install",
                        ButtonKind::Primary,
                        "Update",
                        |s, _, cx| s.load_update(cx),
                    ));
                size_text(size)
            }
        };
        let version = format!("Koma {}", release.version);
        let mut rows = vec![if progress.is_some() {
            status_row(
                "update-transfer",
                version,
                hint,
                buttons.min_h(px(44.)).into_any_element(),
                t,
            )
        } else {
            setting_row(version, hint, buttons.into_any_element(), t)
        }];
        if let Some(progress) = progress {
            rows.push(
                div()
                    .w_full()
                    .min_h(px(44.))
                    .py(px(10.))
                    .child(progress)
                    .into_any_element(),
            );
        }
        if !release.notes.is_empty() {
            let notes_toggle = self.button(
                cx,
                "updates-notes",
                ButtonKind::Secondary,
                if m.notes_open { "Hide" } else { "Show" },
                |s, _, _| s.maintenance.notes_open = !s.maintenance.notes_open,
            );
            rows.push(setting_row("What's new", "", notes_toggle, t));
            if m.notes_open {
                let mut notes = column()
                    .gap(px(6.))
                    .py(px(14.))
                    .border_b_1()
                    .border_color(rgb(t.rule));
                for note in &release.notes {
                    notes = notes.child(match note {
                        Note::Heading(text) => title(text).mt(px(8.)),
                        Note::Point(text) => div()
                            .flex()
                            .gap(px(10.))
                            .text_color(rgb(t.second))
                            .child("•")
                            .child(div().flex_1().min_w_0().child(text.clone())),
                        Note::Text(text) => div().text_color(rgb(t.second)).child(text.clone()),
                    });
                }
                rows.push(notes.into_any_element());
            }
        }
        rows
    }

    pub(super) fn maintenance_settings(&self, cx: &Context<Self>) -> Div {
        let t = self.theme();
        let p = self.lib.maintenance;
        let m = &self.maintenance;
        let mut look = actions();
        if let Some((_, Err(_))) = m.result {
            look = look
                .child(self.dismiss_update(cx))
                .child(self.releases_button(cx));
        }
        if !m.checking && !matches!(m.step, Step::Loading(_) | Step::Ready { .. }) {
            look = look.child(self.button(
                cx,
                "updates-now",
                ButtonKind::Secondary,
                "Look for updates",
                |s, _, cx| s.check_version(release_source(cx), false, cx),
            ));
        }
        let answer = match &m.result {
            _ if m.checking => self.tr("Asking GitHub…").to_owned(),
            Some((at, result)) => {
                let answer = match result {
                    Ok(Some(_)) => "A newer version is available",
                    Ok(None) => "The newest version",
                    Err(reason) => *reason,
                };
                format!("{} · {}", p.timestamp(*at), self.tr(answer))
            }
            None => String::new(),
        };
        let rates: Vec<_> = [
            FrameLimit::Display,
            FrameLimit::Fps30,
            FrameLimit::Fps60,
            FrameLimit::Fps120,
        ]
        .into_iter()
        .filter(|limit| limit.supported(m.hz))
        .collect();
        let chosen = rates
            .iter()
            .position(|l| *l == p.frames)
            .unwrap_or_default();
        let labels = rates
            .iter()
            .map(|limit| {
                let label = limit.fps().map_or_else(
                    || self.tr("Display rate").to_owned(),
                    |rate| format!("{rate} fps"),
                );
                (format!("frame-{limit:?}"), label)
            })
            .collect();
        let rate = self.pick(
            cx,
            "frame-limit",
            "Limit effects on this screen",
            labels,
            chosen,
            move |s, i, _, _| {
                s.lib.maintenance.frames = rates[i];
                s.save();
            },
        );
        const LIMITS: [Option<usize>; 5] = [Some(25), Some(50), Some(100), Some(250), None];
        let covers = self.pick(
            cx,
            "gallery-limit",
            "Most books with cover effects",
            LIMITS
                .iter()
                .map(|limit| {
                    let label =
                        limit.map_or_else(|| self.tr("No limit").to_owned(), |n| n.to_string());
                    (format!("gallery-limit-{limit:?}"), label)
                })
                .collect(),
            LIMITS
                .iter()
                .position(|limit| *limit == p.gallery_limit)
                .unwrap_or(LIMITS.len()),
            |s, i, _, _| {
                s.lib.maintenance.gallery_limit = LIMITS[i];
                s.save();
            },
        );
        const LEVELS: [Level; 3] = [Level::Off, Level::Errors, Level::Detailed];
        let level = self.pick(
            cx,
            "logging",
            "Write a log",
            LEVELS
                .iter()
                .zip(["Off", "Errors only", "Detailed"])
                .map(|(level, label)| (format!("logging-{level:?}"), self.tr(label).to_owned()))
                .collect(),
            LEVELS
                .iter()
                .position(|l| *l == p.logging)
                .unwrap_or_default(),
            |s, i, _, _| {
                if s.lib.maintenance.logging != LEVELS[i] {
                    s.lib.maintenance.logging = LEVELS[i];
                    s.note(Notice::LoggingEnabled);
                    s.save();
                }
            },
        );
        let zone = self.choices(
            cx,
            "clock",
            &["Local time", "UTC"],
            usize::from(p.utc),
            |s, i, _, _| {
                s.lib.maintenance.utc = i == 1;
                s.save();
            },
        );
        let summary = format!(
            "{}\nLibrary: {} · Transfers: {} · Active: {}\nWindow: {:.0} × {:.0} · Motion: {}",
            crate::version_line(),
            self.lib.entries.len(),
            self.lib.transfers.len(),
            self.active_downloads(),
            self.viewport.0,
            self.viewport.1,
            if self.motion { "on" } else { "off" }
        );
        let diagnostics = self.button(
            cx,
            "copy-version",
            ButtonKind::Secondary,
            "Copy",
            move |s, _, c| {
                s.status = if copy_text(&summary, c) {
                    "Copied version, counts and window settings only."
                } else {
                    CLIPBOARD_BUSY
                }
                .into();
            },
        );
        let keys = self.button(cx, "all-keys", ButtonKind::Secondary, "Show", |s, w, c| {
            s.toggle_layer("keys-everywhere", w, c)
        });
        let licenses = self.button(cx, "credits", ButtonKind::Secondary, "Show", |s, _, c| {
            let found = std::env::current_exe().ok().and_then(|p| {
                let dir = p.parent()?;
                let direct = dir.join("docs").join("LICENSES.md");
                if direct.is_file() {
                    return Some(direct);
                }
                let bundled = dir
                    .parent()?
                    .join("Resources")
                    .join("docs")
                    .join("LICENSES.md");
                bundled.is_file().then_some(bundled)
            });
            if let Some(path) = found {
                c.open_with_system(&path);
            } else {
                s.status = "License notices are in docs in the Koma package.".into();
            }
        });
        let mut page = column()
            .child(
                column()
                    .w_full()
                    .px(px(16.))
                    .py(px(6.))
                    .mb(px(18.))
                    .rounded(px(12.))
                    .bg(rgb(t.recess))
                    .child(setting_row(
                        format!("Koma {VERSION}"),
                        answer,
                        look.into_any_element(),
                        t,
                    ))
                    .children(self.update_rows(cx))
                    .child(self.toggle_row(
                        cx,
                        "updates-launch",
                        "Look when Koma starts",
                        "",
                        p.automatic,
                        |s, _, _| {
                            s.lib.maintenance.automatic = !s.lib.maintenance.automatic;
                            s.save();
                        },
                    )),
            )
            .child(setting_row("Keys", "", keys, t));
        if self.layer_open("keys-everywhere") {
            for (key, label) in [
                ("Ctrl+K", "Commands"),
                ("Ctrl+F", "Search"),
                ("Ctrl+1–9", "Places"),
                ("F11", "Full screen"),
                ("← →", "Turn pages"),
                ("Home / End", "First / last"),
                ("S", "Spread"),
                ("R", "Direction"),
                ("F", "Fit"),
                ("O", "Import"),
                ("Esc", "Back"),
            ] {
                page = page.child(setting_row(
                    label,
                    "",
                    key_hint(key, t).into_any_element(),
                    t,
                ));
            }
        }
        let mut page = page
            .child(setting_row(
                "Write a log",
                "Stays on this computer. No titles, paths or accounts.",
                level,
                t,
            ))
            .child(setting_row("Diagnostics", "", diagnostics, t))
            .child(setting_row("Times in the log", "", zone, t))
            .child(self.log_list(cx))
            .child(setting_row(
                "Limit effects on this screen",
                m.hz.map_or_else(String::new, |hz| format!("{hz} Hz")),
                rate,
                t,
            ))
            .child(setting_row(
                "Most books with cover effects",
                "Counts the list on screen, or the whole library on Home",
                covers,
                t,
            ))
            .child(setting_row(
                "Thanks and licenses",
                "Koma by Althenia. Built with GPUI. Geist and Geist Pixel by Vercel.",
                licenses,
                t,
            ));
        let runtime_notices_open = self.layer_open("runtime-licenses");
        let runtime_licenses = self.button(
            cx,
            "runtime-licenses",
            ButtonKind::Secondary,
            if runtime_notices_open { "Hide" } else { "Show" },
            |s, w, c| s.toggle_layer("runtime-licenses", w, c),
        );
        page = page.child(setting_row(
            "Runtime and model licenses",
            "Downloaded components and models used for enhancement.",
            runtime_licenses,
            t,
        ));
        if runtime_notices_open {
            page = page.child(self.notice_rows(t).mt(px(4.)));
        }
        page
    }

    fn log_list(&self, cx: &Context<Self>) -> AnyElement {
        let m = &self.maintenance;
        let t = self.theme();
        let mut list = column().w_full().min_h(px(40.)).gap_2();
        if m.clearing {
            return list
                .child(meta("Clearing diagnostics…", t).truncate())
                .into_any_element();
        }
        if let Some(error) = m.error {
            list = list
                .child(meta(error, t).text_color(rgb(t.coral)))
                .child(row().child(self.button(
                    cx,
                    "logs-retry",
                    ButtonKind::Secondary,
                    "Retry",
                    |s, _, _| s.queue_log(LogAction::Reload),
                )));
        } else if let Some(logs) = &m.logs {
            let count = logs.entries.len();
            if logs.bytes == 0 {
                return list
                    .child(meta("No log entries · 0 bytes", t).truncate())
                    .into_any_element();
            }
            list = list.child(title(format!("{count} events · {} bytes", logs.bytes)));
            for (at, notice) in logs.entries.iter().rev().skip(m.page * PAGE).take(PAGE) {
                list = list.child(meta(
                    format!(
                        "{} · {}",
                        self.lib.maintenance.timestamp(*at),
                        self.tr(notice.label())
                    ),
                    t,
                ));
            }
            let mut controls = row().flex_wrap();
            if m.page > 0 {
                controls = controls.child(self.button(
                    cx,
                    "logs-newer",
                    ButtonKind::Secondary,
                    "Newer",
                    |s, _, _| s.maintenance.page = s.maintenance.page.saturating_sub(1),
                ));
            }
            if count > (m.page + 1) * PAGE {
                controls = controls.child(self.button(
                    cx,
                    "logs-older",
                    ButtonKind::Secondary,
                    "Older",
                    |s, _, _| s.maintenance.page += 1,
                ));
            }
            if count > PAGE {
                list = list.child(controls);
            }
        } else {
            return list
                .child(meta("Reading diagnostics…", t).truncate())
                .into_any_element();
        }
        let actions = if m.confirm {
            row()
                .flex_wrap()
                .child(meta("Permanently delete all log entries?", t))
                .child(self.button(
                    cx,
                    "logs-erase",
                    ButtonKind::Danger,
                    "Delete logs",
                    |s, _, _| {
                        s.maintenance.confirm = false;
                        s.maintenance.clearing = true;
                        s.queue_log(LogAction::Clear);
                    },
                ))
                .child(
                    self.button(cx, "logs-cancel", ButtonKind::Quiet, "Cancel", |s, _, _| {
                        s.maintenance.confirm = false
                    }),
                )
        } else {
            row().child(self.button(
                cx,
                "logs-clear",
                ButtonKind::Danger,
                "Clear logs",
                |s, _, _| s.maintenance.confirm = true,
            ))
        };
        list.child(actions).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{FailStage, Loading, Step, download_percent, update_notice_label};
    use std::sync::{Arc, atomic::Ordering};

    #[test]
    fn paused_transfer_resumes_or_stops_without_restarting() {
        for cancel in [true, false] {
            let state = Arc::new(Loading::default());
            state.progress(12);
            state.pause(true);
            let other = state.clone();
            let worker = std::thread::spawn(move || other.progress(32));
            assert_eq!(
                update_notice_label(true, false, &Step::Loading(state.clone())),
                Some("Paused")
            );
            assert_eq!(state.done.load(Ordering::Relaxed), 12);
            if cancel {
                state.cancel()
            } else {
                state.pause(false)
            }
            worker.join().unwrap();
            assert_eq!(
                state.done.load(Ordering::Relaxed),
                if cancel { 12 } else { 32 }
            );
        }
    }

    #[test]
    fn update_notice_tracks_offer_snooze_and_step() {
        assert_eq!(update_notice_label(false, false, &Step::Offered), None);
        assert_eq!(
            update_notice_label(true, false, &Step::Offered),
            Some("Update")
        );
        assert_eq!(update_notice_label(true, true, &Step::Offered), None);
        assert_eq!(
            update_notice_label(true, false, &Step::Ready { later: false }),
            Some("Restart now")
        );
        assert_eq!(
            update_notice_label(true, false, &Step::Ready { later: true }),
            None
        );
        assert_eq!(
            update_notice_label(
                true,
                false,
                &Step::Failed {
                    reason: "Failed",
                    stage: FailStage::Download
                }
            ),
            Some("Retry")
        );
        assert_eq!(
            update_notice_label(
                true,
                true,
                &Step::Failed {
                    reason: "Failed",
                    stage: FailStage::Restart
                }
            ),
            None
        );
        let loading = Arc::new(Loading::default());
        assert_eq!(
            update_notice_label(true, true, &Step::Loading(loading.clone())),
            Some("Downloading")
        );
        loading.stop.store(true, Ordering::Relaxed);
        assert_eq!(
            update_notice_label(true, false, &Step::Loading(loading)),
            Some("Stopping…")
        );
    }

    #[test]
    fn download_percent_handles_zero_and_large_sizes() {
        assert_eq!(download_percent(0, 0), 0);
        assert_eq!(download_percent(50, 100), 50);
        assert_eq!(download_percent(u64::MAX, u64::MAX), 100);
        assert_eq!(download_percent(u64::MAX, 1), 100);
    }
}
