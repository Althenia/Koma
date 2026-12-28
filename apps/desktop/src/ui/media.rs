use super::*;
use ::image::{ImageFormat as Format, ImageReader};
use std::{
    cell::RefCell,
    collections::VecDeque,
    io::Cursor,
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
};

const CACHE_SIZE: usize = 120;
const CACHE_BUDGET: u64 = 192 * 1024 * 1024;

type Key = (String, usize);
struct Load {
    generation: u64,
    canceled: Arc<AtomicBool>,
    book: Gallery,
    number: usize,
    folder: PathBuf,
}
pub(super) struct Photo {
    generation: u64,
    canceled: Arc<AtomicBool>,
    key: Key,
    available: Option<bool>,
    frame: Option<Frame>,
}
struct Frame {
    stored: Instant,
    original_bytes: usize,
    image: Arc<Image>,
    size: (u32, u32),
}

fn decode(mut bytes: Vec<u8>, cover: bool) -> anyhow::Result<Frame> {
    let original_bytes = bytes.len();
    let reader = ImageReader::new(Cursor::new(&bytes)).with_guessed_format()?;
    let mut format = reader
        .format()
        .ok_or_else(|| anyhow::anyhow!("Missing image format"))?;
    let mut dimensions = reader.into_dimensions()?;
    let limit = if cover { (480, 720) } else { (4608, 6144) };
    if dimensions.0 > limit.0
        || dimensions.1 > limit.1
        || matches!(format, Format::Gif | Format::WebP)
    {
        let mut bounded = ImageReader::with_format(Cursor::new(&bytes), format);
        let mut limits = ::image::Limits::default();
        limits.max_image_width = Some(16_384);
        limits.max_image_height = Some(16_384);
        limits.max_alloc = Some(256 * 1024 * 1024);
        bounded.limits(limits);
        let original = bounded.decode()?;
        let frame = if dimensions.0 > limit.0 || dimensions.1 > limit.1 {
            original.thumbnail(limit.0, limit.1)
        } else {
            original
        };
        dimensions = (frame.width(), frame.height());
        let mut out = Cursor::new(Vec::new());
        format = Format::Png;
        frame.write_to(&mut out, format)?;
        bytes = out.into_inner();
    }
    let format = match format {
        Format::Png => ImageFormat::Png,
        Format::Jpeg => ImageFormat::Jpeg,
        _ => anyhow::bail!("Unsupported image format"),
    };
    Ok(Frame {
        stored: Instant::now(),
        original_bytes,
        image: Arc::new(Image::from_bytes(format, bytes)),
        size: dimensions,
    })
}

impl Frame {
    fn bytes(&self) -> u64 {
        self.image.bytes.len() as u64 + 4 * u64::from(self.size.0) * u64::from(self.size.1)
    }
}

pub(super) struct Media {
    ready: RefCell<VecDeque<(Key, Option<Frame>)>>,
    bytes: u64,
    pending: RefCell<HashMap<Key, Arc<AtomicBool>>>,
    pages: Sender<Load>,
    covers: Sender<Load>,
    generation: Arc<AtomicU64>,
    offline: HashSet<String>,
    scan: Arc<AtomicU64>,
    scans: Sender<(u64, PathBuf, Vec<Gallery>)>,
}

impl Media {
    pub(super) fn new(tx: &Sender<Event>) -> Self {
        let generation = Arc::new(AtomicU64::new(0));
        let pool = |count: usize, capacity: usize| {
            let (inbox, rx) = async_channel::bounded::<Load>(capacity);
            for _ in 0..count {
                let (rx, tx, gen_id) = (rx.clone(), tx.clone(), generation.clone());
                thread::spawn(move || {
                    while let Ok(task) = rx.recv_blocking() {
                        if task.canceled.load(Ordering::Acquire)
                            || task.generation != gen_id.load(Ordering::Relaxed)
                        {
                            continue;
                        }
                        let frame = net::read_page(&task.book, task.number, &task.folder)
                            .and_then(|data| decode(data, task.number == 0))
                            .ok();
                        let photo = Photo {
                            generation: task.generation,
                            canceled: task.canceled,
                            available: (task.book.site == Site::Local)
                                .then(|| frame.is_some() || net::local::available(&task.book)),
                            key: (task.book.url, task.number),
                            frame,
                        };
                        if tx.send_blocking(Event::Photo(photo)).is_err() {
                            break;
                        }
                    }
                });
            }
            inbox
        };
        let scan = Arc::new(AtomicU64::new(0));
        let (scans, pending) = async_channel::bounded::<(u64, PathBuf, Vec<Gallery>)>(1);
        let latest = scan.clone();
        let changes = tx.clone();
        thread::spawn(move || {
            while let Ok((id, folder, books)) = pending.recv_blocking() {
                let mut urls = HashSet::new();
                for book in books {
                    if latest.load(Ordering::Acquire) != id {
                        break;
                    }
                    let found = if book.site == Site::Local {
                        net::local::available(&book)
                    } else {
                        net::archive_path(&book, &folder).is_ok_and(|p| p.is_file())
                    };
                    if found {
                        urls.insert(book.url);
                    }
                }
                if latest.load(Ordering::Acquire) == id
                    && changes.send_blocking(Event::Offline(id, urls)).is_err()
                {
                    break;
                }
            }
        });
        Self {
            ready: RefCell::default(),
            bytes: 0,
            pending: RefCell::default(),
            pages: pool(2, 12),
            covers: pool(3, 36),
            generation,
            offline: HashSet::new(),
            scan,
            scans,
        }
    }
    pub(super) fn expire(&mut self, minutes: u64, cx: &mut App) {
        let age = Duration::from_secs(minutes.max(1) * 60);
        self.ready.get_mut().retain(|(_, item)| {
            if let Some(frame) = item
                && frame.stored.elapsed() >= age
            {
                self.bytes = self.bytes.saturating_sub(frame.bytes());
                ImageSource::Image(frame.image.clone()).remove_asset(cx);
                false
            } else {
                true
            }
        });
    }
    pub(super) fn store(&mut self, photo: Photo, cx: &mut App) {
        if photo.canceled.load(Ordering::Acquire)
            || self.generation.load(Ordering::Relaxed) != photo.generation
        {
            return;
        }
        self.pending.get_mut().remove(&photo.key);
        self.bytes += photo.frame.as_ref().map_or(0, Frame::bytes);
        let ready = self.ready.get_mut();
        if let Some(available) = photo.available {
            if available {
                let reconnected = self.offline.insert(photo.key.0.clone());
                if reconnected || photo.frame.is_some() && photo.key.1 <= 1 {
                    ready.retain(|((url, page), frame)| {
                        frame.is_some() || *url != photo.key.0 || (!reconnected && *page > 1)
                    });
                }
            } else {
                self.offline.remove(&photo.key.0);
            }
        }
        ready.push_front((photo.key, photo.frame));
        while ready.len() > CACHE_SIZE || (self.bytes > CACHE_BUDGET && ready.len() > 2) {
            if let Some((_, Some(frame))) = ready.pop_back() {
                self.bytes -= frame.bytes();
                ImageSource::Image(frame.image).remove_asset(cx);
            }
        }
    }
    pub(super) fn scanned(&mut self, id: u64, urls: HashSet<String>) {
        if id == self.scan.load(Ordering::Acquire) {
            self.offline = urls;
        }
    }
}

impl Desk {
    pub(super) fn clear_book_images(&mut self, url: &str, cx: &mut App) {
        if self.active.as_ref().is_some_and(|g| g.url == url) {
            self.clear_enhanced(cx);
        }
        let media = &mut self.media;
        media.pending.get_mut().retain(|(key, _), cancel| {
            if key != url {
                return true;
            }
            cancel.store(true, Ordering::Release);
            false
        });
        media.ready.get_mut().retain(|((key, _), photo)| {
            if key != url {
                return true;
            }
            if let Some(frame) = photo {
                media.bytes = media.bytes.saturating_sub(frame.bytes());
                ImageSource::Image(frame.image.clone()).remove_asset(cx);
            }
            false
        });
    }
    pub(super) fn clear_images(&mut self, cx: &mut App) {
        self.clear_enhanced(cx);
        self.media.generation.fetch_add(1, Ordering::Relaxed);
        for frame in self
            .media
            .ready
            .get_mut()
            .drain(..)
            .filter_map(|(_, frame)| frame)
        {
            ImageSource::Image(frame.image).remove_asset(cx);
        }
        self.media.bytes = 0;
        self.media.pending.get_mut().clear();
    }
    pub(super) fn refresh_offline(&mut self) {
        let id = self.media.scan.fetch_add(1, Ordering::AcqRel) + 1;
        let folder = self.downloads_dir();
        let books = self
            .lib
            .entries
            .iter()
            .chain(self.lib.transfers.iter().map(|x| &x.gallery))
            .cloned()
            .collect::<Vec<_>>();
        if self.media.scans.force_send((id, folder, books)).is_err() {
            self.status = "Cannot check offline copies. Restart Koma.".into();
        }
    }
    pub(super) fn offline(&self, g: &Gallery) -> bool {
        self.media.offline.contains(&g.url)
    }
    pub(super) fn image(&self, g: &Gallery, n: usize) -> Option<Arc<Image>> {
        if self.image_policy(g, n) != ImageAccess::Open {
            return None;
        }
        let key = (g.url.clone(), n);
        let mut ready = self.media.ready.borrow_mut();
        if let Some(i) = ready.iter().position(|(k, _)| k == &key) {
            if i > 0 {
                let entry = ready.remove(i)?;
                ready.push_front(entry);
            }
            return ready.front()?.1.as_ref().map(|f| f.image.clone());
        }
        let mut pending = self.media.pending.borrow_mut();
        if let std::collections::hash_map::Entry::Vacant(slot) = pending.entry(key) {
            let canceled = Arc::new(AtomicBool::new(false));
            let task = Load {
                canceled: canceled.clone(),
                generation: self.media.generation.load(Ordering::Relaxed),
                book: g.clone(),
                number: n,
                folder: self.downloads_dir(),
            };
            let pool = if n == 0 {
                &self.media.covers
            } else {
                &self.media.pages
            };
            if pool.try_send(task).is_ok() {
                slot.insert(canceled);
            }
        }
        None
    }
    pub(super) fn image_policy(&self, g: &Gallery, n: usize) -> ImageAccess {
        self.lib
            .image_access(g, n, self.revealed.as_deref() == Some(g.url.as_str()))
    }
    pub(super) fn image_bytes(&self, g: &Gallery, n: usize) -> Option<usize> {
        self.media
            .ready
            .borrow()
            .iter()
            .find(|((key, page), _)| *key == g.url && *page == n)?
            .1
            .as_ref()
            .map(|f| f.original_bytes)
    }
    pub(super) fn image_size(&self, g: &Gallery, n: usize) -> Option<(u32, u32)> {
        self.media
            .ready
            .borrow()
            .iter()
            .find(|((url, p), _)| *url == g.url && *p == n)?
            .1
            .as_ref()
            .map(|f| f.size)
    }
    pub(super) fn image_failed(&self, g: &Gallery, n: usize) -> bool {
        self.media
            .ready
            .borrow()
            .iter()
            .any(|((url, p), frame)| *url == g.url && *p == n && frame.is_none())
    }
    pub(super) fn retry_image(&mut self, g: &Gallery, n: usize) {
        self.media
            .ready
            .get_mut()
            .retain(|((url, p), frame)| *url != g.url || *p != n || frame.is_some());
        self.image(g, n);
    }
    pub(super) fn cover(&self, g: &Gallery, width: f32, height: f32) -> AnyElement {
        let t = self.theme();
        let slot = column()
            .flex_shrink_0()
            .items_center()
            .justify_center()
            .w(px(width))
            .h(px(height))
            .overflow_hidden()
            .bg(rgb(t.surface_2));
        if let Some(image) = self.image(g, 0) {
            slot.child(img(image).size_full().object_fit(if self.lib.crop_covers {
                ObjectFit::Cover
            } else {
                ObjectFit::Contain
            }))
            .into_any_element()
        } else {
            let failed = self.image_failed(g, 0);
            let warning = self.image_policy(g, 0) == ImageAccess::Warn;
            let label = if warning {
                "Content warning"
            } else if self.lib.no_images {
                "Images off"
            } else if self.lib.hide_covers {
                "Covers hidden"
            } else if failed {
                "No cover"
            } else {
                "Loading…"
            };
            slot.gap_2()
                .text_color(rgb(t.muted))
                .child(
                    if warning {
                        Icon::Eye
                    } else if failed {
                        Icon::Refresh
                    } else {
                        Icon::Read
                    }
                    .draw(20., t.muted),
                )
                .when(width >= 88., |d| d.child(meta(label, t)))
                .into_any_element()
        }
    }
}

impl Desk {
    fn record_visible_page(&mut self) {
        if let Some(active) = self.active.as_ref()
            && self.page > 0
            && self.image_policy(active, self.page) == ImageAccess::Open
        {
            self.lib.read(active, self.page);
            self.invalidate();
            self.save();
        }
    }
    pub(super) fn image_warning(&self, cx: &Context<Self>) -> AnyElement {
        let t = self.theme();
        row()
            .flex_wrap()
            .flex_shrink_0()
            .p_2()
            .mb_2()
            .bg(rgb(t.attention_subtle))
            .text_color(rgb(t.attention))
            .child(Icon::Eye.draw(20., t.attention))
            .child("Graphic content · Images are hidden.")
            .child(self.button(
                cx,
                "reveal-graphic",
                ButtonKind::Secondary,
                "Show this book",
                |s, _, _| {
                    s.revealed = s.active.as_ref().map(|g| g.url.clone());
                    s.record_visible_page();
                },
            ))
            .into_any_element()
    }
    pub(super) fn image_curtain(&self, policy: ImageAccess, cx: &Context<Self>) -> AnyElement {
        column()
            .size_full()
            .items_center()
            .justify_center()
            .gap_3()
            .child(mark(self.lib.dark, 96., false))
            .child(if policy == ImageAccess::Warn {
                self.image_warning(cx)
            } else {
                column()
                    .gap_3()
                    .items_center()
                    .child(heading("Images are off", 24.))
                    .child(self.button(
                        cx,
                        "turn-images-on",
                        ButtonKind::Primary,
                        "Turn images on",
                        |s, _, _| {
                            s.lib.no_images = false;
                            s.record_visible_page();
                            s.save();
                        },
                    ))
                    .into_any_element()
            })
            .child(self.button(cx, "leave-curtain", ButtonKind::Quiet, "Back", Self::back))
            .into_any_element()
    }
}
