use super::*;
use koma_desktop::{
    cache::Cache,
    copies::{BookPlaces, Copies, Watch},
    display::Side,
    loading::{Key, Load, Loaded},
    pictures::Pictures,
    queue::Queue,
};
use std::{cell::RefCell, time::SystemTime};

const PAGE_READERS: usize = 2;
const COVER_READERS: usize = 3;
const MEMORY: u64 = 192 * 1024 * 1024;

struct Frame {
    original_bytes: usize,
    image: Arc<Image>,
    size: (u32, u32),
}

impl Frame {
    fn new(loaded: Loaded) -> Self {
        let format = if loaded.picture.format == ::image::ImageFormat::Jpeg {
            ImageFormat::Jpeg
        } else {
            ImageFormat::Png
        };
        Self {
            original_bytes: loaded.original_bytes,
            image: Arc::new(Image::from_bytes(format, loaded.picture.bytes)),
            size: loaded.picture.size,
        }
    }

    fn bytes(&self) -> u64 {
        self.image.bytes.len() as u64 + 4 * u64::from(self.size.0) * u64::from(self.size.1)
    }
}

pub(super) struct Photo {
    key: Key,
    load: Arc<Load>,
    available: Option<bool>,
    frame: Option<Frame>,
}

type Loads = Arc<Queue<Key, Load>>;

pub(super) struct Media {
    ready: RefCell<Cache<Key, Frame>>,
    cover_sizes: HashMap<String, (u32, u32)>,
    page_sizes: (String, HashMap<usize, (u32, u32)>),
    pages: Loads,
    covers: Loads,
    pub(super) scale: f32,
    offline: HashSet<String>,
    copies: Copies,
    checks: Sender<Vec<BookPlaces>>,
    pub(super) pictures: Arc<Pictures>,
}

impl Drop for Media {
    fn drop(&mut self) {
        self.pages.close();
        self.covers.close();
    }
}

fn readers(count: usize, pictures: &Arc<Pictures>, tx: &Sender<Event>) -> Loads {
    let queue = Loads::default();
    for _ in 0..count {
        let (queue, pictures, tx) = (queue.clone(), pictures.clone(), tx.clone());
        thread::spawn(move || {
            while let Some((key, load)) = queue.take() {
                let frame = load.read(&pictures).ok().map(Frame::new);
                if !queue.wants(&key, &load) {
                    continue;
                }
                let available = (load.book.site == Site::Local)
                    .then(|| frame.is_some() || net::local::available(&load.book));
                let photo = Photo {
                    key,
                    load,
                    available,
                    frame,
                };
                if tx.send_blocking(Event::Photo(photo)).is_err() {
                    break;
                }
            }
        });
    }
    queue
}

fn release(frames: Vec<Frame>, cx: &mut App) {
    for frame in frames {
        ImageSource::Image(frame.image).remove_asset(cx);
    }
}

fn places(g: &Gallery, folder: &std::path::Path) -> Vec<PathBuf> {
    if g.site != Site::Local {
        return net::archive_path(g, folder).into_iter().collect();
    }
    let mut paths = vec![PathBuf::from(&g.cover)];
    if g.url != g.cover {
        paths.push(PathBuf::from(&g.url));
    }
    paths
}

impl Media {
    pub(super) fn new(tx: &Sender<Event>) -> Self {
        let pictures = Arc::new(Pictures::new(root().join("Pictures")));
        let (checks, waiting) = async_channel::unbounded::<Vec<BookPlaces>>();
        let answers = tx.clone();
        thread::spawn(move || {
            let mut watch = Watch::default();
            while let Ok(mut changed) = waiting.recv_blocking() {
                while let Ok(more) = waiting.try_recv() {
                    changed.extend(more);
                }
                let found = watch.check(changed, SystemTime::now(), net::local::is_book);
                if !found.is_empty() && answers.send_blocking(Event::Offline(found)).is_err() {
                    break;
                }
            }
        });
        Self {
            ready: RefCell::new(Cache::new(MEMORY)),
            cover_sizes: HashMap::new(),
            page_sizes: Default::default(),
            pages: readers(PAGE_READERS, &pictures, tx),
            covers: readers(COVER_READERS, &pictures, tx),
            scale: 1.,
            offline: HashSet::new(),
            copies: Copies::default(),
            checks,
            pictures,
        }
    }

    fn queue(&self, side: Side) -> &Queue<Key, Load> {
        if side == Side::Page {
            &self.pages
        } else {
            &self.covers
        }
    }

    pub(super) fn hold(&mut self, url: &str) {
        self.offline.insert(url.to_owned());
    }

    pub(super) fn store(&mut self, photo: Photo, cx: &mut App) {
        let Photo {
            key,
            load,
            available,
            frame,
        } = photo;
        if !self.queue(key.side).finish(&key, &load) {
            return;
        }
        match available {
            Some(true) => {
                let back = self.offline.insert(key.url.clone());
                if back || frame.is_some() && key.page <= 1 {
                    self.ready.get_mut().remove(|old, held| {
                        held.failed && old.url == key.url && (back || old.page <= 1)
                    });
                }
            }
            Some(false) => {
                self.offline.remove(&key.url);
            }
            None => (),
        }
        if let Some(frame) = &frame {
            if key.page == 0 {
                self.cover_sizes.insert(key.url.clone(), frame.size);
            } else if key.side == Side::Page {
                if self.page_sizes.0 != key.url {
                    self.page_sizes = (key.url.clone(), HashMap::new());
                }
                self.page_sizes.1.insert(key.page, frame.size);
            }
        }
        let bytes = frame.as_ref().map_or(0, Frame::bytes);
        release(self.ready.get_mut().insert(key, frame, bytes), cx);
    }

    pub(super) fn checked(&mut self, found: Vec<(String, bool)>) {
        let mut back = HashSet::new();
        for (url, here) in found {
            if !here {
                self.offline.remove(&url);
            } else if self.offline.insert(url.clone()) {
                back.insert(url);
            }
        }
        self.ready
            .get_mut()
            .remove(|key, held| held.failed && back.contains(&key.url));
    }
}

impl Desk {
    pub(super) fn begin_pictures(&mut self, w: &Window, cx: &mut App) {
        let reading = self.active.is_some() && self.page > 0;
        let minutes = u64::from(self.lib.connection.image_minutes.max(1));
        let media = &mut self.media;
        media.scale = w.scale_factor();
        media.pages.next_frame();
        media.covers.next_frame();
        let ready = media.ready.get_mut();
        ready.next_frame();
        let gone = ready.remove(|key, held| {
            !held.shown
                && (key.side == Side::Page && !reading
                    || held.age >= Duration::from_secs(minutes * 60))
        });
        release(gone, cx);
    }

    pub(super) fn keep_pages(&mut self, url: &str, pages: &[usize], cx: &mut App) {
        self.drop_images(cx, |key| key.full_page_outside(url, pages));
    }

    pub(super) fn pause_hidden_pictures(&self, w: &mut Window, cx: &Context<Self>) {
        cx.observe_window_visibility(w, |s, visibility, _, cx| {
            let hidden = !visibility.is_visible();
            s.media.pages.pause(hidden);
            s.media.covers.pause(hidden);
            if !hidden {
                cx.notify();
            }
        })
        .detach();
    }

    pub(super) fn clear_book_images(&mut self, url: &str, cx: &mut App) {
        self.clear_books_images(&HashSet::from([url]), cx);
    }

    pub(super) fn clear_books_images(&mut self, urls: &HashSet<&str>, cx: &mut App) {
        if self
            .active
            .as_ref()
            .is_some_and(|g| urls.contains(g.url.as_str()))
        {
            self.clear_enhanced(cx);
        }
        self.drop_images(cx, |key| urls.contains(key.url.as_str()));
        self.media
            .cover_sizes
            .retain(|url, _| !urls.contains(url.as_str()));
        if urls.contains(self.media.page_sizes.0.as_str()) {
            self.media.page_sizes = Default::default();
        }
    }

    pub(super) fn clear_cover(&mut self, url: &str, cx: &mut App) {
        self.drop_images(cx, |key| key.url == url && key.page == 0);
        self.media.cover_sizes.remove(url);
    }

    fn drop_images(&mut self, cx: &mut App, gone: impl Fn(&Key) -> bool) {
        self.media.pages.cancel(&gone);
        self.media.covers.cancel(&gone);
        let frames = self.media.ready.get_mut().remove(|key, _| gone(key));
        release(frames, cx);
    }

    pub(super) fn clear_images(&mut self, cx: &mut App) {
        self.clear_enhanced(cx);
        self.drop_images(cx, |_| true);
        self.media.cover_sizes.clear();
        self.media.page_sizes = Default::default();
    }

    pub(super) fn refresh_offline(&mut self) {
        let folder = self.downloads_dir();
        let books = self
            .lib
            .entries
            .iter()
            .chain(self.lib.transfers.iter().map(|job| &job.gallery));
        let changed = self
            .media
            .copies
            .changed(&folder, books, |g| places(g, &folder));
        if self.media.checks.try_send(changed).is_err() {
            self.status = "Cannot check offline copies. Restart Koma.".into();
        }
    }

    pub(super) fn offline(&self, g: &Gallery) -> bool {
        self.media.offline.contains(&g.url)
    }

    pub(super) fn image(&self, g: &Gallery, n: usize) -> Option<Arc<Image>> {
        self.picture(g, n, if n == 0 { Side::Cover } else { Side::Page })
    }

    pub(super) fn small_page(&self, g: &Gallery, n: usize) -> Option<Arc<Image>> {
        self.picture(g, n, Side::Strip)
    }

    pub(super) fn picture_at(&self, g: &Gallery, n: usize, width: f32) -> Option<Arc<Image>> {
        self.picture(g, n, Side::of_width(width * self.media.scale))
    }

    fn picture(&self, g: &Gallery, page: usize, side: Side) -> Option<Arc<Image>> {
        if self.image_policy(g, page) != ImageAccess::Open {
            return None;
        }
        let key = Key::new(g, page, side);
        if let Some(frame) = self.media.ready.borrow_mut().get(&key) {
            return frame.map(|frame| frame.image.clone());
        }
        self.media.queue(side).ask(&key, || Load {
            book: g.clone(),
            page,
            side,
            cover: self.cover_choice(&g.url),
            folder: self.downloads_dir(),
            control: ReadControl::default(),
        });
        None
    }

    pub(super) fn image_policy(&self, g: &Gallery, n: usize) -> ImageAccess {
        self.lib
            .image_access(g, n, self.revealed.as_deref() == Some(g.url.as_str()))
    }

    pub(super) fn image_bytes(&self, g: &Gallery, n: usize) -> Option<usize> {
        let side = if n == 0 { Side::Cover } else { Side::Page };
        self.media
            .ready
            .borrow()
            .peek(&Key::new(g, n, side))?
            .map(|frame| frame.original_bytes)
    }

    pub(super) fn image_size(&self, g: &Gallery, n: usize) -> Option<(u32, u32)> {
        if n == 0 {
            return self.media.cover_sizes.get(&g.url).copied();
        }
        let (url, sizes) = &self.media.page_sizes;
        (*url == g.url).then(|| sizes.get(&n).copied()).flatten()
    }

    pub(super) fn image_failed(&self, g: &Gallery, n: usize) -> bool {
        let ready = self.media.ready.borrow();
        Side::ALL
            .into_iter()
            .any(|side| matches!(ready.peek(&Key::new(g, n, side)), Some(None)))
    }

    pub(super) fn retry_image(&mut self, g: &Gallery, n: usize) {
        self.media
            .ready
            .get_mut()
            .remove(|key, held| held.failed && key.url == g.url && key.page == n);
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
            .bg(rgb(t.raised));
        if let Some(image) = self.picture_at(g, 0, width.max(height / 1.5)) {
            slot.child(img(image).size_full().object_fit(if self.lib.whole_covers {
                ObjectFit::Contain
            } else {
                ObjectFit::Cover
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
            slot.gap(px(8.))
                .text_color(rgb(t.third))
                .child(
                    if warning {
                        Icon::Eye
                    } else if failed {
                        Icon::Refresh
                    } else {
                        Icon::Read
                    }
                    .draw(20., t.third),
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
            .gap_x(px(18.))
            .text_color(rgb(t.amber))
            .child(Icon::Eye.draw(20., t.amber))
            .child(self.tr("This book is marked as graphic. Its pictures are hidden."))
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
            .gap(px(16.))
            .child(mark(self.lib.dark, 48.))
            .child(if policy == ImageAccess::Warn {
                self.image_warning(cx)
            } else {
                column()
                    .gap(px(16.))
                    .items_center()
                    .child(heading("Pictures are off", 24.))
                    .child(self.button(
                        cx,
                        "turn-images-on",
                        ButtonKind::Primary,
                        "Show pictures",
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
