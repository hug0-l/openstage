//! Multistream destination controller model.
//!
//! Captures the 22 API JSON keys, the seven endpoint path templates, the four
//! license limits and the per-destination session lifecycle (create session ->
//! connect -> check destinations -> start/reconnect -> delete session). The
//! service base URL is runtime configuration; endpoint paths are relative.

use std::collections::BTreeMap;

use serde_json::{json, Value};

pub const API_KEYS: [&str; 22] = [
    "controllerUrl",
    "regionalControllerUrl",
    "maxActiveSessions",
    "maxActiveDestinations",
    "maxInputBitrateKbps",
    "maxSessionDurationMinutes",
    "user/plan",
    "rtmpUrl",
    "rtmpKey",
    "session",
    "info",
    "lastConnectionError",
    "failedDestinations",
    "activeDestinationsIds",
    "destinationId",
    "destinationsList",
    "started",
    "destinations",
    "title",
    "description",
    "region",
    "selected",
];

pub const LICENSE_LIMITS: [&str; 4] = [
    "max_multistream_duration",
    "max_multistream_kbps",
    "max_multistream_destinations",
    "max_multistream_outputs",
];

/// Relative endpoint path templates.
pub fn endpoint_start(session: &str) -> String {
    format!("session/{session}/start")
}
pub fn endpoint_stop(session: &str) -> String {
    format!("session/{session}/stop")
}
pub fn endpoint_destination(session: &str) -> String {
    format!("session/{session}/destination")
}
pub fn endpoint_destination_id(session: &str, dest: &str) -> String {
    format!("session/{session}/destination/{dest}")
}
pub fn endpoint_selection(session: &str, dest: &str) -> String {
    format!("session/{session}/destination/{dest}/selection")
}
pub fn endpoint_details(title: &str) -> String {
    format!("session/details?title={title}")
}
pub fn endpoint_session(session: &str) -> String {
    format!("session/{session}")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamingState {
    Idle,
    Starting,
    Streaming,
    Reconnecting,
    Failed,
    Stopped,
}

impl StreamingState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Starting => "starting",
            Self::Streaming => "streaming",
            Self::Reconnecting => "reconnecting",
            Self::Failed => "failed",
            Self::Stopped => "stopped",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Destination {
    pub destination_id: String,
    pub rtmp_url: String,
    pub rtmp_key: String,
    pub state: StreamingState,
    pub last_connection_error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LicenseLimits {
    pub max_active_sessions: u32,
    pub max_active_destinations: u32,
    pub max_input_bitrate_kbps: u32,
    pub max_session_duration_minutes: u32,
    pub max_outputs: u32,
}

impl Default for LicenseLimits {
    fn default() -> Self {
        Self {
            max_active_sessions: 1,
            max_active_destinations: 4,
            max_input_bitrate_kbps: 12_000,
            max_session_duration_minutes: 240,
            max_outputs: 4,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct MultistreamController {
    pub session_id: Option<String>,
    pub region: String,
    pub session_url: String,
    pub started: bool,
    pub destinations: BTreeMap<String, Destination>,
    pub limits: LicenseLimits,
    pub logs: Vec<String>,
    pub failed_destinations: Vec<String>,
}

impl MultistreamController {
    pub fn new(limits: LicenseLimits) -> Self {
        Self { limits, ..Self::default() }
    }

    fn log(&mut self, line: String) {
        self.logs.push(line);
    }

    /// Create and connect a new session.
    pub fn create_session(&mut self, session_id: &str, region: &str, url: &str) -> Result<(), String> {
        if self.limits.max_active_sessions == 0 {
            return Err("#multistream: Getting license constraints failed.".into());
        }
        self.log(format!("#multistream {session_id} : Creating Session"));
        self.log(format!("Created Session Region={region} Url={url}"));
        self.log(format!("Connecting to Session Region={region} Url={url}"));
        self.session_id = Some(session_id.to_string());
        self.region = region.to_string();
        self.session_url = url.to_string();
        self.started = false;
        self.destinations.clear();
        self.failed_destinations.clear();
        Ok(())
    }

    /// Add a destination, enforcing the destination/output limit.
    pub fn add_destination(&mut self, id: &str, rtmp_url: &str, rtmp_key: &str) -> Result<(), String> {
        if self.destinations.len() as u32 >= self.limits.max_active_destinations
            || self.destinations.len() as u32 >= self.limits.max_outputs
        {
            self.log(format!("p_multistream_cannot_enable_destination {id}"));
            return Err("max_multistream_destinations reached".into());
        }
        self.destinations.insert(
            id.to_string(),
            Destination {
                destination_id: id.to_string(),
                rtmp_url: rtmp_url.to_string(),
                rtmp_key: rtmp_key.to_string(),
                state: StreamingState::Idle,
                last_connection_error: None,
            },
        );
        Ok(())
    }

    /// Start the session: requires at least one destination and a started session.
    pub fn start(&mut self) -> Result<(), String> {
        let Some(session) = self.session_id.clone() else {
            return Err("p_multistream_parent_not_started".into());
        };
        if self.destinations.is_empty() {
            self.log("No destinations on server, recreating session".into());
            return Err("No active destinations, recreating session.".into());
        }
        self.started = true;
        let mut lines = Vec::new();
        for dest in self.destinations.values_mut() {
            dest.state = StreamingState::Starting;
            lines.push(format!(
                "session not found {session}. Starting Destination {}",
                dest.destination_id
            ));
        }
        for dest in self.destinations.values_mut() {
            dest.state = StreamingState::Streaming;
        }
        self.logs.extend(lines);
        Ok(())
    }

    /// Periodic destination check: reconnect streaming destinations, retry failed
    /// ones, and log failures with the recovered format.
    pub fn check_destinations(&mut self) -> Vec<String> {
        let mut events = Vec::new();
        let mut lines = Vec::new();
        let mut failed = Vec::new();
        if !self.started {
            self.log("Checking state of destinations".into());
            return events;
        }
        for dest in self.destinations.values_mut() {
            match dest.state {
                StreamingState::Streaming => {
                    lines.push(format!(
                        "Destination {} [{}] is streaming : reconnecting",
                        dest.destination_id, dest.rtmp_url
                    ));
                    dest.state = StreamingState::Reconnecting;
                    events.push(format!("reconnected {} {}", dest.destination_id, dest.rtmp_url));
                    dest.state = StreamingState::Streaming;
                }
                StreamingState::Failed => {
                    let err = dest.last_connection_error.clone().unwrap_or_default();
                    lines.push(format!(
                        "#multistream destination {} [{}] : failed : error: {} ",
                        dest.destination_id, dest.rtmp_url, err
                    ));
                    failed.push(dest.destination_id.clone());
                }
                _ => {}
            }
        }
        self.logs.extend(lines);
        for id in failed {
            if !self.failed_destinations.contains(&id) {
                self.failed_destinations.push(id);
            }
        }
        events
    }

    /// Mark a destination failed (used by the connection callback).
    pub fn destination_failed(&mut self, id: &str, error: &str) {
        if let Some(dest) = self.destinations.get_mut(id) {
            dest.state = StreamingState::Failed;
            dest.last_connection_error = Some(error.to_string());
        }
        if !self.failed_destinations.iter().any(|d| d == id) {
            self.failed_destinations.push(id.to_string());
        }
        self.log(format!(
            "#multistream destination {} : failed : error: {} ",
            id, error
        ));
    }

    /// Stop and delete the session.
    pub fn delete_session(&mut self) {
        if self.session_id.is_some() {
            self.log("Deleting session".into());
            self.log("Deleted session".into());
        }
        self.started = false;
        for dest in self.destinations.values_mut() {
            dest.state = StreamingState::Stopped;
        }
        self.session_id = None;
    }

    pub fn active_destination_ids(&self) -> Vec<String> {
        self.destinations
            .values()
            .filter(|d| matches!(d.state, StreamingState::Streaming | StreamingState::Starting | StreamingState::Reconnecting))
            .map(|d| d.destination_id.clone())
            .collect()
    }

    pub fn to_json(&self) -> Value {
        let destinations: Vec<Value> = self
            .destinations
            .values()
            .map(|d| {
                json!({
                    "destinationId": d.destination_id,
                    "rtmpUrl": d.rtmp_url,
                    "rtmpKey": d.rtmp_key,
                    "state": d.state.as_str(),
                    "lastConnectionError": d.last_connection_error,
                })
            })
            .collect();
        json!({
            "session": self.session_id,
            "region": self.region,
            "sessionUrl": self.session_url,
            "started": self.started,
            "maxActiveSessions": self.limits.max_active_sessions,
            "maxActiveDestinations": self.limits.max_active_destinations,
            "maxInputBitrateKbps": self.limits.max_input_bitrate_kbps,
            "maxSessionDurationMinutes": self.limits.max_session_duration_minutes,
            "destinationsList": destinations,
            "activeDestinationsIds": self.active_destination_ids(),
            "failedDestinations": self.failed_destinations,
            "logs": self.logs,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_templates_and_limits() {
        assert_eq!(API_KEYS.len(), 22);
        assert!(API_KEYS.contains(&"user/plan"));
        assert!(API_KEYS.contains(&"failedDestinations"));
        assert_eq!(LICENSE_LIMITS.len(), 4);
        assert_eq!(endpoint_start("abc"), "session/abc/start");
        assert_eq!(endpoint_stop("abc"), "session/abc/stop");
        assert_eq!(endpoint_destination("abc"), "session/abc/destination");
        assert_eq!(endpoint_destination_id("abc", "d1"), "session/abc/destination/d1");
        assert_eq!(endpoint_selection("abc", "d1"), "session/abc/destination/d1/selection");
        assert_eq!(endpoint_details("My Show"), "session/details?title=My Show");
        assert_eq!(endpoint_session("abc"), "session/abc");
    }

    #[test]
    fn lifecycle_create_add_start_check_delete() {
        let mut c = MultistreamController::new(LicenseLimits { max_active_destinations: 2, ..Default::default() });
        assert!(c.start().is_err());
        c.create_session("s1", "us-west", "https://example.invalid/session/s1").unwrap();
        assert!(c.start().is_err()); // no destinations
        c.add_destination("d1", "rtmp://a/live", "k1").unwrap();
        c.add_destination("d2", "rtmp://b/live", "k2").unwrap();
        assert!(c.add_destination("d3", "rtmp://c/live", "k3").is_err());
        assert!(c.logs.iter().any(|l| l.contains("p_multistream_cannot_enable_destination d3")));
        c.start().unwrap();
        assert!(c.started);
        assert_eq!(c.active_destination_ids(), vec!["d1", "d2"]);
        let events = c.check_destinations();
        assert_eq!(events.len(), 2);
        c.destination_failed("d2", "timeout");
        assert_eq!(c.failed_destinations, vec!["d2"]);
        assert_eq!(c.to_json()["destinationsList"][1]["state"], "failed");
        c.delete_session();
        assert!(!c.started);
        assert!(c.session_id.is_none());
        assert!(c.logs.contains(&"Deleted session".to_string()));
    }
}
