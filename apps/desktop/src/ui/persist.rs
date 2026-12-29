use super::*;
use async_channel::Receiver;
use koma_desktop::saving::Saver;

pub(super) struct Writer {
    saver: Saver,
    wake: Sender<()>,
}

impl Writer {
    pub(super) fn start(cx: &Context<Desk>) -> Self {
        let (wake, changes) = async_channel::bounded::<()>(1);
        let (tell, results) = async_channel::unbounded();
        cx.spawn(async move |this, c| {
            let timers = c.background_executor().clone();
            while let Ok(wait) =
                this.update(c, |s, _| s.writer.saver.step(&mut s.lib, Instant::now()))
            {
                match wait {
                    Some(wait) => {
                        let _ = changes.recv().with_timeout(wait, &timers).await;
                    }
                    None => {
                        if changes.recv().await.is_err() {
                            break;
                        }
                    }
                }
            }
        })
        .detach();
        cx.spawn(async move |this, c| {
            while let Ok(saved) = results.recv().await {
                let shown = this.update(c, |s, c| {
                    s.save_error = !saved;
                    if !saved {
                        s.note_save_failure();
                    }
                    c.notify();
                });
                if shown.is_err() {
                    break;
                }
            }
        })
        .detach();
        Self {
            saver: Saver::new(state(), move |saved| {
                let _ = tell.try_send(saved);
            }),
            wake,
        }
    }

    pub(super) fn changed(&mut self) {
        self.saver.changed(Instant::now());
        let _ = self.wake.try_send(());
    }

    pub(super) fn hurry(&mut self) {
        self.saver.hurry(Instant::now());
        let _ = self.wake.try_send(());
    }

    pub(super) fn changes(&self) -> u64 {
        self.saver.changes()
    }

    pub(super) fn start_over(&mut self) {
        self.saver.start_over();
    }

    pub(super) fn copy(&mut self) -> Receiver<Library> {
        let (tell, copy) = async_channel::bounded(1);
        self.saver.copy(move |lib| {
            let _ = tell.try_send(lib);
        });
        let _ = self.wake.try_send(());
        copy
    }

    pub(super) fn finish(&mut self, lib: &Library) -> bool {
        self.saver.finish(lib)
    }
}
