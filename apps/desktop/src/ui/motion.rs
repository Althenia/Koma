use super::*;
use koma_desktop::theme::{COVER_MS, ENTER_MS, EXIT_MS};
use std::time::{Duration, Instant};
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

pub(super) struct Lift {
    image: Arc<Image>,
    started: Instant,
    from: Bounds<Pixels>,
    to: Bounds<Pixels>,
}

impl Lift {
    fn at(&self) -> (Bounds<Pixels>, f32) {
        let x = (self.started.elapsed().as_secs_f32() * 1000. / COVER_MS as f32).min(1.);
        let k = 1. - (1. - x).powi(3);
        let mix = |a: Pixels, b: Pixels| a + (b - a) * k;
        (
            Bounds::new(
                point(
                    mix(self.from.left(), self.to.left()),
                    mix(self.from.top(), self.to.top()),
                ),
                size(
                    mix(self.from.size.width, self.to.size.width),
                    mix(self.from.size.height, self.to.size.height),
                ),
            ),
            x,
        )
    }
}

impl Desk {
    pub(super) fn lift(&mut self, g: &Gallery, back: bool) {
        if !self.gallery_motion() {
            self.lift = None;
            return;
        }
        let Some(from) = self.cover_origin else {
            return;
        };
        let Some(image) = self.image(g, 0) else {
            return;
        };
        let width = (self.available * 0.27).clamp(128., 240.);
        let to = Bounds::new(
            point(px(self.rail_width() + self.margin()), px(self.top() + 48.)),
            size(px(width), px(width * 1.5)),
        );
        let (from, to) = if back { (to, from) } else { (from, to) };
        let from = self.lift.take().map_or(from, |lift| lift.at().0);
        self.lift = Some(Lift {
            image,
            started: Instant::now(),
            from,
            to,
        });
    }
    pub(super) fn flying_cover(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let lift = self.lift.as_ref()?;
        let (rect, time) = lift.at();
        if time >= 1. || !self.gallery_motion() {
            self.lift = None;
            return None;
        }
        self.animation_frame(w, cx);
        Some(
            div()
                .absolute()
                .left(rect.left())
                .top(rect.top())
                .w(rect.size.width)
                .h(rect.size.height)
                .opacity(((1. - time) * 5.).min(1.))
                .child(
                    img(lift.image.clone())
                        .size_full()
                        .object_fit(ObjectFit::Contain),
                )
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
