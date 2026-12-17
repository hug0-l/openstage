//! OpenStage CLI — `.wcst` inspect + document model demo.
use std::process::ExitCode;
use openstage_core::Document;

fn cmd_inspect(path: &str) -> ExitCode {
    let src = match std::fs::read_to_string(path) {
        Ok(s) => s,
        Err(e) => { eprintln!("openstage: cannot read {path}: {e}"); return ExitCode::from(2); }
    };
    match Document::from_wcst_str(&src) {
        Ok(d) => {
            let shots: Vec<serde_json::Value> = d.shots.iter().map(|s| serde_json::json!({
                "unique_id": s.unique_id, "name": s.name, "kind": s.kind, "layer": s.layer
            })).collect();
            let out = serde_json::json!({
                "kind": "wcst document",
                "path": path,
                "root_attrs": d.root_attrs,
                "layers": d.layer_names,
                "assets": d.assets.len(),
                "shots": shots,
                "other_children": d.others.len(),
                "auto_live": d.auto_live,
                "transition_speed": d.transition_speed,
            });
            println!("{}", serde_json::to_string_pretty(&out).unwrap_or_default());
            ExitCode::SUCCESS
        }
        Err(e) => { eprintln!("openstage: invalid .wcst ({path}): {e}"); ExitCode::from(3) }
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("inspect") => match args.get(1) {
            Some(p) => cmd_inspect(p),
            None => { eprintln!("usage: openstage inspect <file.wcst> | openstage version"); ExitCode::from(64) }
        },
        Some("version") | Some("--version") => { println!("openstage {}", env!("CARGO_PKG_VERSION")); ExitCode::SUCCESS }
        _ => { eprintln!("usage: openstage inspect <file.wcst> | openstage version"); ExitCode::from(64) }
    }
}
