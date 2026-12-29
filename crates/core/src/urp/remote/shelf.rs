//! What both ends of a connection still know of earlier requests.
//!
//! The client server sends a text or an entry of the conversation once, under a number that it
//! picks, and later sends the number alone. Both ends keep a shelf and put the same things on it in
//! the same order, so a full shelf loses the same things at both ends: those that nobody used for
//! the longest time.
//!
//! A number never changes its meaning. Should the ends disagree after all, the far server does not
//! find a number and refuses the request, which then comes again in full. That costs one more
//! message and never gives a wrong conversation.

use std::collections::{BTreeMap, HashMap};

/// What an entry costs beside its bytes.
const OVERHEAD: usize = 128;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Key {
    /// An entry of the conversation, a tool, or the JSON text between two of them.
    Item(u32),
    /// A long string inside an item.
    Text(u32),
}

/// What a request does to the shelf, in the order of its bytes.
#[derive(Debug)]
pub(crate) enum Step<T> {
    Use(Key),
    Keep {
        key: Key,
        value: T,
        /// The length on the wire, which both ends see.
        size: usize,
        /// The texts of an item.
        texts: Vec<u32>,
    },
}

impl<T> Step<T> {
    pub(crate) fn map<U>(self, change: impl FnOnce(T) -> U) -> Step<U> {
        match self {
            Self::Use(key) => Step::Use(key),
            Self::Keep {
                key,
                value,
                size,
                texts,
            } => Step::Keep {
                key,
                value: change(value),
                size,
                texts,
            },
        }
    }
}

#[derive(Debug)]
struct Entry<T> {
    value: T,
    size: usize,
    texts: Vec<u32>,
    used: u64,
}

#[derive(Debug)]
pub(crate) struct Shelf<T> {
    entries: HashMap<Key, Entry<T>>,
    by_use: BTreeMap<u64, Key>,
    clock: u64,
    size: usize,
    limit: usize,
    was_cleared: bool,
}

impl<T> Shelf<T> {
    pub(crate) fn new(limit: usize) -> Self {
        Self {
            entries: HashMap::new(),
            by_use: BTreeMap::new(),
            clock: 0,
            size: 0,
            limit,
            was_cleared: false,
        }
    }

    pub(crate) fn get(&self, key: Key) -> Option<&T> {
        self.entries.get(&key).map(|entry| &entry.value)
    }

    pub(crate) fn apply(&mut self, step: Step<T>) {
        match step {
            Step::Use(key) => self.touch(key),
            Step::Keep {
                key,
                value,
                size,
                texts,
            } => {
                self.remove(key);
                let size = size + OVERHEAD;
                self.size += size;
                let entry = Entry {
                    value,
                    size,
                    texts,
                    // Nothing was used at this time, so `touch` leaves the other entries alone.
                    used: 0,
                };
                self.entries.insert(key, entry);
                self.touch(key);
            }
        }
    }

    /// An item leaves the shelf before the texts in it, because it is useless without them.
    fn touch(&mut self, key: Key) {
        let Some(entry) = self.entries.get_mut(&key) else {
            return;
        };
        self.clock += 1;
        self.by_use.remove(&entry.used);
        entry.used = self.clock;
        self.by_use.insert(self.clock, key);
        for text in entry.texts.clone() {
            self.touch(Key::Text(text));
        }
    }

    /// Makes room at the end of a request, and hands out what is gone.
    pub(crate) fn trim(&mut self) -> Vec<(Key, T)> {
        let mut gone = Vec::new();
        while self.size > self.limit
            && let Some((_, key)) = self.by_use.first_key_value()
        {
            let key = *key;
            gone.extend(self.remove(key).map(|value| (key, value)));
        }
        gone
    }

    fn remove(&mut self, key: Key) -> Option<T> {
        let entry = self.entries.remove(&key)?;
        self.by_use.remove(&entry.used);
        self.size -= entry.size;
        Some(entry.value)
    }

    pub(crate) fn clear(&mut self) {
        self.entries.clear();
        self.by_use.clear();
        self.size = 0;
        self.was_cleared = true;
    }

    /// Whether the other end has to hear that the shelf was cleared.
    pub(crate) fn take_cleared(&mut self) -> bool {
        std::mem::take(&mut self.was_cleared)
    }
}
