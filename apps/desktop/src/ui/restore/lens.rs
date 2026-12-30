//! Where a page sits in the comparison view. The original, the result and the mask share one
//! transform, so panning or zooming moves all three together and a point under the pointer
//! names the same source pixel in each.

/// How large the page is drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Zoom {
    /// The whole page fits the stage.
    Fit,
    /// One source pixel per device pixel.
    Actual,
    /// Logical pixels per source pixel.
    Scale(f32),
}

/// The smallest and largest scale, in logical pixels per source pixel.
pub const SMALLEST: f32 = 0.05;
pub const LARGEST: f32 = 16.;

/// The view of one page: zoom, pan from the centre and the split between original and result.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lens {
    pub zoom: Zoom,
    /// Offset of the page centre from the stage centre, in logical pixels.
    pub pan: (f32, f32),
    /// The split line as a fraction of the stage width, from 0 (all result) to 1 (all original).
    pub split: f32,
}

impl Default for Lens {
    fn default() -> Self {
        Self {
            zoom: Zoom::Fit,
            pan: (0., 0.),
            split: 0.5,
        }
    }
}

/// A rectangle in logical pixels relative to the stage.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placed {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

fn valid(image: (u32, u32), stage: (f32, f32)) -> bool {
    image.0 > 0 && image.1 > 0 && stage.0 > 0. && stage.1 > 0.
}

impl Lens {
    /// Logical pixels per source pixel. `density` is device pixels per logical pixel.
    pub fn scale(&self, image: (u32, u32), stage: (f32, f32), density: f32) -> f32 {
        if !valid(image, stage) {
            return 1.;
        }
        let scale = match self.zoom {
            Zoom::Fit => (stage.0 / image.0 as f32).min(stage.1 / image.1 as f32),
            Zoom::Actual => 1. / density.max(0.25),
            Zoom::Scale(scale) => scale,
        };
        scale.clamp(SMALLEST, LARGEST)
    }

    /// Where the page is drawn. A page smaller than the stage stays centred on that axis;
    /// a larger one can be panned until its edge meets the stage edge.
    pub fn place(&self, image: (u32, u32), stage: (f32, f32), density: f32) -> Placed {
        let scale = self.scale(image, stage, density);
        let (width, height) = (image.0 as f32 * scale, image.1 as f32 * scale);
        let (px, py) = clamp_pan(self.pan, (width, height), stage);
        Placed {
            x: (stage.0 - width) / 2. + px,
            y: (stage.1 - height) / 2. + py,
            width,
            height,
        }
    }

    /// Moves the page by a pointer drag or an arrow key.
    pub fn pan_by(
        &mut self,
        delta: (f32, f32),
        image: (u32, u32),
        stage: (f32, f32),
        density: f32,
    ) {
        let placed = self.place(image, stage, density);
        self.pan = clamp_pan(
            (self.pan.0 + delta.0, self.pan.1 + delta.1),
            (placed.width, placed.height),
            stage,
        );
    }

    /// Zooms by `factor` and keeps the source pixel under `at` (stage coordinates) in place.
    pub fn zoom_at(
        &mut self,
        factor: f32,
        at: (f32, f32),
        image: (u32, u32),
        stage: (f32, f32),
        density: f32,
    ) {
        if !valid(image, stage) || !factor.is_finite() || factor <= 0. {
            return;
        }
        let before = self.place(image, stage, density);
        let old = self.scale(image, stage, density);
        let new = (old * factor).clamp(SMALLEST, LARGEST);
        let source = ((at.0 - before.x) / old, (at.1 - before.y) / old);
        self.zoom = Zoom::Scale(new);
        let (width, height) = (image.0 as f32 * new, image.1 as f32 * new);
        // The page's top left must land at `at - source * new`.
        let x = at.0 - source.0 * new;
        let y = at.1 - source.1 * new;
        let wanted = (x - (stage.0 - width) / 2., y - (stage.1 - height) / 2.);
        self.pan = clamp_pan(wanted, (width, height), stage);
    }

    /// Fit or actual pixels, starting from the centre.
    pub fn set(&mut self, zoom: Zoom) {
        self.zoom = zoom;
        self.pan = (0., 0.);
    }

    /// The source pixel under a stage point, or `None` off the page.
    pub fn to_source(
        &self,
        at: (f32, f32),
        image: (u32, u32),
        stage: (f32, f32),
        density: f32,
    ) -> Option<(u32, u32)> {
        if !valid(image, stage) {
            return None;
        }
        let placed = self.place(image, stage, density);
        let scale = self.scale(image, stage, density);
        let x = (at.0 - placed.x) / scale;
        let y = (at.1 - placed.y) / scale;
        (x >= 0. && y >= 0. && x < image.0 as f32 && y < image.1 as f32)
            .then_some((x as u32, y as u32))
    }

    /// The stage x of the split line.
    pub fn split_at(&self, stage: (f32, f32)) -> f32 {
        self.split.clamp(0., 1.) * stage.0
    }

    /// Moves the split line to a stage x.
    pub fn drag_split(&mut self, x: f32, stage: (f32, f32)) {
        if stage.0 > 0. {
            self.split = (x / stage.0).clamp(0., 1.);
        }
    }

    /// Moves the split line by a keyboard step, a twentieth of the stage.
    pub fn nudge_split(&mut self, steps: i32) {
        self.split = (self.split + steps as f32 * 0.05).clamp(0., 1.);
    }

    /// A brush of `logical` pixels on screen as a radius in source pixels, at least one.
    pub fn brush(&self, logical: f32, image: (u32, u32), stage: (f32, f32), density: f32) -> u32 {
        (logical / self.scale(image, stage, density))
            .round()
            .max(1.) as u32
    }

    /// The zoom shown to a person, as a whole percentage of actual pixels.
    pub fn percent(&self, image: (u32, u32), stage: (f32, f32), density: f32) -> u32 {
        (self.scale(image, stage, density) * density * 100.).round() as u32
    }
}

fn clamp_pan(pan: (f32, f32), size: (f32, f32), stage: (f32, f32)) -> (f32, f32) {
    let limit = |page: f32, room: f32| ((page - room) / 2.).max(0.);
    let (lx, ly) = (limit(size.0, stage.0), limit(size.1, stage.1));
    (pan.0.clamp(-lx, lx), pan.1.clamp(-ly, ly))
}

/// Hands out tickets for work whose answer may arrive after the person has moved on. Only the
/// newest ticket is current, so a late result for another page, book or recipe is dropped.
#[derive(Clone, Debug, Default)]
pub struct Tickets {
    epoch: u64,
    wanted: Option<(String, usize, String)>,
}

/// What a request was for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ticket {
    epoch: u64,
    pub book: String,
    pub page: usize,
    pub recipe: String,
}

impl Tickets {
    /// Starts asking for `page` of `book` with the recipe digest `recipe`.
    pub fn begin(&mut self, book: &str, page: usize, recipe: &str) -> Ticket {
        self.epoch = self.epoch.wrapping_add(1);
        self.wanted = Some((book.to_owned(), page, recipe.to_owned()));
        Ticket {
            epoch: self.epoch,
            book: book.to_owned(),
            page,
            recipe: recipe.to_owned(),
        }
    }
    /// Whether an answer for `ticket` may still be shown.
    pub fn current(&self, ticket: &Ticket) -> bool {
        ticket.epoch == self.epoch
            && self.wanted.as_ref().is_some_and(|(b, p, r)| {
                *b == ticket.book && *p == ticket.page && *r == ticket.recipe
            })
    }
    /// Navigation, a recipe change or leaving the book: nothing asked so far is current.
    pub fn forget(&mut self) {
        self.epoch = self.epoch.wrapping_add(1);
        self.wanted = None;
    }
}
