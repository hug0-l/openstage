//! Recovered output naming, snapshot naming and desired-state helpers.
//!
//! * Default recordings directory `D:\the original production app Recordings` (configurable).
//! * Default recording name `MyStream.<ext>` (e.g. `MyStream.wmv`).
//! * Filename modes: `auto_increment` (default), `timestamp`, `filename_only`.
//! * Snapshot name format `"{} preview {}_{}{:02d}.png"` with `-` and `:` stripped
//!   from the timestamp, stored in the snapshots directory (fallback
//!   `Desktop/the original production app Snapshots`).
//! * Desired-state scripting setters parse `on` / `start` as true; anything else is
//!   false. Output kinds: 1 record, 2 broadcast. Broadcast button colours map
//!   0 off, 1..=5 green, 6 yellow.

use serde_json::Value;

pub const DEFAULT_RECORDINGS_DIR: &str = r"D:\Wirecast Recordings";
pub const DEFAULT_FILE_STEM: &str = "MyStream";
pub const DEFAULT_SNAPSHOT_STEM: &str = "Snapshot";
pub const DEFAULT_SNAPSHOTS_FALLBACK: &str = r"Desktop\Wirecast Snapshots";
pub const OUTPUT_KIND_RECORD: u8 = 1;
pub const OUTPUT_KIND_BROADCAST: u8 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilenameMode {
    AutoIncrement,
    Timestamp,
    FilenameOnly,
}

impl Default for FilenameMode {
    fn default() -> Self {
        Self::AutoIncrement
    }
}

impl FilenameMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::AutoIncrement => "auto_increment",
            Self::Timestamp => "timestamp",
            Self::FilenameOnly => "filename_only",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "auto_increment" | "autoincrement" => Some(Self::AutoIncrement),
            "timestamp" => Some(Self::Timestamp),
            "filename_only" | "filenameonly" => Some(Self::FilenameOnly),
            _ => None,
        }
    }
}

/// Default recording file name for an extension: `MyStream.<ext>`.
pub fn default_recording_file(ext: &str) -> String {
    let ext = ext.trim().trim_start_matches('.');
    format!("{DEFAULT_FILE_STEM}.{ext}")
}

/// Resolve a recording target path. Suffix algorithms for auto-increment and
/// timestamp modes were not recovered; we use a deterministic counter / `_N` only
/// when the caller supplies one.
pub fn resolve_recording_file(dir: &str, ext: &str, mode: FilenameMode, suffix: Option<&str>) -> String {
    let base = default_recording_file(ext);
    let name = match (mode, suffix) {
        (FilenameMode::FilenameOnly, _) | (_, None) => base,
        (FilenameMode::AutoIncrement, Some(s)) => {
            let stem = DEFAULT_FILE_STEM;
            format!("{stem}_{s}.{}", ext.trim().trim_start_matches('.'))
        }
        (FilenameMode::Timestamp, Some(s)) => {
            let stem = DEFAULT_FILE_STEM;
            format!("{stem}_{}.{}", strip_separators(s), ext.trim().trim_start_matches('.'))
        }
    };
    if dir.trim().is_empty() {
        name
    } else {
        format!("{}\\{}", dir.trim_end_matches(['\\', '/']), name)
    }
}

/// Strip `-` and `:` from a timestamp string (recovered snapshot naming step).
pub fn strip_separators(s: &str) -> String {
    s.chars().filter(|c| *c != '-' && *c != ':').collect()
}

/// Snapshot file name: `"{} preview {}_{}{:02d}.png"` then strip `-` and `:`.
/// `parts` supplies date `YYYY-MM-DD`, time `HH:MM:SS` and an optional frame index
/// (defaults to 0).
pub fn snapshot_file_name(stem: &str, date: &str, time: &str, frame: u32) -> String {
    let raw = format!(
        "{} preview {}_{}{:02}.png",
        stem,
        strip_separators(date),
        strip_separators(time),
        frame
    );
    strip_separators(&raw)
}

/// Default snapshots folder given the desktop directory.
pub fn default_snapshots_dir(desktop: &str) -> String {
    let desktop = desktop.trim_end_matches(['\\', '/']);
    if desktop.is_empty() {
        DEFAULT_SNAPSHOTS_FALLBACK.replace('\\', "/")
    } else if cfg!(windows) {
        format!("{desktop}\\Wirecast Snapshots")
    } else {
        format!("{desktop}/Wirecast Snapshots")
    }
}

/// Parse the scripting desired state: `on` / `start` mean true; else false.
pub fn parse_desired_state(raw: &str) -> bool {
    matches!(raw.trim().to_ascii_lowercase().as_str(), "on" | "start")
}

/// Output presence predicate: kind 1 = record, 2 = broadcast.
pub fn output_type_present(state: &Value, kind: u8) -> bool {
    let key = match kind {
        OUTPUT_KIND_RECORD => ["recording", "record"],
        OUTPUT_KIND_BROADCAST => ["broadcasting", "broadcast"],
        _ => return false,
    };
    key.iter().any(|k| state.get(*k).and_then(Value::as_bool).unwrap_or(false))
}

/// Broadcast button colour index: 0 off; 1..=5 green; 6 yellow.
pub fn broadcast_button_colour_code(state_code: u8) -> u8 {
    if state_code == 0 {
        0
    } else if state_code <= 5 {
        1
    } else {
        6
    }
}

/// Idempotent ensure-state decision: returns `Some(should_toggle)` only when the
/// current state differs from the desired state.
pub fn ensure_output_state(current: bool, raw_desired: &str) -> Option<bool> {
    let desired = parse_desired_state(raw_desired);
    if desired == current {
        None
    } else {
        Some(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn recording_defaults_and_names() {
        assert_eq!(DEFAULT_RECORDINGS_DIR, r"D:\Wirecast Recordings");
        assert_eq!(default_recording_file("wmv"), "MyStream.wmv");
        assert_eq!(default_recording_file(".ts"), "MyStream.ts");
        assert_eq!(FilenameMode::default(), FilenameMode::AutoIncrement);
        assert_eq!(FilenameMode::parse("timestamp"), Some(FilenameMode::Timestamp));
        assert_eq!(FilenameMode::parse("nope"), None);
        assert_eq!(
            resolve_recording_file(DEFAULT_RECORDINGS_DIR, "ts", FilenameMode::AutoIncrement, None),
            r"D:\Wirecast Recordings\MyStream.ts"
        );
        assert_eq!(
            resolve_recording_file("D:\\out", "mp4", FilenameMode::Timestamp, Some("2026-12-19 10:20:30")),
            r"D:\out\MyStream_20261219 102030.mp4"
        );
        assert_eq!(
            resolve_recording_file("D:\\out", "mov", FilenameMode::FilenameOnly, Some("5")),
            r"D:\out\MyStream.mov"
        );
    }

    #[test]
    fn snapshot_naming_strips_dashes_and_colons() {
        assert_eq!(strip_separators("2026-12-19"), "20261219");
        assert_eq!(strip_separators("10:20:30"), "102030");
        let name = snapshot_file_name("Live", "2026-12-19", "10:20:30", 0);
        assert_eq!(name, "Live preview 20261219_10203000.png");
        let name = snapshot_file_name("My Show", "2026-01-02", "03-04-05", 7);
        assert_eq!(name, "My Show preview 20260102_03040507.png");
        assert!(name.ends_with(".png"));
        assert!(!name.contains(':') && !name.contains('-'));
    }

    #[test]
    fn desired_state_and_output_helpers() {
        assert!(parse_desired_state("on"));
        assert!(parse_desired_state(" START "));
        assert!(!parse_desired_state("off"));
        assert!(!parse_desired_state(""));
        assert_eq!(ensure_output_state(false, "start"), Some(true));
        assert_eq!(ensure_output_state(true, "on"), None);
        assert_eq!(ensure_output_state(false, "off"), None);
        assert_eq!(ensure_output_state(true, "stop"), Some(true));
        assert!(output_type_present(&json!({"recording": true}), OUTPUT_KIND_RECORD));
        assert!(!output_type_present(&json!({"recording": false}), OUTPUT_KIND_RECORD));
        assert!(output_type_present(&json!({"broadcasting": true}), OUTPUT_KIND_BROADCAST));
        assert!(!output_type_present(&json!({}), OUTPUT_KIND_BROADCAST));
        assert_eq!(broadcast_button_colour_code(0), 0);
        assert_eq!(broadcast_button_colour_code(1), 1);
        assert_eq!(broadcast_button_colour_code(5), 1);
        assert_eq!(broadcast_button_colour_code(6), 6);
        assert_eq!(broadcast_button_colour_code(9), 6);
    }
}
