//! OpenStage core: clean-room reimplementation of the Wirecast-class live production engine.
pub mod actions;
pub mod automation;
pub mod descriptor;
pub mod document;
pub mod http;
pub mod http_server;
pub mod latency;
pub mod outputs;
pub mod playlists;
pub mod presets;
pub mod settings;
pub mod snapshot;
pub mod tasks;
pub mod transition;
pub mod ui;
pub mod uri;
pub mod xml;
pub use document::{Asset, Document, Shot, DEFAULT_LAYERS, TRANSITION_SPEEDS};
pub use outputs::{OutputState, Recording};
pub use playlists::{default_playlists, Playlist};
pub use transition::{speed_duration_ms, TransitionRunner, SPEED_DURATIONS_MS};

/// FNV-1a 64-bit hash (the command-name hash function verified in the reference host,
/// see cleanroom-spec §7f; OpenStage uses the same mechanism for its own command table).
pub fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

type Handler = Box<dyn FnMut() + Send>;

enum Slot {
    Empty,
    Occupied(u64, String, Handler),
}

/// Open-addressed command-name -> handler table (linear probing, power-of-two capacity,
/// load factor <= 0.5).  `register` replaces an existing handler with the same name.
pub struct CommandRegistry {
    slots: Vec<Slot>,
    len: usize,
}

impl Default for CommandRegistry {
    fn default() -> Self { Self::new() }
}

impl CommandRegistry {
    pub fn new() -> Self {
        Self { slots: (0..64).map(|_| Slot::Empty).collect(), len: 0 }
    }

    fn find_slot(&self, hash: u64, name: &str) -> Option<usize> {
        let mask = self.slots.len() - 1;
        let mut idx = (hash as usize) & mask;
        loop {
            match &self.slots[idx] {
                Slot::Empty => return None,
                Slot::Occupied(h, n, _) if *h == hash && n == name => return Some(idx),
                Slot::Occupied(..) => idx = (idx + 1) & mask,
            }
        }
    }

    fn grow(&mut self) {
        let new_len = self.slots.len() * 2;
        let mut new_slots: Vec<Slot> = (0..new_len).map(|_| Slot::Empty).collect();
        let old = std::mem::replace(&mut self.slots, Vec::new());
        let mask = new_len - 1;
        for slot in old {
            if let Slot::Occupied(h, n, handler) = slot {
                let mut idx = (h as usize) & mask;
                while !matches!(new_slots[idx], Slot::Empty) {
                    idx = (idx + 1) & mask;
                }
                new_slots[idx] = Slot::Occupied(h, n, handler);
            }
        }
        self.slots = new_slots;
    }

    pub fn register(&mut self, name: impl Into<String>, handler: impl FnMut() + Send + 'static) {
        let name = name.into();
        let hash = fnv1a64(name.as_bytes());
        if let Some(idx) = self.find_slot(hash, &name) {
            self.slots[idx] = Slot::Occupied(hash, name, Box::new(handler));
            return;
        }
        if (self.len + 1) * 2 > self.slots.len() {
            self.grow();
        }
        let mask = self.slots.len() - 1;
        let mut idx = (hash as usize) & mask;
        while !matches!(self.slots[idx], Slot::Empty) {
            idx = (idx + 1) & mask;
        }
        self.slots[idx] = Slot::Occupied(hash, name, Box::new(handler));
        self.len += 1;
    }

    pub fn trigger(&mut self, name: &str) -> bool {
        let hash = fnv1a64(name.as_bytes());
        match self.find_slot(hash, name) {
            Some(idx) => {
                if let Slot::Occupied(_, _, handler) = &mut self.slots[idx] {
                    handler();
                }
                true
            }
            None => false,
        }
    }

    pub fn len(&self) -> usize { self.len }
    pub fn is_empty(&self) -> bool { self.len == 0 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, atomic::{AtomicUsize, Ordering}};

    #[test]
    fn command_registry_dispatch() {
        let mut reg = CommandRegistry::new();
        let n = Arc::new(AtomicUsize::new(0));
        let n2 = n.clone();
        reg.register("cmd_switch_go", move || { n2.fetch_add(1, Ordering::SeqCst); });
        assert!(reg.trigger("cmd_switch_go"));
        assert!(!reg.trigger("cmd_missing"));
        assert_eq!(n.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn fnv1a64_known_vectors_and_growth() {
        assert_eq!(fnv1a64(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fnv1a64(b"a"), 0xaf63_dc4c_8601_ec8c);
        assert_eq!(fnv1a64(b"foobar"), 0x8594_4171_f739_67e8);
        let mut reg = CommandRegistry::new();
        let n = Arc::new(AtomicUsize::new(0));
        for i in 0..200 {
            let c = n.clone();
            reg.register(format!("cmd_test_{i}"), move || { c.fetch_add(1, Ordering::SeqCst); });
        }
        assert_eq!(reg.len(), 200);
        for i in 0..200 { assert!(reg.trigger(&format!("cmd_test_{i}"))); }
        assert_eq!(n.load(Ordering::SeqCst), 200);
        assert!(!reg.trigger("cmd_test_200"));
        // re-registering replaces the handler instead of growing the table
        let m = Arc::new(AtomicUsize::new(0));
        let m2 = m.clone();
        reg.register("cmd_test_0", move || { m2.fetch_add(1, Ordering::SeqCst); });
        assert_eq!(reg.len(), 200);
        assert!(reg.trigger("cmd_test_0"));
        assert_eq!(m.load(Ordering::SeqCst), 1);
    }
}
