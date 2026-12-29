use super::*;
#[cfg(windows)]
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
#[cfg(windows)]
use windows_sys::Win32::{
    Foundation::HWND,
    Graphics::Dwm::*,
    System::LibraryLoader::GetModuleHandleW,
    System::RemoteDesktop::{
        NOTIFY_FOR_THIS_SESSION, WTSRegisterSessionNotification, WTSUnRegisterSessionNotification,
    },
    UI::{
        HiDpi::GetSystemMetricsForDpi,
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::*,
    },
};

#[cfg(windows)]
fn hwnd(w: &Window) -> Option<HWND> {
    match HasWindowHandle::window_handle(w).ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(h.hwnd.get() as HWND),
        _ => None,
    }
}

#[cfg(windows)]
pub(super) fn discard_changes(w: &Window) -> bool {
    let warning: Vec<_> =
        "Koma could not save your library. Close anyway and lose unsaved changes?\0"
            .encode_utf16()
            .collect();
    let title: Vec<_> = "Koma\0".encode_utf16().collect();
    unsafe {
        MessageBoxW(
            hwnd(w).unwrap_or_default(),
            warning.as_ptr(),
            title.as_ptr(),
            MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2,
        ) == IDYES
    }
}

#[cfg(target_os = "macos")]
pub(super) fn discard_changes(_w: &Window) -> bool {
    let script = "display dialog \"Koma could not save your library. Close anyway and lose unsaved changes?\" with title \"Koma\" buttons {\"Cancel\", \"Close anyway\"} default button \"Cancel\" cancel button \"Cancel\" with icon caution";
    std::process::Command::new("/usr/bin/osascript")
        .args(["-e", script])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

pub(super) const LIGHTS: Point<Pixels> = point(px(24.), px(27.));

pub(super) fn dark(mode: WindowAppearance) -> bool {
    matches!(mode, WindowAppearance::Dark | WindowAppearance::VibrantDark)
}

pub(super) fn colors(lib: &Library) -> Theme {
    Theme::accent(
        lib.dark,
        if lib.dark {
            lib.dark_accent
        } else {
            lib.light_accent
        },
    )
}

pub(super) fn restore(lib: &Library, cx: &App) -> (WindowBounds, Option<DisplayId>) {
    let prior = cx.displays().into_iter().find(|display| {
        display
            .uuid()
            .is_ok_and(|id| id.to_string() == lib.display_uuid)
    });
    let position = prior.as_ref().and(lib.window_position);
    let display = prior.or_else(|| cx.primary_display());
    let area = display
        .as_ref()
        .map(|d| d.visible_bounds())
        .unwrap_or_else(|| Bounds::new(point(px(0.), px(0.)), size(px(1200.), px(820.))));
    let (x, y, width, height) = theme::placement(
        position,
        lib.window_size.unwrap_or((1200, 820)),
        (
            f32::from(area.origin.x).ceil() as i32,
            f32::from(area.origin.y).ceil() as i32,
            f32::from(area.size.width).floor() as u32,
            f32::from(area.size.height).floor() as u32,
        ),
    );
    let rect = Bounds::new(
        point(px(x as f32), px(y as f32)),
        size(px(width as f32), px(height as f32)),
    );
    let bounds = if lib.fullscreen {
        WindowBounds::Fullscreen(rect)
    } else if lib.maximized {
        WindowBounds::Maximized(rect)
    } else {
        WindowBounds::Windowed(rect)
    };
    (bounds, display.map(|d| d.id()))
}

pub(super) fn remember(lib: &mut Library, w: &Window, cx: &App) {
    let window = w.window_bounds();
    lib.fullscreen = matches!(window, WindowBounds::Fullscreen(_));
    if lib.fullscreen {
        return;
    }
    let rect = window.get_bounds();
    let width = f32::from(rect.size.width);
    let height = f32::from(rect.size.height);
    if width >= theme::MIN_WIDTH && height >= theme::MIN_HEIGHT {
        lib.window_size = Some((width.round() as u32, height.round() as u32));
        lib.window_position = Some((
            f32::from(rect.origin.x).round() as i32,
            f32::from(rect.origin.y).round() as i32,
        ));
        lib.display_uuid = w
            .display(cx)
            .and_then(|d| d.uuid().ok())
            .map(|id| id.to_string())
            .unwrap_or_default();
        lib.maximized = matches!(window, WindowBounds::Maximized(_));
    }
}

#[cfg(windows)]
fn native_color(rgb: u32) -> u32 {
    rgb.swap_bytes() >> 8
}

#[cfg(windows)]
pub(super) struct WindowIcon {
    handle: HICON,
    dpi: u32,
}

#[cfg(windows)]
impl Drop for WindowIcon {
    fn drop(&mut self) {
        unsafe { DestroyIcon(self.handle) };
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) struct Frame {
    dpi: u32,
    dark: bool,
    hidden: bool,
    reader: bool,
}

impl Desk {
    #[cfg(windows)]
    fn set_window_icons(&mut self, window: HWND, dpi: u32) {
        let module = unsafe { GetModuleHandleW(std::ptr::null()) };
        if module.is_null() {
            return;
        }
        for (kind, width, height) in [
            (ICON_BIG, SM_CXICON, SM_CYICON),
            (ICON_SMALL, SM_CXSMICON, SM_CYSMICON),
        ] {
            let slot = &mut self.window_icons[kind as usize];
            if slot.as_ref().is_some_and(|icon| icon.dpi == dpi) {
                continue;
            }
            let handle = unsafe {
                LoadImageW(
                    module,
                    std::ptr::without_provenance(1),
                    IMAGE_ICON,
                    GetSystemMetricsForDpi(width, dpi),
                    GetSystemMetricsForDpi(height, dpi),
                    LR_DEFAULTCOLOR,
                )
            };
            if !handle.is_null() {
                unsafe { SendMessageW(window, WM_SETICON, kind as usize, handle as isize) };
                *slot = Some(WindowIcon { handle, dpi });
            }
        }
    }

    pub(super) fn frame_style(&mut self, w: &Window) {
        let frame = Frame {
            dpi: (96. * w.scale_factor()).round() as u32,
            dark: self.lib.dark,
            hidden: self.lib.privacy || self.lock.enabled(),
            reader: self.active.is_some() && self.page > 0,
        };
        // The bar comes and goes while the rest of the frame stays the same.
        #[cfg(target_os = "macos")]
        let away = frame.reader || self.bar_away;
        #[cfg(target_os = "macos")]
        if self.chrome.is_none() || self.lights_away != away {
            self.lights_away = away;
            w.set_traffic_light_position(if away {
                point(px(-100.), LIGHTS.y)
            } else {
                LIGHTS
            });
        }
        if self.chrome == Some(frame) {
            return;
        }
        #[cfg(windows)]
        {
            let Some(window) = hwnd(w) else {
                return;
            };
            if self.chrome.is_none_or(|old| old.dpi != frame.dpi) {
                self.set_window_icons(window, frame.dpi);
            }
            let t = self.theme();
            let stage = if frame.reader { t.reader } else { t.ground };
            let text = if frame.reader {
                Theme::for_mode(true).ink
            } else {
                t.ink
            };
            for (name, value) in [
                (
                    DWMWA_USE_IMMERSIVE_DARK_MODE,
                    u32::from(frame.dark || frame.reader),
                ),
                (DWMWA_CAPTION_COLOR, native_color(stage)),
                (DWMWA_TEXT_COLOR, native_color(text)),
                (DWMWA_BORDER_COLOR, native_color(stage)),
                (DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND as u32),
                (DWMWA_DISALLOW_PEEK, u32::from(frame.hidden)),
                (DWMWA_EXCLUDED_FROM_PEEK, u32::from(frame.hidden)),
                (DWMWA_FORCE_ICONIC_REPRESENTATION, u32::from(frame.hidden)),
            ] {
                unsafe {
                    DwmSetWindowAttribute(
                        window,
                        name as u32,
                        (&value as *const u32).cast(),
                        size_of::<u32>() as u32,
                    );
                }
            }
        }
        self.chrome = Some(frame);
    }

    pub(super) fn follow_appearance(&mut self, w: &Window, cx: &mut App) {
        if !self.lib.manual_theme {
            self.lib.dark = dark(w.appearance());
        }
        self.chrome = None;
        self.apply_preferences(cx);
        self.frame_style(w);
    }

    #[cfg(windows)]
    pub(super) fn guard_session(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(window) = hwnd(w) else {
            return;
        };
        let (tx, rx) = async_channel::bounded::<()>(1);
        let data = Box::into_raw(Box::new(tx));
        unsafe {
            if SetWindowSubclass(window, Some(power_event), 1, data as usize) == 0 {
                drop(Box::from_raw(data));
                self.status = "Windows session notifications are unavailable. Locking still applies when Koma loses focus.".into();
                return;
            }
            WTSRegisterSessionNotification(window, NOTIFY_FOR_THIS_SESSION);
        }
        cx.spawn_in(w, async move |view, c| {
            while rx.recv().await.is_ok() {
                if view
                    .update_in(c, |s, w, c| {
                        s.revealed = None;
                        s.suspend_reader();
                        s.lock_background(w, c);
                        s.follow_appearance(w, c);
                        c.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }

    #[cfg(target_os = "macos")]
    pub(super) fn guard_session(&mut self, _w: &mut Window, _cx: &mut Context<Self>) {}
}

#[cfg(windows)]
unsafe extern "system" fn power_event(
    window: HWND,
    message: u32,
    wp: usize,
    lp: isize,
    id: usize,
    data: usize,
) -> isize {
    let sender = data as *mut Sender<()>;
    if message == WM_NCDESTROY {
        unsafe {
            WTSUnRegisterSessionNotification(window);
            RemoveWindowSubclass(window, Some(power_event), id);
            drop(Box::from_raw(sender));
        }
    } else if (message == WM_POWERBROADCAST
        && matches!(
            wp as u32,
            PBT_APMSUSPEND | PBT_APMRESUMEAUTOMATIC | PBT_APMRESUMECRITICAL | PBT_APMRESUMESUSPEND
        ))
        || (message == WM_WTSSESSION_CHANGE
            && matches!(wp as u32, WTS_SESSION_LOCK | WTS_SESSION_UNLOCK))
    {
        let _ = unsafe { &*sender }.try_send(());
    }
    unsafe { DefSubclassProc(window, message, wp, lp) }
}
