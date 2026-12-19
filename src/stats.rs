//! Specimen-shaped stats endpoints (OpenStage-owned values).
//!
//! - `GET /api/v1/stats/legend.json` returns the recovered legend object shape
//!   `{system, outputs, names}`.
//! - `GET /api/v1/stats.json?args={...}` returns the recovered curve-array shape
//!   `[{id, time_span_usec:[t0,t1,1000000], points:[[usec,value]...], units, range_max}]`.
//!
//! The metric values are OpenStage's own real server counters sampled into a
//! small ring buffer on each request:
//! - `cpu` = request workload proxy: number of requests in the last 1 s, capped
//!   at 100 (units `%`).
//! - `memory` = state footprint gauge: serialized document + outputs + settings
//!   bytes divided by 1 GiB (units `GB`), not OS RSS.
//! - output stats are derived from those counters/state (e.g. `document_fps` is
//!   the canvas fps while an output is active, `packets_sent` mirrors request
//!   count, `bytes_sent` mirrors the footprint gauge); unavailable encoder
//!   counters are 0.
use std::collections::VecDeque;

use serde_json::{json, Value};

use crate::outputs::OutputState;

/// Capacity of the in-memory metric ring buffer.
pub const METRICS_RING_CAPACITY: usize = 512;
/// Constant third element of `time_span_usec` recovered from the specimen.
pub const STATS_TIME_BASE_USEC: i64 = 1_000_000;
/// Default `duration_sec` when omitted from `args`.
pub const DEFAULT_DURATION_SEC: u64 = 60;
/// Maximum accepted `duration_sec` (24 h).
pub const MAX_DURATION_SEC: u64 = 86_400;

/// One sampled point of the server's own counters.
#[derive(Clone, Debug, PartialEq)]
pub struct MetricSample {
    /// Microseconds since the server state was created.
    pub t_usec: u64,
    /// Request-workload proxy in percent (0..=100).
    pub cpu: f64,
    /// State-footprint gauge in GiB.
    pub memory: f64,
    /// Cumulative request count at sample time.
    pub requests: u64,
    /// Raw footprint bytes at sample time.
    pub memory_bytes: u64,
}

fn memory_gb(bytes: u64) -> f64 {
    bytes as f64 / 1_073_741_824.0
}

/// Small ring buffer of sampled metrics plus the real request counters behind them.
pub struct MetricsRing {
    samples: VecDeque<MetricSample>,
    capacity: usize,
    request_times: VecDeque<u64>,
    request_count: u64,
}

impl Default for MetricsRing {
    fn default() -> Self { Self::new(METRICS_RING_CAPACITY) }
}

impl MetricsRing {
    pub fn new(capacity: usize) -> Self {
        let capacity = capacity.max(1);
        Self {
            samples: VecDeque::with_capacity(capacity),
            capacity,
            request_times: VecDeque::new(),
            request_count: 0,
        }
    }

    fn push_sample(&mut self, sample: MetricSample) {
        if self.samples.len() >= self.capacity {
            self.samples.pop_front();
        }
        self.samples.push_back(sample);
    }

    /// Initial sample at t=0 (not a request).
    pub fn push_initial(&mut self, memory_bytes: u64) {
        self.push_sample(MetricSample {
            t_usec: 0,
            cpu: 0.0,
            memory: memory_gb(memory_bytes),
            requests: 0,
            memory_bytes,
        });
    }

    /// Record one request at `t_usec` with the current footprint byte count.
    pub fn record(&mut self, t_usec: u64, memory_bytes: u64) -> MetricSample {
        self.request_count += 1;
        self.request_times.push_back(t_usec);
        while let Some(&front) = self.request_times.front() {
            if t_usec.saturating_sub(front) > 1_000_000 {
                self.request_times.pop_front();
            } else {
                break;
            }
        }
        let cpu = (self.request_times.len() as f64).min(100.0);
        let sample = MetricSample {
            t_usec,
            cpu,
            memory: memory_gb(memory_bytes),
            requests: self.request_count,
            memory_bytes,
        };
        self.push_sample(sample.clone());
        sample
    }

    pub fn samples(&self) -> &VecDeque<MetricSample> { &self.samples }
    pub fn len(&self) -> usize { self.samples.len() }
    pub fn is_empty(&self) -> bool { self.samples.is_empty() }
    pub fn request_count(&self) -> u64 { self.request_count }
    pub fn capacity(&self) -> usize { self.capacity }
}

/// Parsed `args` query JSON for `/api/v1/stats.json`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatsQuery {
    pub requested_stats_ids: Vec<String>,
    pub time_utc_sec: u64,
    pub duration_sec: u64,
    /// Raw `resample` value (default `0xFFFFFFFF`); clamped to `duration_sec` later.
    pub resample: u64,
    pub doc_id: i64,
}

/// Parse the `args` query value (JSON object). Defaults follow the recovered handler:
/// `time_utc_sec` 0, `duration_sec` 60 (valid 1..=86400), `resample` 0xFFFFFFFF,
/// `doc_id` 0, `requested_stats_ids` empty.
pub fn parse_args(raw: &str) -> Result<StatsQuery, String> {
    let value: Value = serde_json::from_str(raw).map_err(|e| format!("args: invalid JSON: {e}"))?;
    let obj = value.as_object().ok_or("args must be a JSON object")?;

    let requested_stats_ids = match obj.get("requested_stats_ids") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(items)) => {
            let mut ids: Vec<String> = Vec::new();
            for item in items {
                if let Some(s) = item.as_str() {
                    let s = s.trim();
                    if !s.is_empty() && !ids.iter().any(|existing| existing == s) {
                        ids.push(s.to_string());
                    }
                }
            }
            ids
        }
        Some(_) => return Err("'requested_stats_ids' must be an array of strings".into()),
    };

    let time_utc_sec = match obj.get("time_utc_sec") {
        None | Some(Value::Null) => 0,
        Some(v) => v.as_u64().ok_or("'time_utc_sec' must be a non-negative integer")?,
    };

    let duration_sec = match obj.get("duration_sec") {
        None | Some(Value::Null) => DEFAULT_DURATION_SEC,
        Some(v) => {
            let n = v.as_i64().ok_or("'duration_sec' must be an integer")?;
            if n < 1 || n as u64 > MAX_DURATION_SEC {
                return Err(format!("'duration_sec' must be within 1..={MAX_DURATION_SEC}"));
            }
            n as u64
        }
    };

    let resample = match obj.get("resample") {
        None | Some(Value::Null) => u32::MAX as u64,
        Some(v) => {
            let n = v.as_i64().ok_or("'resample' must be an integer")?;
            if n < 0 {
                return Err("'resample' must be non-negative".into());
            }
            n as u64
        }
    };
    if resample == 0 {
        return Err("'resample' must be greater than 0".into());
    }

    let doc_id = match obj.get("doc_id") {
        None | Some(Value::Null) => 0,
        Some(v) => v.as_i64().ok_or("'doc_id' must be an integer")?,
    };

    Ok(StatsQuery { requested_stats_ids, time_utc_sec, duration_sec, resample, doc_id })
}

/// Effective point count: `resample` is clamped to `duration_sec`, then
/// `duration_sec / (duration_sec / min(resample, duration_sec))` (recovered formula).
pub fn effective_point_count(duration_sec: u64, resample: u64) -> Result<u64, String> {
    if resample == 0 {
        return Err("'resample' must be greater than 0".into());
    }
    let eff = resample.min(duration_sec);
    if eff == 0 {
        return Err("'resample' yields zero points".into());
    }
    let buckets = duration_sec / (duration_sec / eff);
    if buckets == 0 {
        return Err("'resample' yields zero points".into());
    }
    Ok(buckets)
}

/// Legend request validation: the only recovered member is `doc_id`, which is
/// ignored here (the local server serves one document).
pub fn parse_legend_args(raw: &str) -> Result<(), String> {
    let value: Value = serde_json::from_str(raw).map_err(|e| format!("args: invalid JSON: {e}"))?;
    if !value.is_object() {
        return Err("args must be a JSON object".into());
    }
    Ok(())
}

/// System stat ids always present in the legend.
pub const SYSTEM_STATS: [&str; 2] = ["cpu", "memory"];

/// ISO-output stat names (4-entry map recovered from the specimen).
pub const ISO_STATS: [&str; 4] = [
    "document_fps",
    "output_bps",
    "videoQueueSeconds",
    "audioQueueSeconds",
];

/// Live-output stat names (20-entry map recovered from the specimen).
pub const LIVE_STATS: [&str; 20] = [
    "document_fps",
    "output_bps",
    "videoQueueSeconds",
    "audioQueueSeconds",
    "packets_sent",
    "packets_lost",
    "packets_resent",
    "packets_dropped",
    "bytes_sent",
    "bytes_resent",
    "bytes_dropped",
    "duration",
    "round_trip_time",
    "estimated_bandwidth",
    "packets_in_flight",
    "packets_send_buffer",
    "bytes_send_buffer",
    "time_send_buffer",
    "disconnects",
    "viewership",
];

pub fn stat_units(stat: &str) -> &'static str {
    match stat {
        "cpu" => "%",
        "memory" => "GB",
        "document_fps" => "fps",
        "output_bps" => "bps",
        "videoQueueSeconds" | "audioQueueSeconds" => "seconds",
        "packets_sent" | "packets_lost" | "packets_resent" | "packets_dropped"
        | "packets_in_flight" | "packets_send_buffer" => "packets",
        "bytes_sent" | "bytes_resent" | "bytes_dropped" | "bytes_send_buffer" => "KB",
        "duration" | "round_trip_time" | "time_send_buffer" => "ms",
        "estimated_bandwidth" => "Mbps",
        _ => "",
    }
}

pub fn stat_display_name(stat: &str) -> &'static str {
    match stat {
        "cpu" => "CPU usage",
        "memory" => "Memory usage",
        "document_fps" => "FPS",
        "output_bps" => "Bitrate",
        "videoQueueSeconds" => "Video queue",
        "audioQueueSeconds" => "Audio queue",
        "packets_sent" => "Packets sent",
        "packets_lost" => "Packets lost",
        "packets_resent" => "Packets resent",
        "packets_dropped" => "Packets dropped",
        "bytes_sent" => "Bytes sent",
        "bytes_resent" => "Bytes resent",
        "bytes_dropped" => "Bytes dropped",
        "duration" => "Connection duration",
        "round_trip_time" => "Round-trip time",
        "estimated_bandwidth" => "Estimated bandwidth",
        "packets_in_flight" => "Packets in flight",
        "packets_send_buffer" => "Packets in send buffer",
        "bytes_send_buffer" => "Bytes in send buffer",
        "time_send_buffer" => "Time in send buffer",
        "disconnects" => "Disconnects",
        "viewership" => "Viewership",
        _ => "",
    }
}

struct OutputDesc {
    id: String,
    display: String,
    stats: Vec<&'static str>,
}

/// Outputs exposed by this server: one live output per configured destination
/// (id `"1"`, `"2"`, ...) and the ISO record output (id `"iso"`) while enabled.
fn output_descs(outputs: &OutputState) -> Vec<OutputDesc> {
    let mut descs = Vec::new();
    for (i, dest) in outputs.destinations.iter().enumerate() {
        descs.push(OutputDesc {
            id: (i + 1).to_string(),
            display: if dest.trim().is_empty() { format!("Output {}", i + 1) } else { dest.clone() },
            stats: LIVE_STATS.to_vec(),
        });
    }
    if outputs.iso_record {
        descs.push(OutputDesc {
            id: "iso".to_string(),
            display: "ISO record".to_string(),
            stats: ISO_STATS.to_vec(),
        });
    }
    descs
}

/// Build the legend JSON object `{system, outputs, names}` from the output state.
pub fn legend_json(outputs: &OutputState) -> Value {
    let descs = output_descs(outputs);
    let mut outputs_json: Vec<Value> = Vec::new();
    let mut names = serde_json::Map::new();
    names.insert("cpu".to_string(), json!(stat_display_name("cpu")));
    names.insert("memory".to_string(), json!(stat_display_name("memory")));

    for desc in &descs {
        let stat_ids: Vec<String> = desc.stats.iter().map(|stat| format!("o{}_{}", desc.id, stat)).collect();
        names.insert(desc.id.clone(), json!(desc.display));
        for stat in &desc.stats {
            let id = format!("o{}_{}", desc.id, stat);
            names.insert(id, json!(stat_display_name(stat)));
        }
        outputs_json.push(json!({ "id": desc.id, "stats": stat_ids }));
    }

    json!({
        "system": SYSTEM_STATS,
        "outputs": outputs_json,
        "names": Value::Object(names),
    })
}

enum SeriesKind {
    Cpu,
    Memory,
    Output { stat: String },
}

fn resolve_series(id: &str, descs: &[OutputDesc]) -> Option<SeriesKind> {
    match id {
        "cpu" => Some(SeriesKind::Cpu),
        "memory" => Some(SeriesKind::Memory),
        _ => {
            let mut best: Option<(&OutputDesc, &str)> = None;
            for desc in descs {
                let prefix = format!("o{}_", desc.id);
                if let Some(rest) = id.strip_prefix(&prefix) {
                    if desc.stats.contains(&rest) {
                        let better = match best {
                            Some((prev, _)) => prefix.len() > format!("o{}_", prev.id).len(),
                            None => true,
                        };
                        if better {
                            best = Some((desc, rest));
                        }
                    }
                }
            }
            best.map(|(_, stat)| SeriesKind::Output { stat: stat.to_string() })
        }
    }
}

fn output_stat_value(stat: &str, sample: &MetricSample, active: bool, canvas_fps: f64) -> f64 {
    match stat {
        "document_fps" => if active { canvas_fps } else { 0.0 },
        "output_bps" => if active { sample.memory_bytes as f64 * 8.0 } else { 0.0 },
        "packets_sent" => sample.requests as f64,
        "bytes_sent" => sample.memory_bytes as f64,
        "duration" => sample.t_usec as f64 / 1000.0,
        _ => 0.0,
    }
}

/// Build the `stats.json?args=...` curve array.
///
/// `now_usec` is the server uptime in microseconds and `now_unix_usec` is the
/// current Unix time in microseconds. `canvas_fps` is the configured canvas rate
/// used by the `document_fps` output stat while an output is active.
pub fn query_response(
    ring: &MetricsRing,
    outputs: &OutputState,
    query: &StatsQuery,
    now_usec: u64,
    now_unix_usec: i64,
    canvas_fps: f64,
) -> Result<Value, String> {
    let count = effective_point_count(query.duration_sec, query.resample)?;
    let n = count as usize;
    let duration_usec = (query.duration_sec as i128) * 1_000_000;
    let end_usec: i64 = if query.time_utc_sec == 0 {
        now_unix_usec
    } else {
        let v = (query.time_utc_sec as i128) * 1_000_000;
        v.min(i64::MAX as i128) as i64
    };
    let start_usec = (end_usec as i128 - duration_usec).max(i64::MIN as i128) as i64;
    let span_usec = (end_usec as i128 - start_usec as i128) as i128;
    let state_start_unix_usec = now_unix_usec.saturating_sub(now_usec as i64);

    let descs = output_descs(outputs);
    let active_output = outputs.broadcast || outputs.record_to_disk;
    let mut curves: Vec<Value> = Vec::new();

    for id in &query.requested_stats_ids {
        let Some(kind) = resolve_series(id, &descs) else { continue };
        let mut sums = vec![0.0_f64; n];
        let mut counts = vec![0_u32; n];

        for sample in ring.samples() {
            if sample.t_usec > now_usec {
                continue;
            }
            let abs_t = state_start_unix_usec.saturating_add(sample.t_usec as i64);
            if abs_t < start_usec || abs_t > end_usec {
                continue;
            }
            let mut bucket = if span_usec > 0 {
                (((abs_t as i128 - start_usec as i128) * n as i128) / span_usec) as i128
            } else {
                0
            };
            if bucket < 0 {
                bucket = 0;
            }
            if bucket >= n as i128 {
                bucket = n as i128 - 1;
            }
            let idx = bucket as usize;
            let value = match &kind {
                SeriesKind::Cpu => sample.cpu,
                SeriesKind::Memory => sample.memory,
                SeriesKind::Output { stat } => {
                    output_stat_value(stat, sample, active_output, canvas_fps)
                }
            };
            sums[idx] += value;
            counts[idx] += 1;
        }

        // Bucket averages; empty buckets carry the previous value forward (0 before data).
        let mut values: Vec<f64> = Vec::with_capacity(n);
        let mut last = 0.0_f64;
        for i in 0..n {
            let value = if counts[i] > 0 {
                let avg = sums[i] / counts[i] as f64;
                last = avg;
                avg
            } else {
                last
            };
            values.push(value);
        }

        let (units, seed) = match &kind {
            SeriesKind::Cpu => ("%", 100_i64),
            SeriesKind::Memory => ("GB", 0_i64),
            SeriesKind::Output { stat } => {
                let units = stat_units(stat);
                (units, if units == "fps" { 60 } else { 0 })
            }
        };
        let max_value = values.iter().cloned().fold(0.0_f64, f64::max);
        let range_max = ((max_value + 1.0).floor().min(i32::MAX as f64) as i64)
            .max(seed)
            .max(1) as i32;

        let points: Vec<Value> = (0..n)
            .map(|i| {
                let t = start_usec as i128 + span_usec * i as i128 / n as i128;
                json!([t as i64, values[i]])
            })
            .collect();
        curves.push(json!({
            "id": id,
            "time_span_usec": [start_usec, end_usec, STATS_TIME_BASE_USEC],
            "points": points,
            "units": units,
            "range_max": range_max,
        }));
    }

    Ok(Value::Array(curves))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn args_defaults_and_validation() {
        let q = parse_args("{}").unwrap();
        assert_eq!(q.duration_sec, 60);
        assert_eq!(q.time_utc_sec, 0);
        assert_eq!(q.resample, u32::MAX as u64);
        assert_eq!(q.doc_id, 0);
        assert!(q.requested_stats_ids.is_empty());

        let q = parse_args(r#"{"requested_stats_ids":["cpu","memory","cpu","o1_document_fps"],"time_utc_sec":1700000000,"duration_sec":30,"resample":120,"doc_id":1}"#).unwrap();
        assert_eq!(q.requested_stats_ids, vec!["cpu", "memory", "o1_document_fps"]);
        assert_eq!(q.time_utc_sec, 1_700_000_000);
        assert_eq!(q.duration_sec, 30);
        assert_eq!(q.resample, 120);
        assert_eq!(q.doc_id, 1);

        for bad in [
            "[]",
            "{bad",
            r#"{"duration_sec":0}"#,
            r#"{"duration_sec":86401}"#,
            r#"{"resample":0}"#,
            r#"{"time_utc_sec":-1}"#,
            r#"{"doc_id":"x"}"#,
            r#"{"requested_stats_ids":"cpu"}"#,
        ] {
            assert!(parse_args(bad).is_err(), "expected error for {bad}");
        }
    }

    #[test]
    fn effective_counts_follow_recovered_formula() {
        assert_eq!(effective_point_count(60, u32::MAX as u64).unwrap(), 60);
        assert_eq!(effective_point_count(60, 1200).unwrap(), 60);
        assert_eq!(effective_point_count(60, 7).unwrap(), 7);
        assert_eq!(effective_point_count(1, 5).unwrap(), 1);
        assert!(effective_point_count(60, 0).is_err());
    }

    #[test]
    fn legend_contains_system_outputs_and_names() {
        let outputs = OutputState::new();
        let v = legend_json(&outputs);
        assert_eq!(v["system"], json!(["cpu", "memory"]));
        assert_eq!(v["outputs"], json!([]));
        assert_eq!(v["names"]["cpu"], "CPU usage");
        assert_eq!(v["names"]["memory"], "Memory usage");

        let mut outputs = OutputState::new();
        outputs.add_destination("rtmp://example/live");
        outputs.iso_record = true;
        let v = legend_json(&outputs);
        let outs = v["outputs"].as_array().unwrap();
        assert_eq!(outs.len(), 2);
        assert_eq!(outs[0]["id"], "1");
        assert_eq!(outs[0]["stats"].as_array().unwrap().len(), 20);
        assert_eq!(outs[0]["stats"][0], "o1_document_fps");
        assert_eq!(outs[1]["id"], "iso");
        assert_eq!(outs[1]["stats"].as_array().unwrap().len(), 4);
        assert_eq!(v["names"]["1"], "rtmp://example/live");
        assert_eq!(v["names"]["o1_document_fps"], "FPS");
        assert_eq!(v["names"]["o1_bytes_sent"], "Bytes sent");
        assert_eq!(v["names"]["oiso_document_fps"], "FPS");
        assert!(v["names"].get("oiso_bytes_sent").is_none(), "ISO map has 4 stats only");
    }

    #[test]
    fn stats_query_returns_curve_array_with_real_samples() {
        let mut ring = MetricsRing::new(8);
        ring.push_initial(1024);
        ring.record(500_000, 2048);
        ring.record(900_000, 4096);
        let mut outputs = OutputState::new();
        outputs.add_destination("rtmp://example/live");
        outputs.broadcast = true;
        let q = parse_args(r#"{"requested_stats_ids":["cpu","memory","o1_document_fps","o1_packets_sent","nope"],"duration_sec":1,"resample":100,"doc_id":0}"#).unwrap();
        let v = query_response(&ring, &outputs, &q, 1_000_000, 1_700_000_000_000_000, 30.0).unwrap();
        let arr = v.as_array().unwrap();
        assert_eq!(arr.len(), 4, "unknown id skipped: {v}");
        let cpu = &arr[0];
        assert_eq!(cpu["id"], "cpu");
        assert_eq!(cpu["units"], "%");
        assert_eq!(cpu["range_max"], 100);
        let span = cpu["time_span_usec"].as_array().unwrap();
        assert_eq!(span.len(), 3);
        assert_eq!(span[2], 1_000_000);
        assert_eq!(span[1].as_i64().unwrap() - span[0].as_i64().unwrap(), 1_000_000);
        let pts = cpu["points"].as_array().unwrap();
        assert_eq!(pts.len(), 1);
        // One bucket averages the samples inside the 1 s window: t=0 (0%), t=0.5 s (1
        // request in the last second), t=0.9 s (2 requests in the last second).
        assert_eq!(pts[0][1], 1.0);
        assert_eq!(arr[1]["units"], "GB");
        assert!(arr[1]["points"][0][1].as_f64().unwrap() > 0.0);
        assert_eq!(arr[2]["units"], "fps");
        assert_eq!(arr[2]["range_max"], 60);
        assert_eq!(arr[2]["points"][0][1], 30.0);
        assert_eq!(arr[3]["units"], "packets");
        assert_eq!(arr[3]["points"][0][1], 1.0);
    }
}
