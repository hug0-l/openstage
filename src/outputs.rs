//! Output / session state model (WC-M-20, WC-M-23, WC-M-24):
//! broadcast (network), record-to-disk, archive, ISO record, snapshots and the
//! multistream single-active-destination rule.
//!
//! All methods are deterministic: no clocks are read here. Recording history
//! takes explicit `time_ms` values from the caller.
use serde_json::{json, Value};

/// One record-to-disk run. `stopped_ms` is `None` while the recording is open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Recording {
    /// Configured record-to-disk location captured when the run started.
    pub path: Option<String>,
    pub started_ms: u64,
    pub stopped_ms: Option<u64>,
}

impl Recording {
    pub fn is_active(&self) -> bool { self.stopped_ms.is_none() }

    pub fn duration_ms(&self) -> Option<u64> {
        self.stopped_ms.map(|end| end.saturating_sub(self.started_ms))
    }
}

/// Streaming protocols recognized for output destinations.
pub const STREAM_PROTOCOLS: [&str; 12] = [
    "rtmp", "rtmps", "srt", "rist", "hls", "dash", "rtsp", "udp", "rtp", "mpegts", "tcp", "webrtc",
];

/// One registered destination, keeping the user-entered stream target and
/// stream key separate from the composed destination URL.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DestinationEntry {
    pub destination: String,
    pub target: String,
    pub stream_key: String,
    pub protocol: String,
}

impl DestinationEntry {
    pub fn to_json(&self) -> Value {
        json!({
            "destination": self.destination,
            "target": self.target,
            "streamKey": self.stream_key,
            "protocol": self.protocol,
            "hasStreamKey": !self.stream_key.is_empty(),
        })
    }
}

/// Parse a protocol name or alias. Returns the canonical lowercase name.
pub fn parse_protocol_name(name: &str) -> Result<&'static str, String> {
    match name.trim().to_ascii_lowercase().as_str() {
        "rtmp" => Ok("rtmp"),
        "rtmps" => Ok("rtmps"),
        "srt" => Ok("srt"),
        "rist" => Ok("rist"),
        "hls" => Ok("hls"),
        "dash" => Ok("dash"),
        "rtsp" | "rtsps" => Ok("rtsp"),
        "udp" => Ok("udp"),
        "rtp" => Ok("rtp"),
        "mpegts" | "mpeg-ts" | "ts" => Ok("mpegts"),
        "tcp" => Ok("tcp"),
        "webrtc" | "whip" | "whep" => Ok("webrtc"),
        other => Err(format!(
            "unsupported protocol '{other}' (supported: {})",
            STREAM_PROTOCOLS.join(", ")
        )),
    }
}

/// Infer the streaming protocol from the target URL scheme/path.
pub fn detect_protocol(target: &str) -> Option<&'static str> {
    let lower = target.trim().to_ascii_lowercase();
    let (scheme, rest) = lower.split_once("://")?;
    if rest.trim().is_empty() || target.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    match scheme {
        "rtmp" => Some("rtmp"),
        "rtmps" => Some("rtmps"),
        "srt" => Some("srt"),
        "rist" => Some("rist"),
        "rtsp" | "rtsps" => Some("rtsp"),
        "udp" => Some("udp"),
        "rtp" => Some("rtp"),
        "tcp" => Some("tcp"),
        "webrtc" | "whip" | "whep" => Some("webrtc"),
        "http" | "https" => {
            let path = rest.split(['?', '#']).next().unwrap_or(rest);
            if path.ends_with(".mpd") {
                Some("dash")
            } else {
                Some("hls")
            }
        }
        _ => None,
    }
}

fn protocol_scheme_compatible(protocol: &str, target: &str) -> bool {
    let lower = target.trim().to_ascii_lowercase();
    match protocol {
        "rtmp" => lower.starts_with("rtmp://"),
        "rtmps" => lower.starts_with("rtmps://"),
        "srt" => lower.starts_with("srt://"),
        "rist" => lower.starts_with("rist://"),
        "hls" | "dash" => lower.starts_with("http://") || lower.starts_with("https://"),
        "rtsp" => lower.starts_with("rtsp://") || lower.starts_with("rtsps://"),
        "udp" => lower.starts_with("udp://"),
        "rtp" => lower.starts_with("rtp://"),
        "mpegts" => lower.starts_with("udp://") || lower.starts_with("tcp://") || lower.starts_with("mpegts://"),
        "tcp" => lower.starts_with("tcp://"),
        "webrtc" => {
            lower.starts_with("webrtc://") || lower.starts_with("whip://") || lower.starts_with("whep://")
        }
        _ => false,
    }
}

fn encode_query_value(value: &str) -> String {
    let mut out = String::new();
    for b in value.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

/// Validate and compose a stream target + separate stream key for `protocol`
/// (auto-detected from the target when `protocol` is `None`).
///
/// * RTMP/RTMPS/HLS/DASH/RTSP: `target + "/" + stream_key` when key is present.
/// * SRT/RIST: appends `?streamid=<key>` (or `&streamid=`), percent-encoded.
/// * UDP/RTP/MPEGTS/TCP/WebRTC: no path key; key must be empty.
pub fn compose_stream_destination(
    target: &str,
    stream_key: &str,
    protocol: Option<&str>,
) -> Result<DestinationEntry, String> {
    let target = target.trim();
    if target.is_empty() {
        return Err("stream target is required".into());
    }
    if target.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("stream target must not contain whitespace or control characters".into());
    }
    if !target.contains("://") {
        return Err(
            "stream target must include a scheme (rtmp://, rtmps://, srt://, rist://, http(s)://, rtsp://, udp://, rtp://, tcp://, webrtc://)"
                .into(),
        );
    }
    let inferred = detect_protocol(target).ok_or_else(|| {
        format!(
            "unsupported or invalid stream target scheme (supported: {})",
            STREAM_PROTOCOLS.join(", ")
        )
    })?;
    let proto = match protocol.map(str::trim).filter(|p| !p.is_empty()) {
        Some(p) if p.eq_ignore_ascii_case("auto") => inferred,
        Some(p) => {
            let parsed = parse_protocol_name(p)?;
            if !protocol_scheme_compatible(parsed, target) {
                return Err(format!(
                    "protocol '{parsed}' is not compatible with target scheme '{target}'"
                ));
            }
            parsed
        }
        None => inferred,
    };
    if !protocol_scheme_compatible(proto, target) {
        return Err(format!(
            "protocol '{proto}' is not compatible with target scheme '{target}'"
        ));
    }
    let key = stream_key.trim();
    if key.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("stream key must not contain whitespace or control characters".into());
    }
    let destination = if key.is_empty() {
        target.to_string()
    } else {
        match proto {
            "rtmp" | "rtmps" | "hls" | "dash" | "rtsp" => {
                format!("{}/{}", target.trim_end_matches('/'), key.trim_matches('/'))
            }
            "srt" | "rist" => {
                if target.to_ascii_lowercase().contains("streamid=") {
                    return Err("stream target already contains streamid=; leave stream key empty or remove it from the target".into());
                }
                let sep = if target.contains('?') { '&' } else { '?' };
                format!("{target}{sep}streamid={}", encode_query_value(key))
            }
            _ => {
                return Err(format!(
                    "stream key is not supported for protocol '{proto}'; provide the full target URL and leave stream key empty"
                ));
            }
        }
    };
    Ok(DestinationEntry {
        destination,
        target: target.to_string(),
        stream_key: key.to_string(),
        protocol: proto.to_string(),
    })
}

/// Aggregated output/session state. Broadcast and record-to-disk are independent
/// toggles; at most one multistream destination is active at any time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutputState {
    pub broadcast: bool,
    pub record_to_disk: bool,
    pub archive: bool,
    pub iso_record: bool,
    pub recording_path: Option<String>,
    pub recordings: Vec<Recording>,
    /// Sidecar marker files written when a record run starts with a configured
    /// `recording_path` (metadata-only recordings: no media pipeline exists).
    pub recording_markers: Vec<String>,
    pub snapshots: Vec<String>,
    pub active_stream_destination: Option<String>,
    pub destinations: Vec<String>,
    /// Structured destination records (target + separate stream key + protocol).
    pub destination_entries: Vec<DestinationEntry>,
}

impl Default for OutputState {
    fn default() -> Self { Self::new() }
}

impl OutputState {
    pub fn new() -> Self {
        Self {
            broadcast: false,
            record_to_disk: false,
            archive: false,
            iso_record: false,
            recording_path: None,
            recordings: Vec::new(),
            recording_markers: Vec::new(),
            snapshots: Vec::new(),
            active_stream_destination: None,
            destinations: Vec::new(),
            destination_entries: Vec::new(),
        }
    }

    /// Register a known stream destination (empty names and duplicates are ignored).
    /// Returns `true` when the destination was added.
    pub fn add_destination(&mut self, dest: &str) -> bool {
        if dest.is_empty() || self.destinations.iter().any(|d| d == dest) {
            return false;
        }
        self.destinations.push(dest.to_string());
        let protocol = detect_protocol(dest).unwrap_or("custom").to_string();
        self.destination_entries.push(DestinationEntry {
            destination: dest.to_string(),
            target: dest.to_string(),
            stream_key: String::new(),
            protocol,
        });
        true
    }

    /// Register a destination from a separate stream target and stream key.
    /// Returns the composed destination URL.
    pub fn add_stream_destination(
        &mut self,
        target: &str,
        stream_key: &str,
        protocol: Option<&str>,
    ) -> Result<String, String> {
        let entry = compose_stream_destination(target, stream_key, protocol)?;
        if self.destinations.iter().any(|d| d == &entry.destination) {
            return Err(format!(
                "destination '{}' was not added (already registered)",
                entry.destination
            ));
        }
        let dest = entry.destination.clone();
        self.destinations.push(dest.clone());
        self.destination_entries.push(entry);
        Ok(dest)
    }

    /// Structured entry for a registered destination.
    pub fn destination_entry(&self, dest: &str) -> Option<&DestinationEntry> {
        self.destination_entries.iter().find(|e| e.destination == dest)
    }

    /// Start network broadcast to `dest`. Unknown destinations are rejected.
    /// If another destination was active it is replaced (single-active rule).
    pub fn start_broadcast(&mut self, dest: &str) -> Result<(), String> {
        if !self.destinations.iter().any(|d| d == dest) {
            return Err(format!("unknown destination: {dest}"));
        }
        self.broadcast = true;
        self.active_stream_destination = Some(dest.to_string());
        Ok(())
    }

    /// Stop network broadcast and clear the active destination. Recording state is untouched.
    pub fn stop_broadcast(&mut self) {
        self.broadcast = false;
        self.active_stream_destination = None;
    }

    /// the original product the active broadcast destination. Rejects unknown destinations and
    /// requires an active broadcast; the previously active destination is replaced.
    pub fn switch_destination(&mut self, dest: &str) -> Result<(), String> {
        if !self.destinations.iter().any(|d| d == dest) {
            return Err(format!("unknown destination: {dest}"));
        }
        if !self.broadcast || self.active_stream_destination.is_none() {
            return Err("broadcast is not active".into());
        }
        self.active_stream_destination = Some(dest.to_string());
        Ok(())
    }

    /// Set (or clear, with an empty string) the record-to-disk location.
    pub fn set_recording_path(&mut self, path: &str) {
        self.recording_path = if path.is_empty() { None } else { Some(path.to_string()) };
    }

    /// Toggle record-to-disk. Starting opens a recording stamped with `time_ms`;
    /// stopping closes the open recording with `time_ms`. Returns the new
    /// `record_to_disk` value. Does not affect broadcast state.
    pub fn toggle_record(&mut self, time_ms: u64) -> bool {
        if self.record_to_disk {
            if let Some(open) = self.recordings.iter_mut().rev().find(|r| r.is_active()) {
                open.stopped_ms = Some(time_ms);
            }
            self.record_to_disk = false;
        } else {
            self.recordings.push(Recording {
                path: self.recording_path.clone(),
                started_ms: time_ms,
                stopped_ms: None,
            });
            self.record_to_disk = true;
        }
        self.record_to_disk
    }

    /// The currently open recording, if record-to-disk is active.
    pub fn active_recording(&self) -> Option<&Recording> {
        self.recordings.iter().rev().find(|r| r.is_active())
    }

    /// Archive-to-disk toggle (`wm_archive_file_path` archive path token).
    pub fn set_archive(&mut self, on: bool) {
        self.archive = on;
    }

    /// Enable ISO (isolated source/shot) recording.
    pub fn add_iso(&mut self) {
        self.iso_record = true;
    }

    /// Explicit ISO record flag setter.
    pub fn set_iso(&mut self, on: bool) {
        self.iso_record = on;
    }

    /// Toggle ISO recording, returning the new value.
    pub fn toggle_iso(&mut self) -> bool {
        self.iso_record = !self.iso_record;
        self.iso_record
    }

    /// `Create Snapshot`: record a PNG still of the live output. Metadata only —
    /// no image bytes are produced. Returns the stored file name (`name.png`).
    pub fn take_snapshot(&mut self, name: &str) -> String {
        let file = Self::snapshot_file_name(name);
        self.snapshots.push(file.clone());
        file
    }

    /// File name for a snapshot (`<name>.png`, `.png` appended unless present).
    pub fn snapshot_file_name(name: &str) -> String {
        if name.len() >= 4 && name.as_bytes()[name.len() - 4..].eq_ignore_ascii_case(b".png") {
            name.to_string()
        } else {
            format!("{name}.png")
        }
    }

    /// JSON export of the full output state.
    pub fn to_json(&self) -> Value {
        json!({
            "broadcast": self.broadcast,
            "record_to_disk": self.record_to_disk,
            "archive": self.archive,
            "iso_record": self.iso_record,
            "recording_path": self.recording_path,
            "recordings": self.recordings.iter().map(|r| json!({
                "path": r.path,
                "started_ms": r.started_ms,
                "stopped_ms": r.stopped_ms,
                "active": r.is_active(),
                "duration_ms": r.duration_ms(),
            })).collect::<Vec<_>>(),
            "snapshots": self.snapshots,
            "recording_markers": self.recording_markers,
            "active_stream_destination": self.active_stream_destination,
            "destinations": self.destinations,
            "destinationEntries": self.destination_entries.iter().map(DestinationEntry::to_json).collect::<Vec<_>>(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state_with_dests() -> OutputState {
        let mut s = OutputState::new();
        s.add_destination("rtmp://primary");
        s.add_destination("rtmp://backup");
        s
    }

    #[test]
    fn default_state_is_idle() {
        let s = OutputState::default();
        assert!(!s.broadcast);
        assert!(!s.record_to_disk);
        assert!(!s.archive);
        assert!(!s.iso_record);
        assert_eq!(s.recording_path, None);
        assert!(s.recordings.is_empty());
        assert!(s.snapshots.is_empty());
        assert_eq!(s.active_stream_destination, None);
        assert!(s.destinations.is_empty());
        assert_eq!(s, OutputState::new());
    }

    #[test]
    fn add_destination_rejects_empty_and_duplicates() {
        let mut s = OutputState::new();
        assert!(!s.add_destination(""));
        assert!(s.add_destination("rtmp://a"));
        assert!(!s.add_destination("rtmp://a"));
        assert!(s.add_destination("srt://b"));
        assert_eq!(s.destinations, vec!["rtmp://a", "srt://b"]);
    }

    #[test]
    fn broadcast_start_stop_and_unknown_rejected() {
        let mut s = state_with_dests();
        assert!(s.start_broadcast("rtmp://nope").is_err());
        assert!(!s.broadcast);
        assert_eq!(s.active_stream_destination, None);

        s.start_broadcast("rtmp://primary").unwrap();
        assert!(s.broadcast);
        assert_eq!(s.active_stream_destination.as_deref(), Some("rtmp://primary"));

        s.stop_broadcast();
        assert!(!s.broadcast);
        assert_eq!(s.active_stream_destination, None);
    }

    #[test]
    fn only_one_destination_active_at_a_time() {
        let mut s = state_with_dests();
        s.start_broadcast("rtmp://primary").unwrap();
        // switching replaces the active destination
        s.switch_destination("rtmp://backup").unwrap();
        assert_eq!(s.active_stream_destination.as_deref(), Some("rtmp://backup"));
        assert!(s.broadcast);
        // direct start on another known destination also replaces, never stacks
        s.start_broadcast("rtmp://primary").unwrap();
        assert_eq!(s.active_stream_destination.as_deref(), Some("rtmp://primary"));
        assert!(s.broadcast);
        // only one active destination can ever be represented
        let active = s.active_stream_destination.iter().filter(|d| s.destinations.contains(d)).count();
        assert_eq!(active, 1);
    }

    #[test]
    fn switch_destination_rejects_unknown_or_inactive() {
        let mut s = state_with_dests();
        assert!(s.switch_destination("rtmp://backup").is_err());
        assert_eq!(s.active_stream_destination, None);

        s.start_broadcast("rtmp://primary").unwrap();
        assert!(s.switch_destination("rtmp://unknown").is_err());
        assert_eq!(s.active_stream_destination.as_deref(), Some("rtmp://primary"));
        assert!(s.broadcast);
    }

    #[test]
    fn broadcast_and_record_are_independent() {
        let mut s = state_with_dests();
        s.set_recording_path("C:/rec/out.mov");
        s.start_broadcast("rtmp://primary").unwrap();
        assert!(!s.record_to_disk);

        // start recording while broadcasting; broadcast stays active
        assert!(s.toggle_record(1_000));
        assert!(s.broadcast && s.record_to_disk);
        assert_eq!(s.active_stream_destination.as_deref(), Some("rtmp://primary"));

        // stopping broadcast leaves recording running
        s.stop_broadcast();
        assert!(!s.broadcast);
        assert!(s.record_to_disk);
        assert_eq!(s.active_stream_destination, None);
        assert!(s.active_recording().is_some());

        // restart broadcast, stop recording: broadcast stays active
        s.start_broadcast("rtmp://backup").unwrap();
        assert!(!s.toggle_record(2_000));
        assert!(!s.record_to_disk);
        assert!(s.broadcast);
        assert_eq!(s.active_stream_destination.as_deref(), Some("rtmp://backup"));
        assert!(s.active_recording().is_none());

        // record-only operation never sets broadcast
        let mut r = OutputState::new();
        assert!(r.toggle_record(10));
        assert!(!r.broadcast);
        assert_eq!(r.active_stream_destination, None);
        assert!(!r.toggle_record(20));
        assert!(!r.broadcast);
    }

    #[test]
    fn archive_and_iso_are_independent_toggles() {
        let mut s = OutputState::new();
        s.set_archive(true);
        assert!(s.archive);
        assert!(!s.iso_record && !s.broadcast && !s.record_to_disk);
        s.add_iso();
        assert!(s.iso_record);
        s.set_archive(false);
        assert!(!s.archive);
        assert!(s.iso_record);
        s.set_iso(false);
        assert!(!s.iso_record);
        assert!(s.toggle_iso());
        assert!(s.iso_record);
        assert!(!s.toggle_iso());
        assert!(!s.iso_record);
    }

    #[test]
    fn recording_start_stop_pairing_and_history() {
        let mut s = OutputState::new();
        assert_eq!(s.recording_path, None);
        s.set_recording_path("C:/rec/a.mov");

        assert!(s.toggle_record(1_000));
        assert_eq!(s.recordings.len(), 1);
        assert_eq!(
            s.recordings[0],
            Recording { path: Some("C:/rec/a.mov".into()), started_ms: 1_000, stopped_ms: None }
        );
        assert!(s.recordings[0].is_active());
        assert_eq!(s.active_recording(), Some(&s.recordings[0]));

        assert!(!s.toggle_record(3_500));
        assert_eq!(s.recordings[0].stopped_ms, Some(3_500));
        assert_eq!(s.recordings[0].duration_ms(), Some(2_500));
        assert!(!s.recordings[0].is_active());
        assert_eq!(s.active_recording(), None);

        // second run with a different path stays a separate pair
        s.set_recording_path("C:/rec/b.mov");
        assert!(s.toggle_record(5_000));
        assert!(!s.toggle_record(6_250));
        assert_eq!(s.recordings.len(), 2);
        assert_eq!(s.recordings[0].started_ms, 1_000);
        assert_eq!(s.recordings[0].stopped_ms, Some(3_500));
        assert_eq!(
            s.recordings[1],
            Recording { path: Some("C:/rec/b.mov".into()), started_ms: 5_000, stopped_ms: Some(6_250) }
        );
        assert_eq!(s.recordings[1].duration_ms(), Some(1_250));

        // clearing the path yields a recording without a location
        s.set_recording_path("");
        assert_eq!(s.recording_path, None);
        s.toggle_record(7_000);
        assert_eq!(s.active_recording().unwrap().path, None);
        assert!(!s.toggle_record(7_100));
        assert_eq!(s.recordings.len(), 3);
        assert!(s.recordings.iter().all(|r| !r.is_active()));
    }

    #[test]
    fn snapshot_count_and_png_naming() {
        let mut s = OutputState::new();
        assert_eq!(s.take_snapshot("live_001"), "live_001.png");
        assert_eq!(s.take_snapshot("already.png"), "already.png");
        assert_eq!(s.take_snapshot("UPPER.PNG"), "UPPER.PNG");
        assert_eq!(s.take_snapshot("again"), "again.png");
        assert_eq!(s.snapshots.len(), 4);
        assert_eq!(
            s.snapshots,
            vec!["live_001.png", "already.png", "UPPER.PNG", "again.png"]
        );
        // snapshots do not disturb broadcast/record flags
        assert!(!s.broadcast && !s.record_to_disk && !s.archive && !s.iso_record);
    }

    #[test]
    fn json_export_reflects_state() {
        let mut s = state_with_dests();
        s.set_recording_path("C:/rec/a.mov");
        s.start_broadcast("rtmp://backup").unwrap();
        s.toggle_record(100);
        s.take_snapshot("snap");
        s.set_archive(true);
        s.add_iso();
        let v = s.to_json();
        assert_eq!(v["broadcast"], json!(true));
        assert_eq!(v["record_to_disk"], json!(true));
        assert_eq!(v["archive"], json!(true));
        assert_eq!(v["iso_record"], json!(true));
        assert_eq!(v["recording_path"], json!("C:/rec/a.mov"));
        assert_eq!(v["active_stream_destination"], json!("rtmp://backup"));
        assert_eq!(v["destinations"], json!(["rtmp://primary", "rtmp://backup"]));
        assert_eq!(v["snapshots"], json!(["snap.png"]));
        assert_eq!(v["recordings"].as_array().unwrap().len(), 1);
        assert_eq!(v["recordings"][0]["started_ms"], json!(100));
        assert_eq!(v["recordings"][0]["stopped_ms"], Value::Null);
        assert_eq!(v["recordings"][0]["active"], json!(true));
        assert_eq!(v["recordings"][0]["path"], json!("C:/rec/a.mov"));

        s.toggle_record(600);
        s.stop_broadcast();
        let v = s.to_json();
        assert_eq!(v["broadcast"], json!(false));
        assert_eq!(v["record_to_disk"], json!(false));
        assert_eq!(v["active_stream_destination"], Value::Null);
        assert_eq!(v["recordings"][0]["stopped_ms"], json!(600));
        assert_eq!(v["recordings"][0]["active"], json!(false));
        assert_eq!(v["recordings"][0]["duration_ms"], json!(500));
    }

    #[test]
    fn separate_target_and_stream_key_protocols() {
        let e = compose_stream_destination("rtmp://studio:1935/live", "key123", None).unwrap();
        assert_eq!(e.destination, "rtmp://studio:1935/live/key123");
        assert_eq!(e.target, "rtmp://studio:1935/live");
        assert_eq!(e.stream_key, "key123");
        assert_eq!(e.protocol, "rtmp");

        let e = compose_stream_destination("rtmps://studio/live", "abc", Some("rtmps")).unwrap();
        assert_eq!(e.destination, "rtmps://studio/live/abc");
        assert_eq!(e.protocol, "rtmps");

        let e = compose_stream_destination("srt://studio:9000?mode=caller", "stream-1&x", None).unwrap();
        assert_eq!(e.destination, "srt://studio:9000?mode=caller&streamid=stream-1%26x");
        assert_eq!(e.protocol, "srt");
        let e = compose_stream_destination("rist://studio:9000", "r1", None).unwrap();
        assert_eq!(e.destination, "rist://studio:9000?streamid=r1");
        assert_eq!(e.protocol, "rist");

        let e = compose_stream_destination("https://cdn.example/live", "hls-key", None).unwrap();
        assert_eq!(e.destination, "https://cdn.example/live/hls-key");
        assert_eq!(e.protocol, "hls");
        let e = compose_stream_destination("https://cdn.example/live/manifest.mpd", "", None).unwrap();
        assert_eq!(e.protocol, "dash");
        assert_eq!(compose_stream_destination("rtsp://cam/stream", "", None).unwrap().protocol, "rtsp");
        assert_eq!(compose_stream_destination("udp://239.0.0.1:5000", "", None).unwrap().protocol, "udp");
        assert_eq!(compose_stream_destination("rtp://239.0.0.1:5002", "", None).unwrap().protocol, "rtp");
        assert_eq!(compose_stream_destination("tcp://host:9000", "", Some("mpegts")).unwrap().protocol, "mpegts");
        assert_eq!(compose_stream_destination("whip://host/app", "", None).unwrap().protocol, "webrtc");
        assert!(compose_stream_destination("udp://239.0.0.1:5000", "nope", None).is_err());
        assert!(compose_stream_destination("rtmp://studio/live", "a b", None).is_err());
        assert!(compose_stream_destination("rtmp://studio/live", "", Some("srt")).is_err());
        assert!(compose_stream_destination("srt://h:9000?streamid=x", "y", None).is_err());
        assert!(compose_stream_destination("ftp://host/x", "", None).is_err());

        let mut s = OutputState::new();
        let d = s.add_stream_destination("rtmp://studio/live", "secret", None).unwrap();
        assert_eq!(d, "rtmp://studio/live/secret");
        assert_eq!(s.destinations, vec![d.clone()]);
        assert!(s.add_stream_destination("rtmp://studio/live", "secret", None).is_err());
        let entry = s.destination_entry(&d).unwrap();
        assert_eq!(entry.target, "rtmp://studio/live");
        assert_eq!(entry.stream_key, "secret");
        assert_eq!(entry.protocol, "rtmp");
        s.start_broadcast(&d).unwrap();
        assert_eq!(s.active_stream_destination.as_deref(), Some(d.as_str()));
        let v = s.to_json();
        assert_eq!(v["destinationEntries"][0]["target"], json!("rtmp://studio/live"));
        assert_eq!(v["destinationEntries"][0]["streamKey"], json!("secret"));
        assert_eq!(v["destinationEntries"][0]["protocol"], json!("rtmp"));
        assert_eq!(v["destinationEntries"][0]["hasStreamKey"], json!(true));
    }
}
