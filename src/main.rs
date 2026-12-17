//! OpenStage CLI — `.wcst` inspect, create, and layer switching.
use std::process::ExitCode;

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

fn usage() {
    eprintln!("openstage {}", env!("CARGO_PKG_VERSION"));
    eprintln!("usage:");
    eprintln!("  openstage inspect <file.wcst>");
    eprintln!("  openstage create <file.wcst>");
    eprintln!("  openstage addshot <file.wcst> <layer-name|1-based-index> <media-path> [--save]");
    eprintln!("  openstage switch <file.wcst> <layer-name|1-based-index> <shot-index> [--auto-live] [--save]");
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
        Some("version") | Some("--version") => { println!("openstage {}", env!("CARGO_PKG_VERSION")); ExitCode::SUCCESS }
        _ => { usage(); ExitCode::from(64) }
    }
}
