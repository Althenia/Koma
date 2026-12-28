use super::*;
use koma_desktop::profile::Profile;
use std::sync::{Mutex, mpsc};

pub(super) struct Writer {
    next: Arc<Mutex<Option<Library>>>,
    wake: Option<mpsc::SyncSender<()>>,
    worker: Option<thread::JoinHandle<bool>>,
}
impl Writer {
    pub(super) fn start(tx: Sender<Event>) -> Self {
        let next = Arc::new(Mutex::new(None));
        let data = Arc::clone(&next);
        let (wake, rx) = mpsc::sync_channel(1);
        let worker = thread::spawn(move || {
            let mut saved = true;
            while rx.recv().is_ok() {
                let snapshot = data.lock().unwrap().take();
                if let Some(snapshot) = snapshot {
                    saved = Profile::save(&state(), &snapshot).is_ok();
                    if !saved {
                        let _ = tx.try_send(Event::SaveFailed);
                    }
                }
            }
            saved
        });
        Self {
            next,
            wake: Some(wake),
            worker: Some(worker),
        }
    }
    pub(super) fn save(&self, lib: &Library) {
        *self.next.lock().unwrap() = Some(lib.clone());
        if let Some(tx) = &self.wake {
            let _ = tx.try_send(());
        }
    }
    pub(super) fn finish(&mut self) -> bool {
        self.wake.take();
        self.worker
            .take()
            .is_none_or(|worker| worker.join().unwrap_or(false))
    }
}
impl Drop for Writer {
    fn drop(&mut self) {
        self.finish();
    }
}
