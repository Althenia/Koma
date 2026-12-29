use super::{TransferOptions, TransferState};
use std::{
    collections::VecDeque,
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicU8, Ordering},
    },
    time::{Duration, Instant},
};

#[derive(Default)]
pub struct ImageWindow(VecDeque<Duration>);
impl ImageWindow {
    pub fn reserve(&mut self, now: Duration, count: usize, seconds: u64) -> Duration {
        if count == 0 {
            self.0.clear();
            return Duration::ZERO;
        }
        let period = Duration::from_secs(seconds.clamp(1, 3600));
        while self
            .0
            .front()
            .is_some_and(|t| now.saturating_sub(*t) >= period)
        {
            self.0.pop_front();
        }
        if self.0.len() >= count {
            return period.saturating_sub(now.saturating_sub(self.0[0]));
        }
        self.0.push_back(now);
        Duration::ZERO
    }
}

#[derive(Default)]
struct Capacity {
    images: usize,
    seconds: u64,
    zip: usize,
    writing: usize,
    window: ImageWindow,
}

pub(super) struct TransferPool {
    start: Instant,
    state: Mutex<Capacity>,
    changed: Condvar,
}
impl Default for TransferPool {
    fn default() -> Self {
        Self {
            start: Instant::now(),
            state: Mutex::new(Capacity {
                zip: 2,
                ..Default::default()
            }),
            changed: Condvar::new(),
        }
    }
}
impl TransferPool {
    pub(super) fn configure(&self, options: &TransferOptions) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.images = options.images;
        state.seconds = options.period;
        state.zip = options.zip_workers.clamp(1, 2);
        self.changed.notify_all();
    }
}

#[derive(Default)]
pub struct TransferControl {
    signal: Arc<AtomicU8>,
    pool: Arc<TransferPool>,
}
impl TransferControl {
    const RUN: u8 = 0;
    pub(super) const PAUSE: u8 = 1;
    pub(super) const CANCEL: u8 = 2;
    const PUBLISH: u8 = 3;
    pub(super) fn new(pool: Arc<TransferPool>) -> Self {
        Self {
            pool,
            signal: Arc::new(AtomicU8::new(Self::RUN)),
        }
    }
    pub(super) fn request(&self, next: u8) -> bool {
        let _guard = self.pool.state.lock().unwrap_or_else(|e| e.into_inner());
        let changed = self
            .signal
            .compare_exchange(Self::RUN, next, Ordering::AcqRel, Ordering::Acquire)
            .is_ok();
        self.pool.changed.notify_all();
        changed
    }
    pub fn interruption(&self) -> Option<TransferState> {
        match self.signal.load(Ordering::Acquire) {
            Self::PAUSE => Some(TransferState::Paused),
            Self::CANCEL => Some(TransferState::Cancelled),
            _ => None,
        }
    }
    pub fn stopped(&self) -> impl Fn() -> bool + 'static {
        let signal = self.signal.clone();
        move || matches!(signal.load(Ordering::Acquire), Self::PAUSE | Self::CANCEL)
    }
    pub fn begin_publish(&self) -> bool {
        self.request(Self::PUBLISH)
    }
    pub fn reserve_image(&self) -> bool {
        let mut state = self.pool.state.lock().unwrap_or_else(|e| e.into_inner());
        while self.interruption().is_none() {
            let (count, seconds) = (state.images, state.seconds);
            let delay = state
                .window
                .reserve(self.pool.start.elapsed(), count, seconds);
            if delay.is_zero() {
                return true;
            }
            state = self
                .pool
                .changed
                .wait_timeout(state, delay)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
        false
    }
    pub fn zip_slot(&self) -> Option<ZipSlot<'_>> {
        let mut state = self.pool.state.lock().unwrap_or_else(|e| e.into_inner());
        while state.writing >= state.zip && self.interruption().is_none() {
            state = self
                .pool
                .changed
                .wait(state)
                .unwrap_or_else(|e| e.into_inner());
        }
        if self.interruption().is_some() {
            return None;
        }
        state.writing += 1;
        Some(ZipSlot(&self.pool))
    }
}
pub struct ZipSlot<'a>(&'a TransferPool);
impl Drop for ZipSlot<'_> {
    fn drop(&mut self) {
        self.0
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .writing -= 1;
        self.0.changed.notify_all();
    }
}
