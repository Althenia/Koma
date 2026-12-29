use std::{
    collections::HashMap,
    hash::Hash,
    time::{Duration, Instant},
};

struct Entry<V> {
    value: Option<V>,
    bytes: u64,
    stored: Instant,
    frame: u64,
    used: u64,
}

pub struct Held {
    pub failed: bool,
    pub shown: bool,
    pub age: Duration,
}

pub struct Cache<K, V> {
    entries: HashMap<K, Entry<V>>,
    limit: u64,
    bytes: u64,
    frame: u64,
    uses: u64,
}

impl<K: Clone + Eq + Hash, V> Cache<K, V> {
    pub fn new(limit: u64) -> Self {
        Self {
            entries: HashMap::new(),
            limit,
            bytes: 0,
            frame: 0,
            uses: 0,
        }
    }

    pub fn bytes(&self) -> u64 {
        self.bytes
    }

    pub fn next_frame(&mut self) {
        self.frame += 1;
    }

    pub fn get(&mut self, key: &K) -> Option<Option<&V>> {
        let entry = self.entries.get_mut(key)?;
        self.uses += 1;
        entry.used = self.uses;
        entry.frame = self.frame;
        Some(entry.value.as_ref())
    }

    pub fn peek(&self, key: &K) -> Option<Option<&V>> {
        self.entries.get(key).map(|entry| entry.value.as_ref())
    }

    pub fn insert(&mut self, key: K, value: Option<V>, bytes: u64) -> Vec<V> {
        self.uses += 1;
        self.bytes += bytes;
        let replaced = self.entries.insert(
            key,
            Entry {
                value,
                bytes,
                stored: Instant::now(),
                frame: self.frame,
                used: self.uses,
            },
        );
        let mut out = Vec::new();
        if let Some(entry) = replaced {
            self.bytes -= entry.bytes;
            out.extend(entry.value);
        }
        while self.bytes > self.limit {
            let oldest = self
                .entries
                .iter()
                .filter(|(_, entry)| entry.bytes > 0 && entry.frame + 1 < self.frame)
                .min_by_key(|(_, entry)| entry.used)
                .map(|(key, _)| key.clone());
            let Some(entry) = oldest.and_then(|key| self.entries.remove(&key)) else {
                break;
            };
            self.bytes -= entry.bytes;
            out.extend(entry.value);
        }
        out
    }

    pub fn remove(&mut self, gone: impl Fn(&K, &Held) -> bool) -> Vec<V> {
        let (frame, bytes) = (self.frame, &mut self.bytes);
        self.entries
            .extract_if(|key, entry| {
                let held = Held {
                    failed: entry.value.is_none(),
                    shown: entry.frame + 1 >= frame,
                    age: entry.stored.elapsed(),
                };
                gone(key, &held)
            })
            .filter_map(|(_, entry)| {
                *bytes -= entry.bytes;
                entry.value
            })
            .collect()
    }
}
