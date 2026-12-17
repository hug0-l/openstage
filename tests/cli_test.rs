use std::process::Command;

const SAMPLE: &str = r#"<document version="4">
  <assets>
    <asset name="Logo" unique_id="s1" type="shot" media-type="9" created_for_layer="1" />
    <asset name="Ripples" unique_id="s2" type="shot" media-type="9" created_for_layer="3" />
    <asset name="river" unique_id="s3" type="shot" media-type="9" created_for_layer="3" />
  </assets>
  <shots>
    <shot unique_id="s1" event_type="2" />
    <shot unique_id="s2" event_type="2" />
    <shot unique_id="s3" event_type="2" />
  </shots>
</document>"#;

fn temp(name: &str) -> std::path::PathBuf {
    let mut p = std::env::temp_dir();
    p.push(format!("openstage_cli_{}_{}.wcst", name, std::process::id()));
    p
}

fn exe() -> &'static str { env!("CARGO_BIN_EXE_openstage") }

#[test]
fn create_then_inspect() {
    let p = temp("create");
    let out = Command::new(exe()).args(["create", p.to_str().unwrap()]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let out = Command::new(exe()).args(["inspect", p.to_str().unwrap()]).output().unwrap();
    assert!(out.status.success());
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["kind"], "wcst document");
    assert_eq!(v["layers"][0], "Title");
    assert_eq!(v["shots"].as_array().unwrap().len(), 0);
    let _ = std::fs::remove_file(&p);
}

#[test]
fn switch_layer_by_name_and_index_autolive_save() {
    let p = temp("switch");
    std::fs::write(&p, SAMPLE).unwrap();
    // switch by layer name, AutoLive on
    let out = Command::new(exe())
        .args(["switch", p.to_str().unwrap(), "normal", "1", "--auto-live", "--save"])
        .output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["layer"], "Normal");
    assert_eq!(v["preview"], 1);
    assert_eq!(v["live"], 1);
    assert_eq!(v["auto_live"], true);
    assert_eq!(v["saved"], true);
    // the saved file now has AutoLive persisted through selection semantics
    let out = Command::new(exe()).args(["inspect", p.to_str().unwrap()]).output().unwrap();
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["shots"].as_array().unwrap().len(), 3);
    let _ = std::fs::remove_file(&p);
}

#[test]
fn addshot_creates_and_saves_shot_on_layer() {
    let p = temp("addshot");
    let out = Command::new(exe()).args(["create", p.to_str().unwrap()]).output().unwrap();
    assert!(out.status.success());
    let out = Command::new(exe())
        .args(["addshot", p.to_str().unwrap(), "normal", "C:/media/clip 1.mov", "--save"])
        .output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["layer"], "Normal");
    assert_eq!(v["shot_id"], 1);
    assert_eq!(v["name"], "clip 1.mov");
    assert_eq!(v["saved"], true);
    // persisted: inspect shows one shot created for layer 3
    let out = Command::new(exe()).args(["inspect", p.to_str().unwrap()]).output().unwrap();
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["shots"].as_array().unwrap().len(), 1);
    assert_eq!(v["shots"][0]["layer"], 3);
    let _ = std::fs::remove_file(&p);
}

#[test]
fn switch_errors() {
    let p = temp("err");
    std::fs::write(&p, SAMPLE).unwrap();
    let out = Command::new(exe()).args(["switch", p.to_str().unwrap(), "nosuchlayer", "0"]).output().unwrap();
    assert_eq!(out.status.code(), Some(4));
    let out = Command::new(exe()).args(["switch", p.to_str().unwrap(), "Title", "99"]).output().unwrap();
    assert_eq!(out.status.code(), Some(4));
    let out = Command::new(exe()).args(["inspect", "C:/does/not/exist.wcst"]).output().unwrap();
    assert_eq!(out.status.code(), Some(2));
    let _ = std::fs::remove_file(&p);
}

#[test]
fn inspect_invalid_wcst_fails() {
    let p = temp("bad");
    std::fs::write(&p, "<notdocument/>").unwrap();
    let out = Command::new(exe()).args(["inspect", p.to_str().unwrap()]).output().unwrap();
    assert_eq!(out.status.code(), Some(3));
    let _ = std::fs::remove_file(&p);
}
