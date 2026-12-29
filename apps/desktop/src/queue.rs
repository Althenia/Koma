use std::{
    cmp::Reverse,
    collections::HashMap,
    hash::Hash,
    sync::{Arc, Condvar, Mutex, MutexGuard},
};

pub trait Job {
    fn stop(&self);
}

struct Entry<J> {
    job: Arc<J>,
    asked: u64,
    turn: u64,
    running: bool,
}

struct State<K, J> {
    entries: HashMap<K, Entry<J>>,
    frame: u64,
    turn: u64,
    paused: bool,
    closed: bool,
}

pub struct Queue<K, J> {
    state: Mutex<State<K, J>>,
    ready: Condvar,
}

impl<K, J> Default for Queue<K, J> {
    fn default() -> Self {
        Self {
            state: Mutex::new(State {
                entries: HashMap::new(),
                frame: 0,
                turn: 0,
                paused: false,
                closed: false,
            }),
            ready: Condvar::new(),
        }
    }
}

impl<K: Clone + Eq + Hash, J: Job> Queue<K, J> {
    fn state(&self) -> MutexGuard<'_, State<K, J>> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn ask(&self, key: &K, job: impl FnOnce() -> J) {
        let mut state = self.state();
        if state.paused || state.closed {
            return;
        }
        state.turn += 1;
        let (frame, turn) = (state.frame, state.turn);
        if let Some(entry) = state.entries.get_mut(key) {
            if entry.asked != frame {
                entry.asked = frame;
                entry.turn = turn;
            }
            return;
        }
        state.entries.insert(
            key.clone(),
            Entry {
                job: Arc::new(job()),
                asked: frame,
                turn,
                running: false,
            },
        );
        self.ready.notify_one();
    }

    pub fn next_frame(&self) {
        let mut state = self.state();
        state.frame += 1;
        let frame = state.frame;
        drop_jobs(&mut state, |_, entry| entry.asked + 1 < frame);
    }

    pub fn take(&self) -> Option<(K, Arc<J>)> {
        let mut state = self.state();
        loop {
            if state.closed {
                return None;
            }
            let next = state
                .entries
                .iter_mut()
                .filter(|(_, entry)| !entry.running)
                .max_by_key(|(_, entry)| (entry.asked, Reverse(entry.turn)));
            if let Some((key, entry)) = next {
                entry.running = true;
                return Some((key.clone(), entry.job.clone()));
            }
            state = self.ready.wait(state).unwrap_or_else(|e| e.into_inner());
        }
    }

    pub fn wants(&self, key: &K, job: &Arc<J>) -> bool {
        self.state()
            .entries
            .get(key)
            .is_some_and(|entry| Arc::ptr_eq(&entry.job, job))
    }

    pub fn finish(&self, key: &K, job: &Arc<J>) -> bool {
        let wanted = self.wants(key, job);
        if wanted {
            self.state().entries.remove(key);
        }
        wanted
    }

    pub fn cancel(&self, gone: impl Fn(&K) -> bool) {
        drop_jobs(&mut self.state(), |key, _| gone(key));
    }

    pub fn pause(&self, paused: bool) {
        let mut state = self.state();
        state.paused = paused;
        if paused {
            drop_jobs(&mut state, |_, _| true);
        }
    }

    pub fn close(&self) {
        let mut state = self.state();
        state.closed = true;
        drop_jobs(&mut state, |_, _| true);
        self.ready.notify_all();
    }
}

fn drop_jobs<K, J: Job>(state: &mut State<K, J>, gone: impl Fn(&K, &Entry<J>) -> bool) {
    state.entries.retain(|key, entry| {
        let gone = gone(key, entry);
        if gone {
            entry.job.stop();
        }
        !gone
    });
}
