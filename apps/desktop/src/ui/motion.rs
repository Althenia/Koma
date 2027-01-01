use super::*;
use koma_desktop::{
    flight::{Flight, Frame},
    theme::{ENTER_MS, EXIT_MS},
};
use std::{cell::RefCell, collections::HashMap, rc::Rc, time::Duration};
#[cfg(windows)]
use windows_sys::Win32::UI::WindowsAndMessaging::{
    SPI_GETCLIENTAREAANIMATION, SystemParametersInfoW,
};

#[cfg(windows)]
pub(super) fn enabled() -> bool {
    let mut active = 0i32;
    unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            (&mut active as *mut i32).cast(),
            0,
        ) != 0
            && active != 0
    }
}

#[cfg(target_os = "macos")]
pub(super) fn enabled() -> bool {
    let reduced = std::process::Command::new("/usr/bin/defaults")
        .args(["read", "com.apple.universalaccess", "reduceMotion"])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()
        .filter(|o| o.status.success())
        .is_some_and(|o| String::from_utf8_lossy(&o.stdout).trim() == "1");
    !reduced
}

#[derive(Default)]
pub(super) struct Covers {
    shown: Rc<RefCell<HashMap<String, Frame>>>,
    flying: Option<(Gallery, Flight)>,
    book_entered: Option<(String, Instant)>,
}

impl Covers {
    pub(super) fn drawn_again(&self) {
        self.shown.borrow_mut().clear();
    }

    pub(super) fn land(&mut self) {
        self.flying = None;
        self.book_entered = None;
    }

    /// Remembers where the first child of this box, a cover, stands in the window.
    pub(super) fn watch(&self, holder: Div, url: &str) -> Div {
        let (shown, url) = (self.shown.clone(), url.to_owned());
        holder.on_children_prepainted(move |covers, _, _| {
            if let Some(cover) = covers.first() {
                shown.borrow_mut().insert(
                    url.clone(),
                    Frame {
                        left: cover.left().into(),
                        top: cover.top().into(),
                        width: cover.size.width.into(),
                        height: cover.size.height.into(),
                    },
                );
            }
        })
    }
}

/// Computes `(opacity, offset_y)` for a staggered Book-hero entrance animation.
/// Returns `(1.0, 0.0)` when `elapsed` is `None` (reduced motion or settled).
pub(super) fn book_rise(
    elapsed: Option<f32>,
    delay_ms: f32,
    duration_ms: f32,
    pixels: f32,
) -> (f32, f32) {
    let Some(elapsed) = elapsed else {
        return (1.0, 0.0);
    };
    if elapsed <= delay_ms {
        return (0.0, pixels);
    }
    let t = ((elapsed - delay_ms) / duration_ms.max(1.0)).min(1.0);
    let eased = 1.0 - (1.0 - t).powi(3);
    (eased, pixels * (1.0 - eased))
}

impl Desk {
    fn gallery_motion(&self) -> bool {
        let count = match self.tab {
            0 => self.lib.entries.len(),
            3 => self.lib.transfers.len(),
            tab => self.shelves[tab].items.len(),
        };
        self.lib.maintenance.animate_gallery(self.motion, count)
    }

    /// Elapsed milliseconds since `url` became the active book view while its
    /// entrance animation is still running, or `None` when motion is off/settled.
    pub(super) fn book_enter(
        &mut self,
        url: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<f32> {
        if !self.gallery_motion() {
            self.covers.book_entered = None;
            return None;
        }
        let now = Instant::now();
        let started = match &self.covers.book_entered {
            Some((seen, started)) if seen == url => *started,
            _ => {
                self.covers.book_entered = Some((url.to_owned(), now));
                now
            }
        };
        let ms = now.saturating_duration_since(started).as_secs_f32() * 1000.0;
        if ms < 410.0 {
            self.animation_frame(w, cx);
            Some(ms)
        } else {
            None
        }
    }

    pub(super) fn lift(&mut self, g: &Gallery) {
        let now = Instant::now();
        let from = match self.covers.flying.take() {
            Some((book, flight)) if book.url == g.url => Some(flight.place(now)),
            _ => self.covers.shown.borrow().get(&g.url).copied(),
        };
        self.covers.drawn_again();
        self.covers.book_entered = None;
        if self.gallery_motion() {
            self.covers.flying = from.map(|from| (g.clone(), Flight::new(from)));
        }
    }

    pub(super) fn flying_cover(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (book, mut flight) = self.covers.flying.take()?;
        if !self.gallery_motion() {
            return None;
        }
        let landing = self.covers.shown.borrow().get(&book.url).copied();
        let (at, opacity) = flight.step(landing, Instant::now())?;
        let image = self.picture_at(&book, 0, at.width.max(at.height / 1.5))?;
        self.covers.flying = Some((book, flight));
        self.animation_frame(w, cx);
        let shadow = if self.theme().is_dark() {
            0x04060bb0
        } else {
            0x181c1766
        };
        Some(
            div()
                .absolute()
                .left(px(at.left))
                .top(px(at.top))
                .w(px(at.width))
                .h(px(at.height))
                .rounded(px(6.))
                .overflow_hidden()
                .shadow(vec![
                    BoxShadow::new(px(0.), px(14.), rgba(shadow).into()).blur_radius(px(28.)),
                ])
                .opacity(opacity.clamp(0., 1.))
                .child(img(image).size_full().object_fit(if self.lib.whole_covers {
                    ObjectFit::Contain
                } else {
                    ObjectFit::Cover
                }))
                .into_any_element(),
        )
    }

    pub(super) fn layer_opacity(&self, w: &mut Window, cx: &mut Context<Self>) -> f32 {
        if !self.motion {
            return if self.palette { 1. } else { 0. };
        }
        let elapsed = self.layer_start.elapsed();
        let duration = Duration::from_millis(if self.palette { ENTER_MS } else { EXIT_MS });
        if elapsed < duration {
            self.animation_frame(w, cx);
        }
        let fraction = (elapsed.as_secs_f32() / duration.as_secs_f32()).min(1.);
        if self.palette {
            fraction
        } else {
            1. - fraction
        }
    }
}
