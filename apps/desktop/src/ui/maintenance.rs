use super::*;
use koma_domain::maintenance::{FrameLimit, Journal, Level, Notice, Release};
#[cfg(windows)]
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{
    cell::Cell,
    time::{SystemTime, UNIX_EPOCH},
};
use ureq::{
    Agent,
    tls::{RootCerts, TlsConfig, TlsProvider},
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

fn latest() -> Result<Release, &'static str> {
    let config = Agent::config_builder()
        .max_redirects(0)
        .https_only(true)
        .http_status_as_error(false)
        .proxy(None)
        .user_agent(if cfg!(target_os = "macos") {
            "Koma-macOS"
        } else {
            "Koma-Windows"
        })
        .timeout_global(Some(Duration::from_secs(15)))
        .tls_config(
            TlsConfig::builder()
                .provider(TlsProvider::NativeTls)
                .root_certs(RootCerts::PlatformVerifier)
                .build(),
        )
        .build();
    let mut response = Agent::new_with_config(config)
        .get("https://api.github.com/repos/Althenia/Koma/releases/latest")
        .header("Accept", "application/vnd.github+json")
        .call()
        .map_err(|_| "Could not reach GitHub. Check your connection and try again.")?;
    match response.status().as_u16() {
        200 => {}
        404 => return Err("No public Koma release is available to compare."),
        403 | 429 => return Err("GitHub declined the check. Try again later."),
        _ => return Err("GitHub did not return release information."),
    }
    let data = response
        .body_mut()
        .with_config()
        .limit(512 * 1024)
        .read_to_vec()
        .map_err(|_| "Could not read the release information.")?;
    Release::compare(VERSION, &data).ok_or("GitHub returned an unrecognized release version.")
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
    result: Option<(i64, Result<Release, &'static str>)>,
    sender: Option<Sender<LogAction>>,
    logs: Option<Journal>,
    error: Option<&'static str>,
    page: usize,
    confirm: bool,
    clearing: bool,
}

fn selected(on: bool) -> ButtonKind {
    if on {
        ButtonKind::Selected
    } else {
        ButtonKind::Secondary
    }
}

impl Desk {
    pub(super) fn gallery_motion(&self) -> bool {
        let count = match self.tab {
            0 => self.lib.entries.len(),
            3 => self.lib.transfers.len(),
            tab => self.shelves[tab].items.len(),
        };
        self.lib.maintenance.animate_gallery(self.motion, count)
    }

    pub(super) fn clear_cached_images(&mut self, cx: &mut App) {
        self.clear_images(cx);
        self.status = "Cleared cached images. Saved books are intact.".into();
    }

    pub(super) fn maintenance_key(&mut self, e: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        if self.tab != 7
            || self.active.is_some()
            || !matches!(
                self.settings.section,
                settings::Section::Storage | settings::Section::Maintenance
            )
            || e.keystroke.key != "i"
            || e.keystroke.modifiers != Modifiers::control_shift()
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

    pub(super) fn animation_frame(&self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(delay) = self.lib.maintenance.frames.interval() else {
            w.request_animation_frame();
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
        if self.lib.maintenance.automatic {
            self.check_version(cx);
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

    fn check_version(&mut self, cx: &mut Context<Self>) {
        if self.maintenance.checking {
            return;
        }
        self.maintenance.checking = true;
        self.maintenance.result = None;
        let task = cx.background_spawn(async { latest() });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |s, cx| {
                s.maintenance.checking = false;
                if let Ok(release) = &result
                    && release.newer
                    && s.status.is_empty()
                {
                    s.status = format!(
                        "Koma {} is available. See Settings for details.",
                        release.version
                    );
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

    pub(super) fn maintenance_settings(&self, cx: &Context<Self>) -> AnyElement {
        let t = self.theme();
        let p = self.lib.maintenance;
        let m = &self.maintenance;
        let mut updates = row().flex_wrap().child(self.button(
            cx,
            "updates-launch",
            selected(p.automatic),
            if p.automatic {
                "Check at launch: on"
            } else {
                "Check at launch: off"
            },
            |s, _, _| {
                s.lib.maintenance.automatic = !s.lib.maintenance.automatic;
                s.save();
            },
        ));
        if m.checking {
            updates = updates.child(meta("Checking GitHub…", t));
        } else {
            updates = updates.child(self.button(
                cx,
                "updates-now",
                ButtonKind::Secondary,
                "Check for updates",
                |s, _, cx| s.check_version(cx),
            ));
        }
        let mut page = column()
            .gap_3()
            .child(title(format!("Updates · Koma {VERSION}")))
            .child(meta(
                "Checks public release information on GitHub. Nothing is installed.",
                t,
            ))
            .child(updates);
        if let Some((at, result)) = &m.result {
            let message = match result {
                Ok(r) if r.newer => format!("Koma {} is available.", r.version),
                Ok(r) => format!("No newer release. Latest: {}.", r.version),
                Err(msg) => msg.to_string(),
            };
            page = page.child(
                row()
                    .flex_wrap()
                    .child(meta(format!("{} · {message}", p.timestamp(*at)), t))
                    .child(self.button(
                        cx,
                        "updates-dismiss",
                        ButtonKind::Quiet,
                        "Dismiss",
                        |s, _, _| s.maintenance.result = None,
                    )),
            );
        }
        let mut rates = row().flex_wrap();
        for limit in [
            FrameLimit::Display,
            FrameLimit::Fps30,
            FrameLimit::Fps60,
            FrameLimit::Fps120,
        ] {
            if !limit.supported(m.hz) {
                continue;
            }
            let label = limit
                .fps()
                .map_or_else(|| "Display rate".to_string(), |rate| format!("{rate} fps"));
            rates = rates.child(self.button(
                cx,
                format!("frame-{limit:?}"),
                selected(p.frames == limit),
                label,
                move |s, _, _| {
                    s.lib.maintenance.frames = limit;
                    s.save();
                },
            ));
        }
        let hz = m.hz.map_or_else(
            || "Refresh rate unavailable".to_string(),
            |hz| format!("Display: {hz} Hz"),
        );
        page = page
            .child(title("Animation frame limit"))
            .child(meta(
                format!("{hz} · Applies to cover and command animations only."),
                t,
            ))
            .child(rates);
        if !p.frames.supported(m.hz) {
            page = page.child(meta("Saved limit unavailable on this display.", t));
        }
        let mut limits = row().flex_wrap();
        for limit in [Some(25usize), Some(50), Some(100), Some(250), None] {
            let label = limit.map_or_else(|| "No limit".to_string(), |n| n.to_string());
            limits = limits.child(self.button(
                cx,
                format!("gallery-limit-{limit:?}"),
                selected(p.gallery_limit == limit),
                label,
                move |s, _, _| {
                    s.lib.maintenance.gallery_limit = limit;
                    s.save();
                },
            ));
        }
        let scope = "Counts the current list, or the full library on Home. Reduce motion always takes priority.";
        page = page
            .child(title("Maximum galleries for cover animations"))
            .child(meta(scope, t))
            .child(limits);
        let mut levels = row().flex_wrap();
        for (level, label) in [
            (Level::Off, "Off"),
            (Level::Errors, "Errors only"),
            (Level::Detailed, "Detailed"),
        ] {
            levels = levels.child(self.button(
                cx,
                format!("logging-{level:?}"),
                selected(p.logging == level),
                label,
                move |s, _, _| {
                    if s.lib.maintenance.logging != level {
                        s.lib.maintenance.logging = level;
                        s.note(Notice::LoggingEnabled);
                        s.save();
                    }
                },
            ));
        }
        let mut zones = row().flex_wrap().child(title("Timestamps"));
        for (utc, label) in [(false, "Local time"), (true, "UTC")] {
            zones = zones.child(self.button(
                cx,
                format!("clock-{utc}"),
                selected(p.utc == utc),
                label,
                move |s, _, _| {
                    s.lib.maintenance.utc = utc;
                    s.save();
                },
            ));
        }
        let details = "Keeps up to 128 events. Errors cover saves and update checks. Detailed adds launches, logging changes and successful checks. No titles, paths or accounts.";
        let mut clocks = column().gap_2().child(zones).child(meta(
            format!("Koma started · {}", p.timestamp(m.started)),
            t,
        ));
        if let Ok(at @ 1..) = i64::try_from(self.lib.last_notice_check) {
            clocks = clocks.child(meta(
                format!("Last reminder check · {}", p.timestamp(at)),
                t,
            ));
        }
        page.child(clocks)
            .child(title("Image cache"))
            .child(
                row()
                    .flex_wrap()
                    .child(self.button(
                        cx,
                        "maintenance-clear-images",
                        ButtonKind::Secondary,
                        "Clear image cache",
                        |s, _, cx| s.clear_cached_images(cx),
                    ))
                    .child(meta("Ctrl+Shift+I · Saved books stay on disk.", t)),
            )
            .child(title("Local diagnostics"))
            .child(meta(details, t))
            .child(levels)
            .child(self.log_list(cx))
            .into_any_element()
    }

    fn log_list(&self, cx: &Context<Self>) -> AnyElement {
        let m = &self.maintenance;
        let t = self.theme();
        let mut list = column().gap_2();
        if m.clearing {
            return meta("Clearing diagnostics…", t).into_any_element();
        }
        if let Some(error) = m.error {
            list = list
                .child(meta(error, t).text_color(rgb(t.danger)))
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
                return meta("No log entries · 0 bytes", t).into_any_element();
            }
            list = list.child(title(format!("{count} events · {} bytes", logs.bytes)));
            for (at, notice) in logs.entries.iter().rev().skip(m.page * PAGE).take(PAGE) {
                list = list.child(meta(
                    format!(
                        "{} · {}",
                        self.lib.maintenance.timestamp(*at),
                        notice.label()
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
            return meta("Reading diagnostics…", t).into_any_element();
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
