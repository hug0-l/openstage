//! OpenStage core: clean-room reimplementation of the Wirecast-class live production engine.
pub mod automation;
pub mod descriptor;
pub mod document;
pub mod latency;
pub mod presets;
pub mod xml;
pub use document::{Asset, Document, Shot, DEFAULT_LAYERS, TRANSITION_SPEEDS};

use std::collections::HashMap;

#[derive(Default)]
pub struct CommandRegistry {
    handlers: HashMap<String, Box<dyn FnMut() + Send>>,
}

impl CommandRegistry {
    pub fn new() -> Self { Self::default() }
    pub fn register(&mut self, name: impl Into<String>, handler: impl FnMut() + Send + 'static) {
        self.handlers.insert(name.into(), Box::new(handler));
    }
    pub fn trigger(&mut self, name: &str) -> bool {
        match self.handlers.get_mut(name) {
            Some(h) => { h(); true }
            None => false,
        }
    }
    pub fn len(&self) -> usize { self.handlers.len() }
    pub fn is_empty(&self) -> bool { self.handlers.is_empty() }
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
}
