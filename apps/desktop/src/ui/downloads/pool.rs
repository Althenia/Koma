use std::sync::{Arc, Mutex, mpsc};
use std::thread;

type Job = Box<dyn FnOnce() + Send>;

pub(super) struct Pool(mpsc::Sender<Job>);

impl Pool {
    pub(super) fn new(name: &str, threads: usize) -> Self {
        let (jobs, inbox) = mpsc::channel::<Job>();
        let inbox = Arc::new(Mutex::new(inbox));
        for _ in 0..threads {
            let inbox = Arc::clone(&inbox);
            let _ = thread::Builder::new().name(name.into()).spawn(move || {
                loop {
                    let next = inbox.lock().map(|inbox| inbox.recv());
                    let Ok(Ok(job)) = next else {
                        return;
                    };
                    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job));
                }
            });
        }
        Self(jobs)
    }
    pub(super) fn run(&self, job: impl FnOnce() + Send + 'static) {
        let _ = self.0.send(Box::new(job));
    }
}
