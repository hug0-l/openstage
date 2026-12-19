//! OpenStage core: clean-room reimplementation of the live production engine.
pub mod actions;
pub mod audio_analyze;
pub mod audio_meter;
pub mod automation;
pub mod av_sync;
pub mod commands;
pub mod commands_list;
pub mod descriptor;
pub mod document;
pub mod encoder_catalog;
pub mod http;
pub mod http_server;
pub mod hwaccel;
pub mod latency;
pub mod multistream;
pub mod naming;
pub mod outbound;
pub mod outputs;
pub mod playlists;
pub mod pm_rpc;
pub mod presets;
pub mod program;
pub mod publish;
pub mod settings;
#[cfg(windows)]
pub mod shm_mmap;
pub mod shm_queue;
pub mod snapshot;
pub mod stats;
pub mod stinger;
pub mod tasks;
pub mod transition;
pub mod transition_bank;
pub mod ui;
pub mod uri;
pub mod webhook;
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

/// Runtime context handed to context-aware command handlers.  Core commands use it
/// to mutate the open document, playback state and output state; plain commands
/// registered with [`CommandRegistry::register`] ignore it.
pub struct CommandContext<'a> {
    pub doc: Option<&'a mut crate::document::Document>,
    pub playback: &'a mut crate::commands::PlaybackState,
    pub outputs: &'a mut crate::outputs::OutputState,
    pub now_ms: u64,
}

type Handler = Box<dyn FnMut(&mut CommandContext<'_>) + Send>;

enum Slot {
    Empty,
    Occupied(u64, String, Handler),
}

/// Open-addressed command-name -> handler table (linear probing, power-of-two capacity,
/// load factor <= 0.5).  `register` / `register_with` replace an existing handler with
/// the same name.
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

    pub fn register(&mut self, name: impl Into<String>, mut handler: impl FnMut() + Send + 'static) {
        self.register_with(name, move |_ctx| handler());
    }

    /// Register a handler that can act on the runtime [`CommandContext`].
    pub fn register_with(
        &mut self,
        name: impl Into<String>,
        handler: impl FnMut(&mut CommandContext<'_>) + Send + 'static,
    ) {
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

    /// `true` when `name` is registered.
    pub fn contains(&self, name: &str) -> bool {
        self.find_slot(fnv1a64(name.as_bytes()), name).is_some()
    }

    /// Registered names in sorted order.
    pub fn names(&self) -> Vec<String> {
        let mut out: Vec<String> = self
            .slots
            .iter()
            .filter_map(|slot| match slot {
                Slot::Occupied(_, name, _) => Some(name.clone()),
                Slot::Empty => None,
            })
            .collect();
        out.sort();
        out
    }

    /// Trigger `name` with a scratch context (for callers without server state).
    pub fn trigger(&mut self, name: &str) -> bool {
        let mut playback = crate::commands::PlaybackState::default();
        let mut outputs = crate::outputs::OutputState::new();
        let mut ctx = CommandContext { doc: None, playback: &mut playback, outputs: &mut outputs, now_ms: 0 };
        self.trigger_with(name, &mut ctx)
    }

    /// Trigger `name` against a live runtime context.  Returns `false` for unknown names.
    pub fn trigger_with(&mut self, name: &str, ctx: &mut CommandContext<'_>) -> bool {
        let hash = fnv1a64(name.as_bytes());
        match self.find_slot(hash, name) {
            Some(idx) => {
                if let Slot::Occupied(_, _, handler) = &mut self.slots[idx] {
                    handler(ctx);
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
