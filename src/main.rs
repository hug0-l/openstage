//! OpenStage CLI — `.wcst` inspect, create, layer switching, and the local HTTP state feed.
use std::process::ExitCode;

use openstage_core::http_server::{HttpServer, ServerConfig};
use openstage_core::settings::Settings;
use openstage_core::Document;
use serde_json::json;

fn layer_arg(d: &Document, arg: &str) -> Option<usize> {
    if let Ok(n) = arg.parse::<i64>() {
        if n >= 1 {
            return d.layer_by_index((n - 1) as i32);
        }
    }
    d.layer_by_name(arg)
}

fn cmd_inspect(path: &str) -> ExitCode {
    let src = match std::fs::read_to_string(path) {
        Ok(s) => s,
        Err(e) => { eprintln!("openstage: cannot read {path}: {e}"); return ExitCode::from(2); }
    };
    match Document::from_wcst_str(&src) {
        Ok(d) => {
            let shots: Vec<serde_json::Value> = d.shots.iter().map(|s| json!({
                "unique_id": s.unique_id, "name": s.name, "kind": s.kind, "layer": s.layer
            })).collect();
            let out = json!({
                "kind": "wcst document", "path": path,
                "root_attrs": d.root_attrs, "layers": d.layer_names,
                "assets": d.assets.len(), "shots": shots,
                "other_children": d.others.len(),
                "auto_live": d.auto_live, "transition_speed": d.transition_speed,
            });
            println!("{}", serde_json::to_string_pretty(&out).unwrap_or_default());
            ExitCode::SUCCESS
        }
        Err(e) => { eprintln!("openstage: invalid .wcst ({path}): {e}"); ExitCode::from(3) }
    }
}

fn cmd_create(path: &str) -> ExitCode {
    let d = Document::new();
    match std::fs::write(path, d.to_wcst_string()) {
        Ok(()) => { println!("{}", json!({"kind": "wcst created", "path": path})); ExitCode::SUCCESS }
        Err(e) => { eprintln!("openstage: cannot write {path}: {e}"); ExitCode::from(2) }
    }
}

fn cmd_switch(path: &str, layer: &str, shot: usize, auto_live: bool, save: bool) -> ExitCode {
    let src = match std::fs::read_to_string(path) {
        Ok(s) => s,
        Err(e) => { eprintln!("openstage: cannot read {path}: {e}"); return ExitCode::from(2); }
    };
    let mut d = match Document::from_wcst_str(&src) {
        Ok(d) => d,
        Err(e) => { eprintln!("openstage: invalid .wcst ({path}): {e}"); return ExitCode::from(3); }
    };
    let Some(li) = layer_arg(&d, layer) else {
        eprintln!("openstage: no layer named/indexed '{layer}'");
        return ExitCode::from(4);
    };
    if d.set_active_shot(li, Some(shot)).is_err() {
        eprintln!("openstage: shot index {shot} out of range ({} shots)", d.shots.len());
        return ExitCode::from(4);
    }
    if auto_live {
        d.set_auto_live(true);
    }
    if d.go(li).is_err() {
        return ExitCode::from(4);
    }
    if save {
        if let Err(e) = std::fs::write(path, d.to_wcst_string()) {
            eprintln!("openstage: cannot write {path}: {e}");
            return ExitCode::from(2);
        }
    }
    println!("{}", serde_json::to_string_pretty(&json!({
        "kind": "switch", "path": path, "layer": d.layer_names[li],
        "preview": d.preview_shot_id(li), "live": d.live_shot_id(li),
        "auto_live": d.auto_live, "saved": save,
    })).unwrap_or_default());
    ExitCode::SUCCESS
}

fn cmd_addshot(path: &str, layer: &str, media: &str, save: bool) -> ExitCode {
    let src = match std::fs::read_to_string(path) {
        Ok(s) => s,
        Err(e) => { eprintln!("openstage: cannot read {path}: {e}"); return ExitCode::from(2); }
    };
    let mut d = match Document::from_wcst_str(&src) {
        Ok(d) => d,
        Err(e) => { eprintln!("openstage: invalid .wcst ({path}): {e}"); return ExitCode::from(3); }
    };
    let Some(li) = layer_arg(&d, layer) else {
        eprintln!("openstage: no layer named/indexed '{layer}'");
        return ExitCode::from(4);
    };
    let idx = d.add_shot_with_media((li + 1) as u32, media);
    if save {
        if let Err(e) = std::fs::write(path, d.to_wcst_string()) {
            eprintln!("openstage: cannot write {path}: {e}");
            return ExitCode::from(2);
        }
    }
    println!("{}", serde_json::to_string_pretty(&json!({
        "kind": "addshot", "path": path, "layer": d.layer_names[li],
        "shot_id": idx + 1, "index": idx, "name": d.shots[idx].name, "saved": save,
    })).unwrap_or_default());
    ExitCode::SUCCESS
}

fn flag_value<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.iter().position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .map(String::as_str)
}

/// `openstage serve <port> [--session-id X] [--session-key Y] [--streaming]`
/// `openstage ui <port> [...same flags]` (alias of `serve`)
/// `rest` is the argument list after the subcommand.
fn cmd_serve(rest: &[String]) -> ExitCode {
    let Some(port) = rest.first().and_then(|s| s.parse::<u16>().ok()) else {
        usage();
        return ExitCode::from(64);
    };
    let settings = match Settings::load_default() {
        Ok(s) => s,
        Err(e) => {
            eprintln!("openstage: {e}; using default settings");
            Settings::default()
        }
    };
    let mut config = ServerConfig::default();
    if let Some(v) = flag_value(rest, "--session-id") {
        config.session_id = v.to_string();
    }
    if let Some(v) = flag_value(rest, "--session-key") {
        config.session_key = v.to_string();
    }
    config.streaming = rest.iter().any(|a| a == "--streaming");

    let bind_addr = format!("127.0.0.1:{port}");
    let server = match HttpServer::bind(&bind_addr, &settings, config) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("openstage: cannot bind {bind_addr}: {e}");
            return ExitCode::from(2);
        }
    };
    let local = server.local_addr();
    println!("{}", json!({
        "kind": "serve",
        "url": format!("http://{local}"),
        "host": "127.0.0.1",
        "port": local.port(),
        "fixed_latency_ms": settings.fixed_latency_ms,
    }));
    // Keep the server (and its accept thread) alive until the process is stopped.
    loop {
        std::thread::park();
    }
}

fn usage() {
    eprintln!("openstage {}", env!("CARGO_PKG_VERSION"));
    eprintln!("usage:");
    eprintln!("  openstage inspect <file.wcst>");
    eprintln!("  openstage create <file.wcst>");
    eprintln!("  openstage addshot <file.wcst> <layer-name|1-based-index> <media-path> [--save]");
    eprintln!("  openstage switch <file.wcst> <layer-name|1-based-index> <shot-index> [--auto-live] [--save]");
    eprintln!("  openstage serve <port> [--session-id X] [--session-key Y] [--streaming]");
    eprintln!("  openstage ui <port>    (alias of serve; prints the Web GUI URL)");
    eprintln!("  openstage version");
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let flags: Vec<&str> = args.iter().filter(|a| a.starts_with("--")).map(|s| s.as_str()).collect();
    let has = |f: &str| flags.contains(&f);
    match args.first().map(String::as_str) {
        Some("inspect") => match args.get(1) {
            Some(p) => cmd_inspect(p),
            None => { usage(); ExitCode::from(64) }
        },
        Some("create") => match args.get(1) {
            Some(p) => cmd_create(p),
            None => { usage(); ExitCode::from(64) }
        },
        Some("addshot") => match (args.get(1), args.get(2), args.get(3)) {
            (Some(p), Some(l), Some(m)) => cmd_addshot(p, l, m, has("--save")),
            _ => { usage(); ExitCode::from(64) }
        },
        Some("switch") => match (args.get(1), args.get(2), args.get(3)) {
            (Some(p), Some(l), Some(s)) => match s.parse::<usize>() {
                Ok(idx) => cmd_switch(p, l, idx, has("--auto-live"), has("--save")),
                Err(_) => { usage(); ExitCode::from(64) }
            },
            _ => { usage(); ExitCode::from(64) }
        },
        Some("serve") | Some("ui") => cmd_serve(&args[1..]),
        Some("version") | Some("--version") => { println!("openstage {}", env!("CARGO_PKG_VERSION")); ExitCode::SUCCESS }
        _ => { usage(); ExitCode::from(64) }
    }
}
