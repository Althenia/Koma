use crate::theme::COVER_MS;
use std::time::Instant;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
}

impl Frame {
    fn mix(self, to: Self, share: f32) -> Self {
        let mix = |a: f32, b: f32| a + (b - a) * share;
        Self {
            left: mix(self.left, to.left),
            top: mix(self.top, to.top),
            width: mix(self.width, to.width),
            height: mix(self.height, to.height),
        }
    }

    fn near(self, to: Self) -> bool {
        [
            self.left - to.left,
            self.top - to.top,
            self.width - to.width,
            self.height - to.height,
        ]
        .iter()
        .all(|distance| distance.abs() < 1.)
    }
}

/// A cover on its way between two places of the wall. The place it lands on is
/// known only after the wall was drawn with the book opened or closed.
pub struct Flight {
    from: Frame,
    path: Option<(Frame, Instant)>,
    waited: bool,
}

impl Flight {
    pub fn new(from: Frame) -> Self {
        Self {
            from,
            path: None,
            waited: false,
        }
    }

    /// Where the cover is now and how opaque it is, or nothing once it is over.
    pub fn step(&mut self, landing: Option<Frame>, now: Instant) -> Option<(Frame, f32)> {
        let Some((to, started)) = self.path else {
            match landing {
                Some(to) if self.from.near(to) => return None,
                Some(to) => self.path = Some((to, now)),
                None if self.waited => return None,
                None => self.waited = true,
            }
            return Some((self.from, 1.));
        };
        let time = share(started, now);
        (time < 1.).then(|| {
            let eased = 1. - (1. - time).powi(3);
            (self.from.mix(to, eased), ((1. - time) * 5.).min(1.))
        })
    }

    pub fn place(&self, now: Instant) -> Frame {
        self.path.map_or(self.from, |(to, started)| {
            self.from.mix(to, 1. - (1. - share(started, now)).powi(3))
        })
    }
}

fn share(started: Instant, now: Instant) -> f32 {
    (now.saturating_duration_since(started).as_secs_f32() * 1000. / COVER_MS as f32).min(1.)
}
