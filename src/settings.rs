//! OpenStage-owned preference store (WC-Q-05): a JSON document at
//! `%APPDATA%\OpenStage\settings.json` (override with `OPENSTAGE_SETTINGS_PATH`).
//! No compatibility with any original vendor preference format is implied.
use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};

/// Environment variable that overrides the settings-file location (used by tests
/// and portable installs).
pub const SETTINGS_PATH_ENV: &str = "OPENSTAGE_SETTINGS_PATH";

/// Default snapshots directory name (relative to the working directory unless set).
pub const DEFAULT_SNAPSHOTS_DIR: &str = "snapshots";

/// Default canvas geometry used for snapshots and reported to the GUI/preferences.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CanvasPrefs {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
}

impl Default for CanvasPrefs {
    fn default() -> Self {
        Self { width: 1280, height: 720, fps: 30 }
    }
}

/// How the Web GUI renders shot chips/cards (OpenStage-owned display defaults).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShotDisplayPrefs {
    pub show_shot_numbers: bool,
    pub show_layer_badges: bool,
    pub compact_cards: bool,
}

impl Default for ShotDisplayPrefs {
    fn default() -> Self {
        Self { show_shot_numbers: true, show_layer_badges: true, compact_cards: false }
    }
}

/// Local-only GUI flags (no telemetry or network use; all effects are local).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrivatePrefs {
    pub remember_selection: bool,
    pub highlight_borders: bool,
    pub confirm_clear_playlist: bool,
}

impl Default for PrivatePrefs {
    fn default() -> Self {
        Self { remember_selection: false, highlight_borders: false, confirm_clear_playlist: true }
    }
}

/// OpenStage preferences.
#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    /// Target fixed latency in milliseconds fed to the A/V latency governor.
    pub fixed_latency_ms: f64,
    /// Directory for still snapshots.
    pub snapshots_dir: String,
    /// Enable AutoLive when a new document is opened.
    pub auto_live_on_by_default: bool,
    /// Hide UI entry points that require a licence in OpenStage's own licence model.
    pub hide_unlicensed_features: bool,
    /// Optional default port for `openstage serve`; `None` = no default configured.
    pub http_port: Option<u16>,
    /// Default canvas geometry (snapshot slate aspect + GUI defaults).
    pub canvas: CanvasPrefs,
    /// Shot display defaults.
    pub shot_display: ShotDisplayPrefs,
    /// Local GUI flags.
    pub private: PrivatePrefs,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            fixed_latency_ms: 100.0,
            snapshots_dir: DEFAULT_SNAPSHOTS_DIR.to_string(),
            auto_live_on_by_default: false,
            hide_unlicensed_features: false,
            http_port: None,
            canvas: CanvasPrefs::default(),
            shot_display: ShotDisplayPrefs::default(),
            private: PrivatePrefs::default(),
        }
    }
}

/// Resolve the settings file path: `OPENSTAGE_SETTINGS_PATH` if set (non-empty),
/// else `%APPDATA%\OpenStage\settings.json`, else `$HOME/.config/OpenStage/settings.json`,
/// else `OpenStage/settings.json` relative to the working directory.
pub fn default_settings_path() -> PathBuf {
    if let Some(p) = std::env::var_os(SETTINGS_PATH_ENV) {
        if !p.is_empty() {
            return PathBuf::from(p);
        }
    }
    if let Some(appdata) = std::env::var_os("APPDATA") {
        if !appdata.is_empty() {
            return PathBuf::from(appdata).join("OpenStage").join("settings.json");
        }
    }
    if let Some(home) = std::env::var_os("HOME") {
        if !home.is_empty() {
            return PathBuf::from(home).join(".config").join("OpenStage").join("settings.json");
        }
    }
    PathBuf::from("OpenStage").join("settings.json")
}

fn parse_f64(v: &Value, key: &str) -> Result<f64, String> {
    let n = v.get(key);
    match n {
        None | Some(Value::Null) => Ok(Settings::default().fixed_latency_ms),
        Some(x) => {
            let f = x.as_f64().ok_or_else(|| format!("'{key}' must be a number"))?;
            if !f.is_finite() || f < 0.0 {
                return Err(format!("'{key}' must be a finite non-negative number"));
            }
            Ok(f)
        }
    }
}

fn parse_string(v: &Value, key: &str, default: &str) -> Result<String, String> {
    match v.get(key) {
        None | Some(Value::Null) => Ok(default.to_string()),
        Some(Value::String(s)) if !s.trim().is_empty() => Ok(s.clone()),
        Some(Value::String(_)) => Err(format!("'{key}' must not be empty")),
        Some(_) => Err(format!("'{key}' must be a string")),
    }
}

fn parse_bool(v: &Value, key: &str, default: bool) -> Result<bool, String> {
    match v.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err(format!("'{key}' must be a boolean")),
    }
}

fn parse_port(v: &Value, key: &str) -> Result<Option<u16>, String> {
    match v.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(x) => {
            let n = x.as_u64().ok_or_else(|| format!("'{key}' must be an integer or null"))?;
            if n > u16::MAX as u64 {
                return Err(format!("'{key}' must be within 0..=65535"));
            }
            Ok(Some(n as u16))
        }
    }
}

/// Bound of the canvas width / height preferences.
pub const CANVAS_MIN_DIM: u32 = 16;
pub const CANVAS_MAX_DIM: u32 = 7680;
/// Bound of the canvas frame-rate preference.
pub const CANVAS_MIN_FPS: u32 = 1;
pub const CANVAS_MAX_FPS: u32 = 120;

fn parse_ranged_u32(obj: &Map<String, Value>, key: &str, default: u32, min: u32, max: u32) -> Result<u32, String> {
    match obj.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(x) => {
            let n = x.as_u64().ok_or_else(|| format!("'{key}' must be an integer"))?;
            if n < min as u64 || n > max as u64 {
                return Err(format!("'{key}' must be within {min}..={max}"));
            }
            Ok(n as u32)
        }
    }
}

fn nested_object<'a>(v: &'a Value, key: &str) -> Result<Option<&'a Map<String, Value>>, String> {
    match v.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Object(m)) => Ok(Some(m)),
        Some(_) => Err(format!("'{key}' must be an object")),
    }
}

fn parse_canvas(v: &Value) -> Result<CanvasPrefs, String> {
    let d = CanvasPrefs::default();
    let Some(m) = nested_object(v, "canvas")? else { return Ok(d); };
    Ok(CanvasPrefs {
        width: parse_ranged_u32(m, "width", d.width, CANVAS_MIN_DIM, CANVAS_MAX_DIM).map_err(|e| format!("canvas.{e}"))?,
        height: parse_ranged_u32(m, "height", d.height, CANVAS_MIN_DIM, CANVAS_MAX_DIM).map_err(|e| format!("canvas.{e}"))?,
        fps: parse_ranged_u32(m, "fps", d.fps, CANVAS_MIN_FPS, CANVAS_MAX_FPS).map_err(|e| format!("canvas.{e}"))?,
    })
}

fn parse_shot_display(v: &Value) -> Result<ShotDisplayPrefs, String> {
    let d = ShotDisplayPrefs::default();
    let Some(m) = nested_object(v, "shot_display")? else { return Ok(d); };
    let holder = Value::Object(m.clone());
    Ok(ShotDisplayPrefs {
        show_shot_numbers: parse_bool(&holder, "show_shot_numbers", d.show_shot_numbers).map_err(|e| format!("shot_display.{e}"))?,
        show_layer_badges: parse_bool(&holder, "show_layer_badges", d.show_layer_badges).map_err(|e| format!("shot_display.{e}"))?,
        compact_cards: parse_bool(&holder, "compact_cards", d.compact_cards).map_err(|e| format!("shot_display.{e}"))?,
    })
}

fn parse_private(v: &Value) -> Result<PrivatePrefs, String> {
    let d = PrivatePrefs::default();
    let Some(m) = nested_object(v, "private")? else { return Ok(d); };
    let holder = Value::Object(m.clone());
    Ok(PrivatePrefs {
        remember_selection: parse_bool(&holder, "remember_selection", d.remember_selection).map_err(|e| format!("private.{e}"))?,
        highlight_borders: parse_bool(&holder, "highlight_borders", d.highlight_borders).map_err(|e| format!("private.{e}"))?,
        confirm_clear_playlist: parse_bool(&holder, "confirm_clear_playlist", d.confirm_clear_playlist).map_err(|e| format!("private.{e}"))?,
    })
}

impl Settings {
    /// Serialise to the OpenStage settings JSON object (all keys always present;
    /// `http_port` is `null` when unset).
    pub fn to_json(&self) -> Value {
        json!({
            "fixed_latency_ms": self.fixed_latency_ms,
            "snapshots_dir": self.snapshots_dir,
            "auto_live_on_by_default": self.auto_live_on_by_default,
            "hide_unlicensed_features": self.hide_unlicensed_features,
            "http_port": self.http_port,
            "canvas": {
                "width": self.canvas.width, "height": self.canvas.height, "fps": self.canvas.fps,
            },
            "shot_display": {
                "show_shot_numbers": self.shot_display.show_shot_numbers,
                "show_layer_badges": self.shot_display.show_layer_badges,
                "compact_cards": self.shot_display.compact_cards,
            },
            "private": {
                "remember_selection": self.private.remember_selection,
                "highlight_borders": self.private.highlight_borders,
                "confirm_clear_playlist": self.private.confirm_clear_playlist,
            },
        })
    }

    /// Parse a settings JSON value. Missing (or null) members take their defaults;
    /// a non-object root or a member of the wrong type/range is an error. Unknown
    /// members are ignored.
    pub fn from_json(v: &Value) -> Result<Settings, String> {
        v.as_object().ok_or("settings root must be a JSON object")?;
        let d = Settings::default();
        Ok(Settings {
            fixed_latency_ms: parse_f64(v, "fixed_latency_ms")?,
            snapshots_dir: parse_string(v, "snapshots_dir", &d.snapshots_dir)?,
            auto_live_on_by_default: parse_bool(v, "auto_live_on_by_default", d.auto_live_on_by_default)?,
            hide_unlicensed_features: parse_bool(v, "hide_unlicensed_features", d.hide_unlicensed_features)?,
            http_port: parse_port(v, "http_port")?,
            canvas: parse_canvas(v)?,
            shot_display: parse_shot_display(v)?,
            private: parse_private(v)?,
        })
    }

    /// Validate and apply a partial settings update (`POST /api/v1/actions/settings`).
    /// Only the documented runtime-editable members are accepted; unknown or
    /// read-only members and wrong-typed / out-of-range values are rejected and
    /// leave the current settings untouched. Returns the new settings plus the
    /// dotted names of every field that was applied (e.g. `"canvas.width"`).
    pub fn apply_patch(&self, patch: &Value) -> Result<(Settings, Vec<String>), String> {
        let Some(obj) = patch.as_object() else {
            return Err("settings patch must be a JSON object".into());
        };
        if obj.is_empty() {
            return Err("settings patch is empty".into());
        }
        let mut next = self.clone();
        let mut applied: Vec<String> = Vec::new();

        let non_empty_str = |value: &Value, key: &str| -> Result<String, String> {
            match value.as_str().map(str::trim) {
                Some(s) if !s.is_empty() => Ok(s.to_string()),
                _ => Err(format!("'{key}' must be a non-empty string")),
            }
        };
        let boolean = |value: &Value, key: &str| -> Result<bool, String> {
            value.as_bool().ok_or_else(|| format!("'{key}' must be a boolean"))
        };
        let bounded = |value: &Value, key: &str, min: u32, max: u32| -> Result<u32, String> {
            match value.as_u64() {
                Some(n) if n >= min as u64 && n <= max as u64 => Ok(n as u32),
                _ => Err(format!("'{key}' must be an integer within {min}..={max}")),
            }
        };

        for (key, value) in obj {
            match key.as_str() {
                "fixed_latency_ms" => {
                    let ms = value
                        .as_f64()
                        .filter(|f| f.is_finite() && *f >= 0.0)
                        .ok_or("'fixed_latency_ms' must be a finite non-negative number")?;
                    next.fixed_latency_ms = ms;
                    applied.push(key.clone());
                }
                "snapshots_dir" => {
                    next.snapshots_dir = non_empty_str(value, "snapshots_dir")?;
                    applied.push(key.clone());
                }
                "auto_live_on_by_default" => {
                    next.auto_live_on_by_default = boolean(value, "auto_live_on_by_default")?;
                    applied.push(key.clone());
                }
                "hide_unlicensed_features" => {
                    next.hide_unlicensed_features = boolean(value, "hide_unlicensed_features")?;
                    applied.push(key.clone());
                }
                "canvas" | "shot_display" | "private" => {
                    let Some(sub) = value.as_object() else {
                        return Err(format!("'{key}' must be a JSON object"));
                    };
                    if sub.is_empty() {
                        return Err(format!("'{key}' must contain at least one member"));
                    }
                    for (name, val) in sub {
                        let path = format!("{key}.{name}");
                        match (key.as_str(), name.as_str()) {
                            ("canvas", "width") => next.canvas.width = bounded(val, &path, CANVAS_MIN_DIM, CANVAS_MAX_DIM)?,
                            ("canvas", "height") => next.canvas.height = bounded(val, &path, CANVAS_MIN_DIM, CANVAS_MAX_DIM)?,
                            ("canvas", "fps") => next.canvas.fps = bounded(val, &path, CANVAS_MIN_FPS, CANVAS_MAX_FPS)?,
                            ("shot_display", "show_shot_numbers") => next.shot_display.show_shot_numbers = boolean(val, &path)?,
                            ("shot_display", "show_layer_badges") => next.shot_display.show_layer_badges = boolean(val, &path)?,
                            ("shot_display", "compact_cards") => next.shot_display.compact_cards = boolean(val, &path)?,
                            ("private", "remember_selection") => next.private.remember_selection = boolean(val, &path)?,
                            ("private", "highlight_borders") => next.private.highlight_borders = boolean(val, &path)?,
                            ("private", "confirm_clear_playlist") => next.private.confirm_clear_playlist = boolean(val, &path)?,
                            _ => return Err(format!("unknown setting '{path}'")),
                        }
                        applied.push(path);
                    }
                }
                "http_port" => return Err("'http_port' is read-only at runtime; edit the settings file".into()),
                other => return Err(format!("unknown setting '{other}'")),
            }
        }
        Ok((next, applied))
    }

    /// Load from `path`. A missing file yields the defaults; unreadable or corrupt
    /// files yield an `Err` (never panics).
    pub fn load(path: &Path) -> Result<Settings, String> {
        match std::fs::read_to_string(path) {
            Ok(text) => {
                let v: Value = serde_json::from_str(&text)
                    .map_err(|e| format!("settings: invalid JSON in {}: {e}", path.display()))?;
                Settings::from_json(&v).map_err(|e| format!("settings: {}: {e}", path.display()))
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Settings::default()),
            Err(e) => Err(format!("settings: cannot read {}: {e}", path.display())),
        }
    }

    /// Save to `path`, creating parent directories as needed.
    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| format!("settings: cannot create {}: {e}", parent.display()))?;
            }
        }
        let mut text = serde_json::to_string_pretty(&self.to_json())
            .map_err(|e| format!("settings: cannot serialise: {e}"))?;
        text.push('\n');
        std::fs::write(path, text)
            .map_err(|e| format!("settings: cannot write {}: {e}", path.display()))
    }

    /// Load from [`default_settings_path`].
    pub fn load_default() -> Result<Settings, String> {
        Settings::load(&default_settings_path())
    }

    /// Save to [`default_settings_path`].
    pub fn save_default(&self) -> Result<(), String> {
        self.save(&default_settings_path())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir(PathBuf);
    impl TempDir {
        fn new(name: &str) -> TempDir {
            let p = std::env::temp_dir().join(format!("openstage_settings_{}_{}", name, std::process::id()));
            let _ = std::fs::remove_dir_all(&p);
            std::fs::create_dir_all(&p).unwrap();
            TempDir(p)
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); }
    }

    #[test]
    fn defaults_match_documented_values() {
        let s = Settings::default();
        assert_eq!(s.fixed_latency_ms, 100.0);
        assert_eq!(s.snapshots_dir, DEFAULT_SNAPSHOTS_DIR);
        assert!(!s.auto_live_on_by_default);
        assert!(!s.hide_unlicensed_features);
        assert_eq!(s.http_port, None);
        // defaults round-trip through JSON
        assert_eq!(Settings::from_json(&s.to_json()).unwrap(), s);
        // empty object = defaults
        assert_eq!(Settings::from_json(&json!({})).unwrap(), s);
    }

    #[test]
    fn save_creates_parent_dirs_and_round_trips() {
        let dir = TempDir::new("roundtrip");
        let path = dir.0.join("nested").join("deeper").join("settings.json");
        let s = Settings {
            fixed_latency_ms: 250.5,
            snapshots_dir: "D:/captures/snaps".into(),
            auto_live_on_by_default: true,
            hide_unlicensed_features: true,
            http_port: Some(8789),
            canvas: CanvasPrefs { width: 1920, height: 1080, fps: 60 },
            shot_display: ShotDisplayPrefs { show_shot_numbers: false, show_layer_badges: true, compact_cards: true },
            private: PrivatePrefs { remember_selection: true, highlight_borders: true, confirm_clear_playlist: false },
        };
        s.save(&path).unwrap();
        assert!(path.is_file());
        assert_eq!(Settings::load(&path).unwrap(), s);
        // stored as pretty JSON text with a trailing newline
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.ends_with('\n'));
        let v: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(v["http_port"], 8789);
        assert_eq!(v["canvas"]["width"], 1920);
        assert_eq!(v["shot_display"]["compact_cards"], true);
        assert_eq!(v["private"]["remember_selection"], true);
    }

    #[test]
    fn apply_patch_validates_and_merges_partially() {
        let base = Settings::default();
        // partial update only touches the given member
        let (s, applied) = base.apply_patch(&json!({"fixed_latency_ms": 250})).unwrap();
        assert_eq!(applied, vec!["fixed_latency_ms"]);
        assert_eq!(s.fixed_latency_ms, 250.0);
        assert_eq!(s.snapshots_dir, base.snapshots_dir);
        let (s, applied) = base.apply_patch(&json!({"snapshots_dir": "D:/snaps", "auto_live_on_by_default": true})).unwrap();
        let mut sorted = applied.clone();
        sorted.sort();
        assert_eq!(sorted, vec!["auto_live_on_by_default", "snapshots_dir"]);
        assert_eq!(s.snapshots_dir, "D:/snaps");
        assert!(s.auto_live_on_by_default);
        let (s, applied) = base.apply_patch(&json!({"canvas": {"width": 1920}, "shot_display": {"compact_cards": true}, "private": {"highlight_borders": true}})).unwrap();
        let mut sorted = applied.clone();
        sorted.sort();
        assert_eq!(sorted, vec!["canvas.width", "private.highlight_borders", "shot_display.compact_cards"]);
        assert_eq!(s.canvas.width, 1920);
        assert_eq!(s.canvas.height, 720, "untouched nested member keeps its value");
        assert!(s.shot_display.compact_cards && s.private.highlight_borders);

        // invalid values / unknown members reject the whole patch
        for bad in [
            json!({}), json!([]), json!({"nope": 1}), json!({"http_port": 8789}),
            json!({"fixed_latency_ms": -1}), json!({"fixed_latency_ms": "fast"}),
            json!({"snapshots_dir": "  "}), json!({"auto_live_on_by_default": 1}),
            json!({"hide_unlicensed_features": "yes"}),
            json!({"canvas": {"width": 8}}), json!({"canvas": {"height": 99999}}),
            json!({"canvas": {"fps": 0}}), json!({"canvas": {"depth": 8}}),
            json!({"canvas": 720}), json!({"canvas": {}}),
            json!({"shot_display": {"compact_cards": 1}}), json!({"shot_display": {"x": true}}),
            json!({"private": {"remember_selection": "y"}}), json!({"private": {"x": true}}),
            json!({"fixed_latency_ms": 50, "unknown": true}),
        ] {
            assert!(base.apply_patch(&bad).is_err(), "expected error for {bad}");
        }
        // base is never mutated
        assert_eq!(base, Settings::default());
    }

    #[test]
    fn missing_file_returns_defaults() {
        let dir = TempDir::new("missing");
        let path = dir.0.join("does-not-exist").join("settings.json");
        assert_eq!(Settings::load(&path).unwrap(), Settings::default());
    }

    #[test]
    fn corrupt_or_invalid_file_returns_err_without_panicking() {
        let dir = TempDir::new("corrupt");
        let path = dir.0.join("settings.json");
        for bad in ["{not json", "", "[]", "{\"fixed_latency_ms\": \"fast\"}", "{\"auto_live_on_by_default\": 1}", "{\"http_port\": 70000}", "{\"fixed_latency_ms\": -1}"] {
            std::fs::write(&path, bad).unwrap();
            assert!(Settings::load(&path).is_err(), "expected Err for input {bad:?}");
        }
        // partial object fills missing members from defaults
        std::fs::write(&path, "{\"fixed_latency_ms\": 40}").unwrap();
        let s = Settings::load(&path).unwrap();
        assert_eq!(s.fixed_latency_ms, 40.0);
        assert_eq!(s.snapshots_dir, Settings::default().snapshots_dir);
        assert_eq!(s.http_port, None);
        // explicit null port is the same as unset
        std::fs::write(&path, "{\"http_port\": null}").unwrap();
        assert_eq!(Settings::load(&path).unwrap().http_port, None);
    }

    #[test]
    fn default_path_env_override_and_appdata_layout() {
        let dir = TempDir::new("path");
        let custom = dir.0.join("custom-settings.json");
        std::env::set_var(SETTINGS_PATH_ENV, &custom);
        assert_eq!(default_settings_path(), custom);
        std::env::remove_var(SETTINGS_PATH_ENV);
        let p = default_settings_path();
        #[cfg(windows)]
        if let Some(appdata) = std::env::var_os("APPDATA") {
            if !appdata.is_empty() {
                assert_eq!(p, PathBuf::from(appdata).join("OpenStage").join("settings.json"));
            }
        }
        assert!(p.ends_with("settings.json"));
        #[cfg(not(windows))]
        let _ = p;
    }
}
