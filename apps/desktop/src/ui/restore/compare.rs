//! The comparison view: original and result under one lens with a draggable split, the mask
//! over them and the tools to correct it, versions of the page, and accept, discard, export.

use super::*;
use koma_desktop::restore::pipeline::Variant;
use koma_desktop::restore_lens::{Lens, Ticket, Zoom};
use koma_restore::{Censor, ExportTarget, JobState, MaskEdit, PageMasks, Region, Review, Shape};
use std::{cell::Cell, rc::Rc, sync::mpsc};

const HEADER: f32 = 56.;
const STRIP: f32 = 56.;
const SIDE: f32 = 280.;
const FOOTER: f32 = 64.;
/// Overlays are drawn at most this many pixels on their long side.
const OVERLAY: u32 = 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Tool {
    Move,
    Add,
    Erase,
    Exclude,
}

#[derive(Clone, Copy, Debug)]
enum Drag {
    Pan(Point<Pixels>),
    Split,
    Paint,
}

enum Decensor {
    Submitting(mpsc::Receiver<Result<u64, Failure>>),
    Queued(u64),
}

pub(in crate::ui) struct Compare {
    book: Gallery,
    page: usize,
    lens: Lens,
    variants: Vec<Variant>,
    chosen: usize,
    result: Option<Arc<Image>>,
    result_ticket: Option<Ticket>,
    original_only: bool,
    held: bool,
    mask_shown: bool,
    tool: Tool,
    brush: f32,
    masks: Option<PageMasks>,
    overlay: Option<Arc<Image>>,
    overlay_epoch: u64,
    stroke: Vec<(u32, u32)>,
    drag: Option<Drag>,
    seed: u64,
    decensor: Option<Decensor>,
    /// Stage origin and size in window pixels, measured as it is painted.
    stage: Rc<Cell<(f32, f32, f32, f32)>>,
    message: String,
    exporting: bool,
}

impl Compare {
    fn variant(&self) -> Option<&Variant> {
        self.variants.get(self.chosen)
    }
    fn stage_size(&self) -> (f32, f32) {
        let (_, _, w, h) = self.stage.get();
        (w.max(1.), h.max(1.))
    }
    fn local(&self, at: Point<Pixels>) -> (f32, f32) {
        let (x, y, _, _) = self.stage.get();
        (f32::from(at.x) - x, f32::from(at.y) - y)
    }
}

fn new_seed() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(1, |d| d.subsec_nanos() as u64 * 2_654_435_761 % 1_000_000)
        .max(1)
}

/// Paints the accepted mask in amber and uncertain regions lighter, scaled down for drawing.
fn overlay_png(masks: &PageMasks) -> Option<Vec<u8>> {
    let (w, h) = (masks.width, masks.height);
    if w == 0 || h == 0 {
        return None;
    }
    let step = (w.max(h).div_ceil(OVERLAY)).max(1);
    let (ow, oh) = (w.div_ceil(step), h.div_ceil(step));
    let accepted = masks.accepted();
    let pending: Vec<Region> = masks.pending();
    let mut pixels = vec![0u8; (ow * oh * 4) as usize];
    for y in 0..oh {
        for x in 0..ow {
            let (sx, sy) = (x * step, y * step);
            let i = ((y * ow + x) * 4) as usize;
            if accepted.get(sx, sy) {
                pixels[i..i + 4].copy_from_slice(&[0xf6, 0xc3, 0x6b, 0x80]);
            } else if pending.iter().any(|r| r.mask.get(sx, sy)) {
                pixels[i..i + 4].copy_from_slice(&[0x9c, 0xc5, 0xe8, 0x5c]);
            }
        }
    }
    let mut out = Vec::new();
    ::image::codecs::png::PngEncoder::new(&mut out)
        .write_image(&pixels, ow, oh, ::image::ExtendedColorType::Rgba8)
        .ok()?;
    Some(out)
}
use ::image::ImageEncoder as _;

impl Desk {
    /// Opens the comparison view on a page of the open book.
    pub(in crate::ui) fn open_compare(&mut self, page: usize, cx: &mut Context<Self>) {
        let Some(g) = self.active.clone() else {
            return;
        };
        self.restore.engine.wake();
        let variants = self.restore.engine.variants(&g.url, page);
        let masks = self.restore.engine.masks(&g.url, page);
        let chosen = variants.iter().position(|v| v.accepted).unwrap_or(0);
        let seed = variants.get(chosen).map_or_else(new_seed, |v| v.seed);
        self.restore.compare = Some(Compare {
            book: g,
            page,
            lens: Lens::default(),
            variants,
            chosen,
            result: None,
            result_ticket: None,
            original_only: false,
            held: false,
            mask_shown: masks.is_some(),
            tool: Tool::Move,
            brush: 24.,
            masks,
            overlay: None,
            overlay_epoch: 0,
            stroke: vec![],
            drag: None,
            seed,
            decensor: None,
            stage: Rc::new(Cell::new((STRIP, HEADER, 1., 1.))),
            message: String::new(),
            exporting: false,
        });
        self.reader.toggle_controls(true);
        self.load_variant(cx);
        self.redraw_overlay(cx);
    }

    /// From AI: open the page belonging to this batch, not another result in the book.
    pub(super) fn compare_book(
        &mut self,
        url: &str,
        page: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(g) = self.lib.entries.iter().find(|g| g.url == url).cloned() else {
            self.status = "This book is not in your library.".into();
            return;
        };
        if page > g.pages || !on_device(self, &g) {
            self.status =
                "Download this book first. Only pages on this device are enhanced.".into();
            return;
        }
        self.open_book_at(&g, w, cx);
        self.show(g, page);
        self.open_compare(page, cx);
    }

    pub(super) fn close_compare(&mut self, cx: &mut App) {
        if let Some(c) = self.restore.compare.take() {
            for image in [c.result, c.overlay].into_iter().flatten() {
                ImageSource::Image(image).remove_asset(cx);
            }
        }
    }

    fn load_variant(&mut self, cx: &mut Context<Self>) {
        let Some(c) = self.restore.compare.as_mut() else {
            return;
        };
        if let Some(old) = c.result.take() {
            ImageSource::Image(old).remove_asset(cx);
        }
        c.result_ticket = None;
        let Some(variant) = c.variant().cloned() else {
            return;
        };
        let ticket = self.restore.tickets.begin(&c.book.url, c.page, &variant.id);
        c.result_ticket = Some(ticket.clone());
        let task = cx.background_spawn(async move { std::fs::read(&variant.path) });
        cx.spawn(async move |view, cx| {
            let bytes = task.await;
            let _ = view.update(cx, |s, cx| {
                let Some(c) = s
                    .restore
                    .compare
                    .as_mut()
                    .filter(|c| c.result_ticket.as_ref() == Some(&ticket))
                else {
                    return;
                };
                match bytes {
                    Ok(bytes) => {
                        c.result = Some(Arc::new(Image::from_bytes(ImageFormat::Png, bytes)))
                    }
                    Err(_) => c.message = "The result file is missing. Run the page again.".into(),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn redraw_overlay(&mut self, cx: &mut Context<Self>) {
        let Some(c) = self.restore.compare.as_mut() else {
            return;
        };
        let Some(masks) = c.masks.clone() else {
            return;
        };
        c.overlay_epoch += 1;
        let epoch = c.overlay_epoch;
        let task = cx.background_spawn(async move { overlay_png(&masks) });
        cx.spawn(async move |view, cx| {
            let png = task.await;
            let _ = view.update(cx, |s, cx| {
                let Some(c) = s
                    .restore
                    .compare
                    .as_mut()
                    .filter(|c| c.overlay_epoch == epoch)
                else {
                    return;
                };
                if let Some(old) = c.overlay.take() {
                    ImageSource::Image(old).remove_asset(cx);
                }
                c.overlay = png.map(|bytes| Arc::new(Image::from_bytes(ImageFormat::Png, bytes)));
                cx.notify();
            });
        })
        .detach();
    }

    fn compare_size(&self) -> Option<(u32, u32)> {
        let c = self.restore.compare.as_ref()?;
        self.image_size(&c.book, c.page)
    }

    fn edit_mask(&mut self, edit: MaskEdit, cx: &mut Context<Self>) {
        let Some(c) = self.restore.compare.as_mut() else {
            return;
        };
        let Some(masks) = c.masks.as_mut() else {
            c.message = "Find censored areas on this page first, then correct the mask.".into();
            return;
        };
        if masks.edit(edit) {
            if c.decensor.is_none() {
                c.message.clear();
            }
            c.mask_shown = true;
            let (book, page, masks) = (c.book.url.clone(), c.page, masks.clone());
            self.restore
                .engine
                .send(Request::SaveMasks { book, page, masks });
            self.redraw_overlay(cx);
        }
    }

    fn undo_mask(&mut self, redo: bool, cx: &mut Context<Self>) {
        let Some(c) = self.restore.compare.as_mut() else {
            return;
        };
        let Some(masks) = c.masks.as_mut() else {
            return;
        };
        let changed = if redo { masks.redo() } else { masks.undo() };
        if changed {
            let (book, page, masks) = (c.book.url.clone(), c.page, masks.clone());
            self.restore
                .engine
                .send(Request::SaveMasks { book, page, masks });
            self.redraw_overlay(cx);
        }
    }

    /// The region under a source pixel switches between left out and taken in.
    fn toggle_region(&mut self, at: (u32, u32), cx: &mut Context<Self>) {
        let Some(region) = self
            .restore
            .compare
            .as_ref()
            .and_then(|c| c.masks.as_ref())
            .and_then(|m| {
                m.regions()
                    .into_iter()
                    .find(|r| r.bounds.contains(at.0, at.1))
            })
        else {
            return;
        };
        let edit = if region.accepted() {
            MaskEdit::Exclude(region.id)
        } else {
            MaskEdit::Include(region.id)
        };
        self.edit_mask(edit, cx);
    }

    fn rerun(&mut self, cx: &mut Context<Self>) {
        let blocked = (self.restore.engine.snapshot.blocker.as_ref()).map(|f| self.fault_text(f));
        let Some(c) = self.restore.compare.as_mut() else {
            return;
        };
        if let Some(pending) = &c.decensor {
            let snap = &self.restore.engine.snapshot;
            if matches!(pending, Decensor::Queued(_)) && !snap.ready_for(&[Feature::DiffusionCream])
            {
                self.restore.wanted = vec![Feature::DiffusionCream];
                self.restore.setup_open = true;
                if matches!(
                    snap.setup,
                    engine::SetupView::NotInstalled | engine::SetupView::Ready
                ) {
                    self.restore
                        .engine
                        .send(Request::Provision(vec![Feature::DiffusionCream]));
                }
                cx.notify();
            }
            return;
        }
        cx.notify();
        let Some(masks) = c.masks.clone() else {
            c.message = "Find censored areas on this page first, then correct the mask.".into();
            return;
        };
        if let Some(text) = blocked {
            c.message = text;
            return;
        }
        if masks.nothing_accepted() {
            c.message = "The mask is empty, so nothing is rebuilt. Add an area first.".into();
            return;
        }
        // The editor already has a detection. Don't redetect or apply book-wide filters.
        let recipe = Recipe::decensor(c.seed);
        let (book, page) = (c.book.clone(), c.page);
        let (reply, received) = mpsc::channel();
        c.decensor = Some(Decensor::Submitting(received));
        c.message = "Generating a preview from the mask…".into();
        self.restore.engine.send(Request::Rerun {
            book,
            page,
            masks,
            recipe,
            reply,
        });
    }

    /// Follow only the request made in this editor, including an already cached result.
    pub(super) fn refresh_decensor(&mut self, cx: &mut Context<Self>) {
        let Some(c) = self.restore.compare.as_mut() else {
            return;
        };
        let job = match c.decensor.as_ref() {
            None => return,
            Some(Decensor::Submitting(rx)) => match rx.try_recv() {
                Ok(Ok(id)) => {
                    c.decensor = Some(Decensor::Queued(id));
                    if !self
                        .restore
                        .engine
                        .snapshot
                        .ready_for(&[Feature::DiffusionCream])
                        && matches!(self.restore.engine.job_state(id), Some(JobState::Queued))
                    {
                        self.restore.wanted = vec![Feature::DiffusionCream];
                        self.restore.setup_open = true;
                        cx.notify();
                    }
                    id
                }
                Err(mpsc::TryRecvError::Empty) => return,
                failed => {
                    let failure = match failed {
                        Ok(Err(failure)) => failure,
                        _ => Failure::WorkerStopped,
                    };
                    c.decensor = None;
                    c.message = if failure == Failure::SourceChanged {
                        "The page changed. Find censored areas again.".into()
                    } else {
                        failure_text(failure).into()
                    };
                    cx.notify();
                    return;
                }
            },
            Some(Decensor::Queued(id)) => *id,
        };
        match self.restore.engine.job_state(job) {
            Some(JobState::Queued) if self.restore.engine.snapshot.blocker.is_some() => {
                c.message = failure_text(Failure::Unsupported).into();
            }
            Some(JobState::Queued | JobState::Running { .. } | JobState::Paused) => return,
            Some(JobState::Done { variant }) => {
                let versions = self.restore.engine.variants(&c.book.url, c.page);
                if let Some(index) = versions.iter().position(|v| v.id == variant) {
                    c.variants = versions;
                    c.chosen = index;
                    c.original_only = false;
                    c.mask_shown = false;
                    c.message.clear();
                    c.decensor = None;
                    self.load_variant(cx);
                    cx.notify();
                    return;
                }
                c.message = "The result file is missing. Run the page again.".into();
            }
            Some(JobState::Failed { error }) => {
                c.message =
                    failure_text(Failure::from_code(&error).unwrap_or(Failure::ModelOutput)).into();
            }
            Some(JobState::Cancelled) => c.message = "Stopped".into(),
            _ => c.message = failure_text(Failure::ModelOutput).into(),
        }
        c.decensor = None;
        cx.notify();
    }

    fn accept_variant(&mut self, cx: &mut Context<Self>) {
        let Some(c) = self.restore.compare.as_mut() else {
            return;
        };
        let Some(id) = c.variant().map(|v| v.id.clone()) else {
            return;
        };
        for v in &mut c.variants {
            v.accepted = v.id == id;
        }
        c.message = "Accepted. The reader shows this version of the page.".into();
        let book = c.book.url.clone();
        self.restore.engine.send(Request::Accept(id));
        self.restore.shown.remove(&(book.clone(), c.page));
        self.show_enhanced(&book, true, cx);
    }

    fn discard_variant(&mut self, cx: &mut Context<Self>) {
        let Some(c) = self.restore.compare.as_mut() else {
            return;
        };
        if c.variants.is_empty() {
            return;
        }
        let gone = c.variants.remove(c.chosen);
        c.chosen = c.chosen.min(c.variants.len().saturating_sub(1));
        c.message = "Discarded. The original page is unchanged.".into();
        let key = (c.book.url.clone(), c.page);
        self.restore.engine.send(Request::Discard(gone.id));
        self.restore.shown.remove(&key);
        self.load_variant(cx);
    }

    /// Writes the book in reading order, each page as its accepted result or its original,
    /// to a new folder or CBZ. Nothing is re-encoded and nothing existing is replaced.
    fn export_book(&mut self, cbz: bool, cx: &mut Context<Self>) {
        let Some(book) = self
            .restore
            .compare
            .as_ref()
            .filter(|c| !c.exporting)
            .map(|c| c.book.clone())
        else {
            return;
        };
        let Some(pipeline) = self.restore.engine.exporter() else {
            return;
        };
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(self.tr("Choose where to export").into()),
        });
        let Some(c) = self.restore.compare.as_mut() else {
            return;
        };
        c.exporting = true;
        c.message.clear();
        let name = plan::export_name(&book.title);
        cx.spawn(async move |view, cx| {
            let place = match picker.await {
                Ok(Ok(Some(mut paths))) if paths.len() == 1 => paths.remove(0),
                _ => {
                    let _ = view.update(cx, |s, cx| {
                        if let Some(c) = s.restore.compare.as_mut() {
                            c.exporting = false;
                        }
                        cx.notify();
                    });
                    return;
                }
            };
            let target = if cbz {
                ExportTarget::Cbz(place.join(format!("{name} (enhanced).cbz")))
            } else {
                ExportTarget::Folder(place.join(format!("{name} (enhanced)")))
            };
            let work =
                cx.background_spawn(async move { pipeline.export(&book.url, book.pages, &target) });
            let report = work.await;
            let _ = view.update(cx, |s, cx| {
                let message = match report {
                    Ok(r) => s
                        .tr("Exported {n} pages, {restored} enhanced, to {path}.")
                        .replace("{n}", &r.pages.to_string())
                        .replace("{restored}", &r.restored.to_string())
                        .replace("{path}", &r.path.display().to_string()),
                    Err(koma_restore::Error::Exists(_)) => {
                        "An export with this name is already there. Nothing was replaced.".into()
                    }
                    Err(_) => "Export stopped. Nothing half-written was left behind.".into(),
                };
                if let Some(c) = s.restore.compare.as_mut() {
                    c.exporting = false;
                    c.message = message;
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn compare_page(&mut self, delta: isize, cx: &mut Context<Self>) {
        let Some(c) = self.restore.compare.as_ref() else {
            return;
        };
        let page = (c.page as isize + delta).clamp(1, c.book.pages.max(1) as isize) as usize;
        if page == c.page {
            return;
        }
        let lens = c.lens;
        if let Some(g) = self.active.clone() {
            self.show(g, page);
        }
        self.close_compare(cx);
        self.open_compare(page, cx);
        if let Some(c) = self.restore.compare.as_mut() {
            c.lens = lens;
        }
    }

    /// Keys of the comparison view. Returns whether the key was used.
    pub(in crate::ui) fn compare_key(&mut self, e: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        if self.restore.compare.is_none() || self.restore.setup_open {
            return false;
        }
        let key = e.keystroke.key.as_str();
        let m = e.keystroke.modifiers;
        let primary = m.control || m.platform;
        let size = self.compare_size().unwrap_or((1, 1));
        let density = self.media.scale.max(1.);
        let Some(c) = self.restore.compare.as_mut() else {
            return false;
        };
        let stage = c.stage_size();
        let centre = (stage.0 / 2., stage.1 / 2.);
        match key {
            "z" if primary => {
                self.undo_mask(m.shift, cx);
                return true;
            }
            "left" if m.shift => c.lens.nudge_split(-1),
            "right" if m.shift => c.lens.nudge_split(1),
            "left" | "right" | "up" | "down" if m.alt => {
                let d = match key {
                    "left" => (48., 0.),
                    "right" => (-48., 0.),
                    "up" => (0., 48.),
                    _ => (0., -48.),
                };
                c.lens.pan_by(d, size, stage, density);
            }
            "left" | "pageup" => {
                self.compare_page(-1, cx);
                return true;
            }
            "right" | "pagedown" => {
                self.compare_page(1, cx);
                return true;
            }
            "f" | "0" => c.lens.set(Zoom::Fit),
            "1" => c.lens.set(Zoom::Actual),
            "=" | "+" => c.lens.zoom_at(1.25, centre, size, stage, density),
            "-" => c.lens.zoom_at(0.8, centre, size, stage, density),
            "o" => c.original_only = !c.original_only,
            "space" if !e.is_held => c.held = true,
            "m" => c.mask_shown = !c.mask_shown,
            "h" | "v" => c.tool = Tool::Move,
            "a" => c.tool = Tool::Add,
            "e" => c.tool = Tool::Erase,
            "x" => c.tool = Tool::Exclude,
            "[" => c.brush = (c.brush / 1.25).max(4.),
            "]" => c.brush = (c.brush * 1.25).min(160.),
            "g" => {
                let px = (c.brush / 4.).max(2.) as u32;
                self.edit_mask(MaskEdit::Expand(px), cx);
                return true;
            }
            "r" if !e.is_held => {
                self.rerun(cx);
                return true;
            }
            "enter" => {
                self.accept_variant(cx);
                return true;
            }
            "escape" => {
                self.close_compare(cx);
            }
            _ => return false,
        }
        cx.notify();
        true
    }

    /// Space shows the original only while it is held.
    pub(in crate::ui) fn compare_key_up(&mut self, key: &str) -> bool {
        match self.restore.compare.as_mut() {
            Some(c) if key == "space" && c.held => {
                c.held = false;
                true
            }
            _ => false,
        }
    }

    fn compare_press(&mut self, e: &MouseDownEvent, cx: &mut Context<Self>) {
        let size = self.compare_size();
        let density = self.media.scale.max(1.);
        let Some(c) = self.restore.compare.as_mut() else {
            return;
        };
        let at = c.local(e.position);
        let stage = c.stage_size();
        let split = c.lens.split_at(stage);
        if !c.original_only && (at.0 - split).abs() <= 10. {
            c.drag = Some(Drag::Split);
            return;
        }
        let Some(size) = size else {
            c.drag = Some(Drag::Pan(e.position));
            return;
        };
        let source = c.lens.to_source(at, size, stage, density);
        match (c.tool, source) {
            (Tool::Add | Tool::Erase, Some(p)) if c.masks.is_some() => {
                c.stroke = vec![p];
                c.drag = Some(Drag::Paint);
            }
            (Tool::Exclude, Some(p)) => self.toggle_region(p, cx),
            _ => c.drag = Some(Drag::Pan(e.position)),
        }
        cx.notify();
    }

    fn compare_move(&mut self, e: &MouseMoveEvent, cx: &mut Context<Self>) {
        let size = self.compare_size().unwrap_or((1, 1));
        let density = self.media.scale.max(1.);
        let Some(c) = self.restore.compare.as_mut() else {
            return;
        };
        if !e.dragging() {
            c.drag = None;
            return;
        }
        let stage = c.stage_size();
        match c.drag {
            Some(Drag::Split) => {
                let x = c.local(e.position).0;
                c.lens.drag_split(x, stage);
            }
            Some(Drag::Pan(last)) => {
                let d = e.position - last;
                c.lens
                    .pan_by((f32::from(d.x), f32::from(d.y)), size, stage, density);
                c.drag = Some(Drag::Pan(e.position));
            }
            Some(Drag::Paint) => {
                if let Some(p) = c.lens.to_source(c.local(e.position), size, stage, density)
                    && c.stroke.last() != Some(&p)
                {
                    c.stroke.push(p);
                }
            }
            None => return,
        }
        cx.notify();
    }

    fn compare_release(&mut self, cx: &mut Context<Self>) {
        let size = self.compare_size().unwrap_or((1, 1));
        let density = self.media.scale.max(1.);
        let Some(c) = self.restore.compare.as_mut() else {
            return;
        };
        let painted = matches!(c.drag.take(), Some(Drag::Paint));
        if !painted || c.stroke.is_empty() {
            return;
        }
        let radius = c.lens.brush(c.brush / 2., size, c.stage_size(), density);
        let shape = Shape::Brush {
            points: std::mem::take(&mut c.stroke),
            radius,
        };
        let edit = if c.tool == Tool::Erase {
            MaskEdit::Erase(shape)
        } else {
            MaskEdit::Add(shape)
        };
        self.edit_mask(edit, cx);
    }

    fn compare_stage(&self, c: &Compare, cx: &Context<Self>) -> AnyElement {
        let t = self.theme();
        let (w, h) = c.stage_size();
        let size = self.compare_size();
        let density = self.media.scale.max(1.);
        let original = self.image(&c.book, c.page);
        let painted = c.stage.clone();
        let mut stage = div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_hidden()
            .bg(rgb(t.reader))
            .cursor(match c.tool {
                Tool::Move => CursorStyle::OpenHand,
                Tool::Exclude => CursorStyle::PointingHand,
                _ => CursorStyle::Crosshair,
            })
            .on_children_prepainted(move |rects, _, _| {
                if let Some(r) = rects.first() {
                    painted.set((
                        f32::from(r.origin.x),
                        f32::from(r.origin.y),
                        f32::from(r.size.width),
                        f32::from(r.size.height),
                    ));
                }
            })
            .id("compare-stage")
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|s, e: &MouseDownEvent, w, cx| {
                    w.focus(&s.focus, cx);
                    s.compare_press(e, cx);
                }),
            )
            .on_mouse_move(cx.listener(|s, e: &MouseMoveEvent, _, cx| s.compare_move(e, cx)))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|s, _, _, cx| s.compare_release(cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|s, _, _, cx| s.compare_release(cx)),
            )
            .on_scroll(cx.listener(move |s, e: &ScrollEvent, _, cx| {
                let size = s.compare_size().unwrap_or((1, 1));
                let Some(c) = s.restore.compare.as_mut() else {
                    return;
                };
                let d = e.delta.pixel_delta(px(40.));
                let stage = c.stage_size();
                if e.modifiers.control || e.modifiers.platform {
                    let at = c.local(e.position);
                    c.lens
                        .zoom_at(1. + f32::from(d.y) * 0.004, at, size, stage, density);
                } else {
                    c.lens
                        .pan_by((f32::from(d.x), f32::from(d.y)), size, stage, density);
                }
                cx.notify();
                cx.stop_propagation();
            }))
            .on_pinch(cx.listener(move |s, e: &PinchEvent, _, cx| {
                let size = s.compare_size().unwrap_or((1, 1));
                if let Some(c) = s.restore.compare.as_mut() {
                    let stage = c.stage_size();
                    let at = c.local(e.position);
                    c.lens.zoom_at(1. + e.delta, at, size, stage, density);
                    cx.notify();
                }
            }));
        let probe = div().absolute().inset_0();
        stage = stage.child(probe);
        let (Some(size), Some(original)) = (size, original) else {
            return stage
                .child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(rgb(t.second))
                        .child(div().min_w_0().truncate().child(self.tr("Loading page…"))),
                )
                .into_any_element();
        };
        let placed = c.lens.place(size, (w, h), density);
        let picture = |image: Arc<Image>| {
            img(image)
                .absolute()
                .left(px(placed.x))
                .top(px(placed.y))
                .w(px(placed.width))
                .h(px(placed.height))
                .object_fit(ObjectFit::Fill)
        };
        let only_original = c.original_only || c.held || c.result.is_none();
        if only_original {
            stage = stage.child(picture(original.clone()));
        } else if let Some(result) = c.result.clone() {
            let split = c.lens.split_at((w, h));
            stage = stage.child(picture(result)).child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .w(px(split))
                    .h_full()
                    .overflow_hidden()
                    .child(picture(original.clone())),
            );
        }
        if c.mask_shown
            && let Some(overlay) = c.overlay.clone()
        {
            stage = stage.child(picture(overlay).opacity(0.9));
        }
        if let Some(masks) = c.masks.as_ref().filter(|_| c.mask_shown) {
            let scale = placed.width / size.0 as f32;
            for r in masks
                .regions()
                .iter()
                .filter(|r| r.review == Review::Pending)
            {
                stage = stage.child(
                    div()
                        .absolute()
                        .left(px(placed.x + r.bounds.x as f32 * scale))
                        .top(px(placed.y + r.bounds.y as f32 * scale))
                        .w(px(r.bounds.width as f32 * scale))
                        .h(px(r.bounds.height as f32 * scale))
                        .border_1()
                        .border_color(rgb(t.blue)),
                );
            }
        }
        if !only_original {
            let split = c.lens.split_at((w, h));
            stage = stage.child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(px(split - 1.))
                    .w(px(2.))
                    .bg(rgb(t.accent)),
            );
            stage = stage.child(
                div()
                    .id("compare-split")
                    .accessibility_id("compare-split")
                    .role(Role::Slider)
                    .aria_label(self.tr("Split between original and result"))
                    .absolute()
                    .left(px(split - 8.))
                    .top(px(h / 2. - 22.))
                    .w(px(16.))
                    .h(px(44.))
                    .rounded(px(3.))
                    .bg(rgb(t.accent))
                    .cursor(CursorStyle::ResizeLeftRight),
            );
            let chip = |text: String| {
                div()
                    .absolute()
                    .top(px(12.))
                    .px(px(10.))
                    .py(px(3.))
                    .bg(rgba(t.ground << 8 | 0xe6))
                    .text_size(px(13.))
                    .child(text)
            };
            let approx = self.tr("Enhanced · generated detail is an approximation");
            stage = stage
                .child(
                    chip(self.tr("Original").into())
                        .max_w(relative(0.35))
                        .truncate()
                        .left(px(12.)),
                )
                .child(
                    chip(approx.into())
                        .max_w(relative(0.59))
                        .id("compare-approx")
                        .accessibility_id("compare-approx")
                        .role(Role::Status)
                        .aria_label(approx)
                        .right(px(12.))
                        .text_color(rgb(t.amber)),
                );
        } else {
            stage = stage.child(
                div()
                    .absolute()
                    .top(px(12.))
                    .left(px(12.))
                    .px(px(10.))
                    .py(px(3.))
                    .bg(rgba(t.ground << 8 | 0xe6))
                    .text_size(px(13.))
                    .child(self.tr(if c.result.is_none() {
                        "Original · no result yet"
                    } else {
                        "Original"
                    })),
            );
        }
        stage.into_any_element()
    }

    fn tool_strip(&self, c: &Compare, cx: &Context<Self>) -> Stateful<Div> {
        let t = self.theme();
        let tool = |id: &'static str, icon: Icon, label: &'static str, which: Tool| {
            let on = c.tool == which;
            self.trigger(id, label, cx, move |s, _, _| {
                if let Some(c) = s.restore.compare.as_mut() {
                    c.tool = which;
                }
            })
            .role(Role::RadioButton)
            .aria_toggled(if on { Toggled::True } else { Toggled::False })
            .size(px(40.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(4.))
            .text_color(rgb(if on { t.accent } else { t.second }))
            .when(on, |d| d.bg(rgb(t.selected)))
            .hover(move |h| h.bg(rgb(t.hover)))
            .child(icon.draw(18., if on { t.accent } else { t.second }))
        };
        let can_undo = c.masks.as_ref().is_some_and(PageMasks::can_undo);
        column()
            .flex_none()
            .w(px(STRIP))
            .h_full()
            .id("compare-tools")
            .overflow_y_scroll()
            .items_center()
            .gap(px(6.))
            .pt(px(10.))
            .border_r_1()
            .border_color(rgb(t.rule))
            .bg(rgb(t.ground))
            .child(tool("compare-move", Icon::Move, "Move (H)", Tool::Move))
            .child(tool(
                "compare-add",
                Icon::Plus,
                "Add to mask (A)",
                Tool::Add,
            ))
            .child(tool(
                "compare-erase",
                Icon::Minus,
                "Erase from mask (E)",
                Tool::Erase,
            ))
            .child(tool(
                "compare-exclude",
                Icon::Exclude,
                "Leave an area out or take it in (X)",
                Tool::Exclude,
            ))
            .child(div().w(px(28.)).h(px(1.)).bg(rgb(t.rule)))
            .child(
                self.trigger("compare-expand", "Expand the mask (G)", cx, |s, _, cx| {
                    let px = s
                        .restore
                        .compare
                        .as_ref()
                        .map_or(4, |c| (c.brush / 4.).max(2.) as u32);
                    s.edit_mask(MaskEdit::Expand(px), cx);
                })
                .size(px(40.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(4.))
                .hover(move |h| h.bg(rgb(t.hover)))
                .child(Icon::Expand.draw(18., t.ink)),
            )
            .child(
                self.trigger(
                    "compare-undo",
                    if cfg!(target_os = "macos") {
                        "Undo (⌘Z)"
                    } else {
                        "Undo (Ctrl+Z)"
                    },
                    cx,
                    |s, _, cx| s.undo_mask(false, cx),
                )
                .size(px(40.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(4.))
                .text_color(rgb(if can_undo { t.ink } else { t.third }))
                .hover(move |h| h.bg(rgb(t.hover)))
                .child(Icon::Undo.draw(18., if can_undo { t.ink } else { t.third })),
            )
            .child(div().flex_1())
            .child(
                column()
                    .items_center()
                    .pb(px(12.))
                    .child(
                        div()
                            .size(px((c.brush / 3.).clamp(6., 28.)))
                            .rounded_full()
                            .border_1()
                            .border_color(rgb(t.accent)),
                    )
                    .child(
                        meta(format!("{} px", c.brush.round()), t)
                            .whitespace_nowrap()
                            .mt(px(4.)),
                    ),
            )
    }

    fn versions(&self, c: &Compare, narrow: bool, cx: &Context<Self>) -> Div {
        let t = self.theme();
        let mut list = column().gap(px(4.));
        for (i, v) in c.variants.iter().enumerate() {
            let on = i == c.chosen;
            let mut label = self
                .tr("Seed {seed}")
                .replace("{seed}", &v.seed.to_string());
            if v.accepted {
                label.push_str(" · ");
                label.push_str(self.tr("accepted"));
            }
            let detail = format!("{}×{} · {}", v.width, v.height, ops_text(self, &v.ops));
            list = list.child(
                self.trigger(
                    format!("compare-version-{i}"),
                    label.clone(),
                    cx,
                    move |s, _, cx| {
                        if let Some(c) = s.restore.compare.as_mut() {
                            c.chosen = i;
                            c.seed = c.variants[i].seed;
                        }
                        s.load_variant(cx);
                    },
                )
                .role(Role::RadioButton)
                .aria_toggled(if on { Toggled::True } else { Toggled::False })
                .px(px(10.))
                .py(px(8.))
                .rounded(px(4.))
                .when(on, |d| d.bg(rgb(t.selected)))
                .hover(move |h| h.bg(rgb(t.hover)))
                .child(
                    div()
                        .truncate()
                        .font_weight(if on {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::NORMAL
                        })
                        .child(label),
                )
                .child(meta(detail, t).truncate()),
            );
        }
        let pending = c.masks.as_ref().map(PageMasks::pending).unwrap_or_default();
        if c.variants.is_empty() && pending.is_empty() {
            list = list.child(meta(
                if c.masks.is_some() {
                    "Decen generates a preview for the marked areas. The original stays unchanged."
                } else {
                    "No result for this page yet. Enhance it from the reader."
                },
                t,
            ));
        }
        let mut uncertain = column();
        for r in &pending {
            let id = r.id;
            // Name the censor the detector saw, so a person can judge it without opening the page.
            let template = match r.censor() {
                Some(Censor::Mosaic) => self.tr("Uncertain mosaic area, {score}%"),
                Some(Censor::Bar) => self.tr("Uncertain bar area, {score}%"),
                None => self.tr("Uncertain area, {score}%"),
            };
            uncertain = uncertain.child(
                column()
                    .w_full()
                    .py(px(4.))
                    .child(div().truncate().text_color(rgb(t.second)).child(
                        template.replace("{score}", &((r.score * 100.).round() as u32).to_string()),
                    ))
                    .child(
                        row()
                            .gap(px(12.))
                            .child(self.button(
                                cx,
                                format!("compare-include-{id}"),
                                ButtonKind::Quiet,
                                "Take in",
                                move |s, _, cx| s.edit_mask(MaskEdit::Include(id), cx),
                            ))
                            .child(self.button(
                                cx,
                                format!("compare-leave-{id}"),
                                ButtonKind::Quiet,
                                "Leave out",
                                move |s, _, cx| s.edit_mask(MaskEdit::Exclude(id), cx),
                            )),
                    ),
            );
        }
        let seed = c.seed;
        column()
            .flex_none()
            .w(px(SIDE))
            .h_full()
            .when(narrow, |d| d.flex_row())
            .border_l_1()
            .border_color(rgb(t.rule))
            .bg(rgb(t.ground))
            .child(
                div()
                    .id("compare-versions")
                    .min_w_0()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p(px(14.))
                    .when(!c.variants.is_empty() || pending.is_empty(), |d| {
                        d.child(heading("Versions", 18.)).child(list.mt(px(10.)))
                    })
                    .when(!pending.is_empty(), |d| {
                        d.child(
                            heading("Needs a look", 16.)
                                .when(!c.variants.is_empty(), |d| d.mt(px(18.))),
                        )
                        .child(uncertain.mt(px(6.)))
                    }),
            )
            .child(
                column()
                    .flex_none()
                    .when(narrow, |d| d.w(px(SIDE)))
                    .p(px(14.))
                    .gap(px(8.))
                    .border_t_1()
                    .border_color(rgb(t.rule))
                    .child(meta("DiffusionCreamPy · Animagine XL 4.0 Opt", t).truncate())
                    .child(
                        row()
                            .w_full()
                            .justify_between()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_color(rgb(t.second))
                                    .child(self.tr("Seed")),
                            )
                            .child(
                                row()
                                    .flex_none()
                                    .gap(px(6.))
                                    .child(self.stepper(
                                        cx,
                                        "compare-seed",
                                        seed.to_string(),
                                        move |s, d, _, _| {
                                            if let Some(c) = s.restore.compare.as_mut() {
                                                c.seed = (seed as i64 + i64::from(d)).max(0) as u64;
                                            }
                                        },
                                    ))
                                    .child(self.button(
                                        cx,
                                        "compare-new-seed",
                                        ButtonKind::Quiet,
                                        "New",
                                        |s, _, _| {
                                            if let Some(c) = s.restore.compare.as_mut() {
                                                c.seed = new_seed();
                                            }
                                        },
                                    )),
                            ),
                    )
                    .child(self.action(
                        cx,
                        "compare-rerun",
                        ButtonKind::Primary,
                        Icon::Refresh,
                        if c.decensor.is_some() {
                            "Running Decen…"
                        } else {
                            "Decen (R)"
                        },
                        |s, _, cx| s.rerun(cx),
                    )),
            )
    }

    fn compare_header(&self, c: &Compare, cx: &Context<Self>) -> Div {
        let t = self.theme();
        let size = self.compare_size().unwrap_or((1, 1));
        let density = self.media.scale.max(1.);
        let percent = c.lens.percent(size, c.stage_size(), density);
        let fit = matches!(c.lens.zoom, Zoom::Fit);
        let actual = matches!(c.lens.zoom, Zoom::Actual);
        let title = format!(
            "{} · {}",
            self.book_title(&c.book),
            self.tr("page {n}").replace("{n}", &c.page.to_string())
        );
        let toggle = |id: &'static str, label: &'static str, on: bool, f: fn(&mut Compare)| {
            self.button(
                cx,
                id,
                if on {
                    ButtonKind::Selected
                } else {
                    ButtonKind::Quiet
                },
                label,
                move |s, _, _| {
                    if let Some(c) = s.restore.compare.as_mut() {
                        f(c);
                    }
                },
            )
        };
        row()
            .w_full()
            .h(px(HEADER))
            .flex_none()
            .px(px(16.))
            .gap(px(if self.narrow() { 8. } else { 18. }))
            .border_b_1()
            .border_color(rgb(t.rule))
            .bg(rgb(t.ground))
            .child(self.action(
                cx,
                "compare-back",
                ButtonKind::Quiet,
                Icon::Back,
                "Back to reading",
                |s, _, cx| s.close_compare(cx),
            ))
            .child(heading(title, 16.).flex_1().min_w_0().truncate())
            .child(
                row()
                    .gap(px(4.))
                    .flex_shrink_0()
                    .child(toggle("compare-fit", "Fit (F)", fit, |c| {
                        c.lens.set(Zoom::Fit)
                    }))
                    .child(toggle("compare-actual", "Actual pixels (1)", actual, |c| {
                        c.lens.set(Zoom::Actual)
                    }))
                    .child(self.icon_button(
                        cx,
                        "compare-zoom-out",
                        Icon::Minus,
                        "Zoom out",
                        |s, _, cx| s.compare_zoom(0.8, cx),
                    ))
                    .child(
                        meta(format!("{percent}%"), t)
                            .w(px(60.))
                            .flex_none()
                            .text_center()
                            .truncate(),
                    )
                    .child(self.icon_button(
                        cx,
                        "compare-zoom-in",
                        Icon::Plus,
                        "Zoom in",
                        |s, _, cx| s.compare_zoom(1.25, cx),
                    )),
            )
            .child(toggle(
                "compare-original",
                "Original (O)",
                c.original_only,
                |c| c.original_only = !c.original_only,
            ))
            .child(toggle("compare-mask", "Mask (M)", c.mask_shown, |c| {
                c.mask_shown = !c.mask_shown
            }))
    }

    fn compare_zoom(&mut self, factor: f32, cx: &mut Context<Self>) {
        let size = self.compare_size().unwrap_or((1, 1));
        let density = self.media.scale.max(1.);
        if let Some(c) = self.restore.compare.as_mut() {
            let stage = c.stage_size();
            c.lens
                .zoom_at(factor, (stage.0 / 2., stage.1 / 2.), size, stage, density);
            cx.notify();
        }
    }

    fn compare_footer(&self, c: &Compare, cx: &Context<Self>) -> Div {
        let t = self.theme();
        let has = c.variant().is_some();
        let accepted = c.variant().is_some_and(|v| v.accepted);
        let mut actions = row().gap(px(18.)).flex_shrink_0();
        if has {
            actions = actions
                .child(self.button(
                    cx,
                    "compare-discard",
                    ButtonKind::Quiet,
                    "Discard",
                    |s, _, cx| s.discard_variant(cx),
                ))
                .child(self.button(
                    cx,
                    "compare-accept",
                    if accepted {
                        ButtonKind::Selected
                    } else {
                        ButtonKind::Primary
                    },
                    if accepted {
                        "Chosen version"
                    } else {
                        "Use this version"
                    },
                    |s, _, cx| s.accept_variant(cx),
                ));
        }
        let book = c.book.url.clone();
        let export = self.reader_choice(
            cx,
            "compare-export",
            if c.exporting {
                "Exporting…"
            } else {
                "Export…"
            },
            vec![
                MenuItem::new("compare-export-folder", "To a new folder", |s, _, cx| {
                    s.export_book(false, cx)
                }),
                MenuItem::new("compare-export-cbz", "As a CBZ file", |s, _, cx| {
                    s.export_book(true, cx)
                }),
                MenuItem::rule(),
                MenuItem::new(
                    "compare-revert",
                    "Revert this book to its originals",
                    move |s, _, cx| {
                        s.restore.engine.send(Request::RevertBook(book.clone()));
                        s.forget_restored(cx);
                        s.close_compare(cx);
                        s.reader.notice =
                            "Results removed. The original pages were never changed.".into();
                    },
                )
                .danger(),
            ],
        );
        let note = if c.message.is_empty() {
            self.tr(
                "Space shows the original while held · Shift ←/→ moves the split · ←/→ turns pages",
            )
            .to_owned()
        } else {
            self.translated(&c.message)
        };
        row()
            .w_full()
            .h(px(FOOTER))
            .flex_none()
            .px(px(16.))
            .gap(px(18.))
            .justify_between()
            .border_t_1()
            .border_color(rgb(t.rule))
            .bg(rgb(t.ground))
            .child(meta(note, t).flex_1().min_w_0().truncate())
            .child(row().w(px(116.)).flex_none().justify_end().child(export))
            .child(actions)
    }

    /// The whole comparison view, in place of the reader's pages.
    pub(in crate::ui) fn compare_view(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let c = self.restore.compare.as_ref()?;
        let narrow = self.viewport.0 < 900. && self.viewport.1 >= 560.;
        Some(
            column()
                .id("compare-view")
                .size_full()
                .text_color(rgb(self.theme().ink))
                .bg(rgb(self.theme().ground))
                .child(self.compare_header(c, cx))
                .child(
                    row()
                        .flex_1()
                        .min_h_0()
                        .gap_0()
                        .items_start()
                        .child(self.tool_strip(c, cx))
                        .child(self.compare_stage(c, cx))
                        .when(!narrow, |d| d.child(self.versions(c, narrow, cx))),
                )
                .when(narrow, |d| {
                    d.child(
                        self.versions(c, narrow, cx)
                            .w_full()
                            .h(px(170.))
                            .border_l_0()
                            .border_t_1(),
                    )
                })
                .child(self.compare_footer(c, cx))
                .into_any_element(),
        )
    }
}
