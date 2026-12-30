//! The motion and shape of a page flip, apart from drawing.

/// How quickly a sheet settles, in radians per second of a critically damped spring.
const SPRING: f32 = 12.;
/// The push a bounce gets, in leaf widths per second, and the most it may gather.
const KICK: f32 = 1.1;
const MOST: f32 = 2.5;

fn spring(at: &mut f32, velocity: &mut f32, target: f32, seconds: f32) -> bool {
    let steps = (seconds * 240.).ceil().max(1.);
    let h = seconds / steps;
    for _ in 0..steps as usize {
        *velocity += (SPRING * SPRING * (target - *at) - 2. * SPRING * *velocity) * h;
        *at += *velocity * h;
    }
    if (*at - target).abs() < 0.0008 && velocity.abs() < 0.004 {
        *at = target;
        *velocity = 0.;
        return false;
    }
    true
}

/// A sheet turning between two neighbouring screens. `at` runs from 0, the earlier screen, to 1,
/// the later one, so turning back plays the same flip in reverse.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Turn {
    pub earlier: usize,
    pub later: usize,
    pub at: f32,
    pub target: f32,
    pub held: bool,
    velocity: f32,
    origin: f32,
}

impl Turn {
    fn new(earlier: usize, later: usize, at: f32, target: f32, held: bool) -> Self {
        Self {
            earlier,
            later,
            at,
            target,
            held,
            velocity: 0.,
            origin: at,
        }
    }
    pub fn forward(earlier: usize, later: usize) -> Self {
        Self::new(earlier, later, 0., 1., false)
    }
    pub fn backward(earlier: usize, later: usize) -> Self {
        Self::new(earlier, later, 1., 0., false)
    }
    /// A sheet held by the pointer, still lying where it started.
    pub fn grab(earlier: usize, later: usize, forward: bool) -> Self {
        let at = if forward { 0. } else { 1. };
        Self::new(earlier, later, at, at, true)
    }
    /// Follows the pointer: `fraction` is how far across the leaf it has pulled.
    pub fn pull(&mut self, fraction: f32) {
        let fraction = fraction.clamp(0., 1.);
        self.at = if self.origin == 0. {
            fraction
        } else {
            1. - fraction
        };
    }
    /// Lets go. Half way or more finishes the turn; less springs back.
    pub fn release(&mut self) {
        self.held = false;
        self.target = if (self.at - self.origin).abs() >= 0.5 {
            1. - self.origin
        } else {
            self.origin
        };
    }
    pub fn cancel(&mut self) {
        self.held = false;
        self.target = self.origin;
    }
    pub fn reverse(&mut self) {
        self.target = 1. - self.target;
    }
    /// Moves the sheet on. Returns whether it is still moving.
    pub fn step(&mut self, seconds: f32) -> bool {
        if self.held {
            return false;
        }
        spring(&mut self.at, &mut self.velocity, self.target, seconds)
    }
    /// The first page of the screen the sheet is heading for.
    pub fn page(&self) -> usize {
        if self.target >= 0.5 {
            self.later
        } else {
            self.earlier
        }
    }
}

/// The small give at the first or last page, in leaf widths. Positive leans forward.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Bounce {
    offset: f32,
    velocity: f32,
}

impl Bounce {
    pub fn kick(&mut self, forward: bool) {
        let push = if forward { KICK } else { -KICK };
        self.velocity = (self.velocity + push).clamp(-MOST, MOST);
    }
    pub fn step(&mut self, seconds: f32) -> bool {
        if self.offset == 0. && self.velocity == 0. {
            return false;
        }
        spring(&mut self.offset, &mut self.velocity, 0., seconds)
    }
    pub fn offset(&self) -> f32 {
        self.offset
    }
}

/// Where a leaf stands at one moment of a flip, along the reading line. The leaf runs from its
/// `spine` to the turning `edge`; either may be the larger number. The fold moves from the edge
/// to the spine, and the part beyond the fold lies turned over on the page side, foreshortened.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Curl {
    pub spine: f32,
    pub edge: f32,
    pub fold: f32,
    /// The outer end of the turned-over part.
    pub flap_edge: f32,
    /// How much narrower the back looks than it is.
    pub scale: f32,
    /// How dark the crease is, from 0 lying flat to 1 halfway.
    pub shade: f32,
    back_offset: f32,
}

impl Curl {
    pub fn new(spine: f32, edge: f32, at: f32) -> Self {
        let at = at.clamp(0., 1.);
        let fold = edge + (spine - edge) * at;
        let scale = 0.78 + 0.22 * at.powi(3);
        let flap_edge = fold - scale * (edge - fold);
        Self {
            spine,
            edge,
            fold,
            flap_edge,
            scale,
            shade: (std::f32::consts::PI * at).sin().max(0.).powf(0.45).min(1.),
            back_offset: (1. + scale) * fold - 2. * spine * scale,
        }
    }
    /// Where a point of the screen the sheet lands on shows while it turns. That screen lies
    /// on the other side of the spine.
    pub fn back(&self, x: f32) -> f32 {
        self.back_offset + self.scale * x
    }
    /// The part of the leaf still lying flat.
    pub fn kept(&self) -> (f32, f32) {
        (self.spine, self.fold)
    }
    /// The part of the screen below the leaf that is uncovered.
    pub fn revealed(&self) -> (f32, f32) {
        (self.fold, self.edge)
    }
    /// The part of the screen the turned-over leaf covers.
    pub fn flap(&self) -> (f32, f32) {
        (self.flap_edge, self.fold)
    }
}
