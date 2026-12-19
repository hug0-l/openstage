//! Recovered transition-bank defaults and cut/interpolator rules.
//!
//! * Three slots with unique ids defaulting to `"-- SMOOTH --"`; the selected slot
//!   defaults to index **1**.
//! * A transition whose interpolator/id is `"-- CUT --"` has duration 0.
//! * Otherwise the duration comes from the transition object; missing durations
//!   default to 1,000,000 µs (1.0 s). The default interpolator name is
//!   `"linear_interpolator"`.
//! * Playlist/auto-advance transitions default to `"-- CUT --"`.
//! * AB swap events store `"A_transition"` or `"B_transition"`; `A_transition` is
//!   also the name of the per-shot transition key.

use serde_json::{json, Value};

pub const SMOOTH_ID: &str = "-- SMOOTH --";
pub const CUT_ID: &str = "-- CUT --";
pub const DEFAULT_DURATION_US: u32 = 1_000_000;
pub const DEFAULT_INTERPOLATOR: &str = "linear_interpolator";
pub const DEFAULT_SELECTED_SLOT: u8 = 1;
pub const TRANSITION_SPEED_US: [(&str, u32); 5] = [
    ("slowest", 4_000_000),
    ("slow", 2_000_000),
    ("normal", 1_000_000),
    ("fast", 333_333),
    ("fastest", 166_666),
];
pub const STINGER_LONG_WARNING_SECS: f64 = 5.0;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransitionBank {
    pub unique_ids: [String; 3],
    pub selected: u8,
}

impl Default for TransitionBank {
    fn default() -> Self {
        Self {
            unique_ids: [SMOOTH_ID.to_string(), SMOOTH_ID.to_string(), SMOOTH_ID.to_string()],
            selected: DEFAULT_SELECTED_SLOT,
        }
    }
}

impl TransitionBank {
    pub fn selected_id(&self) -> &str {
        &self.unique_ids[(self.selected as usize).min(2)]
    }

    pub fn select(&mut self, slot: u8) -> Result<(), String> {
        if slot > 2 {
            return Err(format!("transition slot {slot} out of range 0..=2"));
        }
        self.selected = slot;
        Ok(())
    }

    /// Serialise into document member names `transition_0_unique_id`.. and
    /// `transition_selected` (omitted when it equals the default 1).
    pub fn to_document_fields(&self) -> serde_json::Map<String, Value> {
        let mut m = serde_json::Map::new();
        for (i, id) in self.unique_ids.iter().enumerate() {
            m.insert(format!("transition_{i}_unique_id"), json!(id));
        }
        if self.selected != DEFAULT_SELECTED_SLOT {
            m.insert("transition_selected".into(), json!(self.selected));
        }
        m
    }

    /// Read document fields, applying recovered defaults for missing members.
    pub fn from_document_fields(m: &serde_json::Map<String, Value>) -> Self {
        let mut bank = Self::default();
        for i in 0..3 {
            if let Some(id) = m.get(&format!("transition_{i}_unique_id")).and_then(Value::as_str) {
                bank.unique_ids[i] = id.to_string();
            }
        }
        if let Some(sel) = m.get("transition_selected").and_then(|v| {
            v.as_u64()
                .or_else(|| v.as_str().and_then(|s| s.trim().parse::<u64>().ok()))
        }) {
            bank.selected = sel.min(2) as u8;
        }
        bank
    }

    /// Merge the bank fields into a `.wcst` `<document>` attribute list:
    /// `transition_0..2_unique_id` are always written (default `"-- SMOOTH --"`);
    /// `transition_selected` is omitted when it equals the default slot `1`.
    /// Any previous bank attributes are replaced so the result round-trips.
    pub fn merge_root_attrs(&self, attrs: &[(String, String)]) -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> = attrs
            .iter()
            .filter(|(k, _)| !is_document_field(k))
            .cloned()
            .collect();
        for (k, v) in self.to_document_fields() {
            let text = match v {
                Value::String(s) => s,
                other => other.to_string(),
            };
            out.push((k, text));
        }
        out
    }

    /// Build a bank from `.wcst` root attributes (string values accepted).
    pub fn from_root_attrs(attrs: &[(String, String)]) -> Self {
        let mut map = serde_json::Map::new();
        for (k, v) in attrs {
            if k.starts_with("transition_") {
                let value = match v.trim().parse::<u64>() {
                    Ok(n) if k == "transition_selected" => json!(n),
                    _ => json!(v),
                };
                map.insert(k.clone(), value);
            }
        }
        Self::from_document_fields(&map)
    }
}

/// Resolve the effective duration for a transition id/object.
pub fn transition_duration_us(unique_id: &str, object_duration_us: Option<u32>) -> u32 {
    if unique_id == CUT_ID {
        0
    } else {
        match object_duration_us {
            Some(d) if d != 0 => d,
            _ => DEFAULT_DURATION_US,
        }
    }
}

/// Resolve the interpolator name (defaults to `linear_interpolator`).
pub fn transition_interpolator(unique_id: &str, object_interpolator: Option<&str>) -> String {
    match object_interpolator {
        Some(name) if !name.is_empty() => name.to_string(),
        _ if unique_id == CUT_ID => CUT_ID.to_string(),
        _ => DEFAULT_INTERPOLATOR.to_string(),
    }
}

/// Playlist/auto-advance transition default.
pub fn playlist_transition_default() -> &'static str {
    CUT_ID
}

/// Linear interpolator curve (the default recovered curve; the `(t, from, to)`
/// signature is the documented shape).
pub fn linear_interpolator(t: f32, from: f32, to: f32) -> f32 {
    if t <= 0.0 {
        from
    } else if t >= 1.0 {
        to
    } else {
        from + (to - from) * t
    }
}

/// AB swap transition key name; `direction_b` selects `B_transition`.
pub fn ab_transition_key(direction_b: bool) -> &'static str {
    if direction_b {
        "B_transition"
    } else {
        "A_transition"
    }
}

/// `true` for the `.wcst` `<document>` attribute names owned by the transition
/// bank (`transition_selected`, `transition_0/1/2_unique_id`). Those attributes
/// are stored on [`TransitionBank`] and merged back on write.
pub fn is_document_field(key: &str) -> bool {
    key == "transition_selected"
        || matches!(key, "transition_0_unique_id" | "transition_1_unique_id" | "transition_2_unique_id")
}

/// Stinger movie longer than 5 s triggers only a warning, not a hard reject.
pub fn stinger_length_warning(duration_secs: f64) -> Option<&'static str> {
    crate::stinger::stinger_length_warning(duration_secs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_and_document_fields() {
        let bank = TransitionBank::default();
        assert_eq!(bank.unique_ids, [SMOOTH_ID, SMOOTH_ID, SMOOTH_ID]);
        assert_eq!(bank.selected, 1);
        assert_eq!(bank.selected_id(), SMOOTH_ID);
        let m = bank.to_document_fields();
        assert_eq!(m["transition_0_unique_id"], "-- SMOOTH --");
        assert_eq!(m["transition_2_unique_id"], "-- SMOOTH --");
        assert!(!m.contains_key("transition_selected"));
        let mut m2 = m.clone();
        m2.insert("transition_selected".into(), json!(2));
        m2.insert("transition_2_unique_id".into(), json!(CUT_ID));
        let restored = TransitionBank::from_document_fields(&m2);
        assert_eq!(restored.selected, 2);
        assert_eq!(restored.selected_id(), CUT_ID);
    }

    #[test]
    fn cut_has_zero_duration_and_missing_durations_default_to_one_second() {
        assert_eq!(transition_duration_us(CUT_ID, Some(2_000_000)), 0);
        assert_eq!(transition_duration_us(SMOOTH_ID, None), 1_000_000);
        assert_eq!(transition_duration_us(SMOOTH_ID, Some(0)), 1_000_000);
        assert_eq!(transition_duration_us("stinger", Some(333_333)), 333_333);
        assert_eq!(transition_interpolator(SMOOTH_ID, None), "linear_interpolator");
        assert_eq!(transition_interpolator(SMOOTH_ID, Some("ease")), "ease");
        assert_eq!(transition_interpolator(CUT_ID, None), CUT_ID);
        assert_eq!(playlist_transition_default(), "-- CUT --");
        assert_eq!(ab_transition_key(false), "A_transition");
        assert_eq!(ab_transition_key(true), "B_transition");
        assert_eq!(stinger_length_warning(3.0), None);
        assert_eq!(stinger_length_warning(6.0), Some("may not be suitable"));
        let speeds: Vec<(&str, u32)> = TRANSITION_SPEED_US.to_vec();
        assert_eq!(speeds[0], ("slowest", 4_000_000));
        assert_eq!(speeds[4], ("fastest", 166_666));
    }

    #[test]
    fn root_attrs_roundtrip_and_selected_string_parsing() {
        let mut bank = TransitionBank::default();
        bank.unique_ids[1] = CUT_ID.to_string();
        bank.unique_ids[2] = "custom_stinger".to_string();
        assert_eq!(bank.selected, 1);
        let merged = bank.merge_root_attrs(&[("version".into(), "4".into()), ("transition_9_unique_id".into(), "keep".into())]);
        assert_eq!(merged.iter().filter(|(k, _)| k == "transition_0_unique_id").count(), 1);
        assert!(!merged.iter().any(|(k, _)| k == "transition_selected"));
        let restored = TransitionBank::from_root_attrs(&merged);
        assert_eq!(restored, bank);
        assert!(merged.iter().any(|(k, v)| k == "transition_9_unique_id" && v == "keep"));
        let with_sel: Vec<(String, String)> = merged
            .iter()
            .cloned()
            .chain(std::iter::once(("transition_selected".into(), "2".into())))
            .collect();
        let restored = TransitionBank::from_root_attrs(&with_sel);
        assert_eq!(restored.selected, 2);
        assert_eq!(restored.selected_id(), "custom_stinger");
        // Re-merging replaces the previous selected value.
        let remerged = restored.merge_root_attrs(&with_sel);
        assert_eq!(remerged.iter().filter(|(k, _)| k == "transition_selected").count(), 1);
        assert!(remerged.iter().any(|(k, v)| k == "transition_selected" && v == "2"));
    }

    #[test]
    fn linear_interpolator_clamps() {
        assert_eq!(linear_interpolator(-1.0, 2.0, 4.0), 2.0);
        assert_eq!(linear_interpolator(0.5, 2.0, 4.0), 3.0);
        assert_eq!(linear_interpolator(2.0, 2.0, 4.0), 4.0);
    }
}
