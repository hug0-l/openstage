//! OpenStage-owned preference store (WC-Q-05): a JSON document at
//! `%APPDATA%\OpenStage\settings.json` (override with `OPENSTAGE_SETTINGS_PATH`).
//! No compatibility with any original vendor preference format is implied.
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

/// Environment variable that overrides the settings-file location (used by tests
/// and portable installs).
pub const SETTINGS_PATH_ENV: &str = "OPENSTAGE_SETTINGS_PATH";

/// Default snapshots directory name (relative to the working directory unless set).
pub const DEFAULT_SNAPSHOTS_DIR: &str = "snapshots";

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
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            fixed_latency_ms: 100.0,
            snapshots_dir: DEFAULT_SNAPSHOTS_DIR.to_string(),
            auto_live_on_by_default: false,
            hide_unlicensed_features: false,
            http_port: None,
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
        })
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
        };
        s.save(&path).unwrap();
        assert!(path.is_file());
        assert_eq!(Settings::load(&path).unwrap(), s);
        // stored as pretty JSON text with a trailing newline
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.ends_with('\n'));
        let v: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(v["http_port"], 8789);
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
