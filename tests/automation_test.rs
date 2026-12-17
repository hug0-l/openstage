use openstage_core::automation::{id_of, index_of, name_matches, App};
use openstage_core::Document;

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

#[test]
fn compare_method_and_id_mapping() {
    assert!(name_matches("Ripples", "Ripples", 0));
    assert!(!name_matches("Ripples", " ripple", 1));
    assert!(name_matches("Ripples", "Rip", 1));
    assert!(!name_matches("Ripples", "rip", 1));
    assert!(!name_matches("Ripples", "RIP", 1));
    assert!(name_matches("Ripples", "RIPPLES", 2));
    assert!(name_matches("Ripples", "RIP", 3));
    assert!(!name_matches("Ripples", "RIP", 4)); // invalid method
    assert_eq!(id_of(0), 1);
    assert_eq!(index_of(1), Some(0));
    assert_eq!(index_of(0), None);
}

#[test]
fn app_document_lookup_semantics() {
    let mut app = App::new();
    app.open_document("Tutorial Doc", Document::from_wcst_str(SAMPLE).unwrap());
    app.open_document("Holiday Stream", Document::new());
    // 1-based indexing; 0/out-of-range -> None
    assert_eq!(app.document_by_index(1).map(|d| d.title.clone()), Some("Tutorial Doc".into()));
    assert!(app.document_by_index(0).is_none());
    assert!(app.document_by_index(3).is_none());
    assert_eq!(app.document_by_name("tutorial", 3).map(|d| d.title.clone()), Some("Tutorial Doc".into()));
    assert!(app.document_by_name("tutorial", 0).is_none());
    assert_eq!(app.document_by_name("Stream", 1).map(|d| d.title.clone()), Some("Holiday Stream".into()));
    assert!(app.document_by_name_ref("doc", 2).is_none());
    assert_eq!(app.documents.len(), 2);
}

#[test]
fn layer_and_shot_lookup_and_go_semantics() {
    let mut d = Document::from_wcst_str(SAMPLE).unwrap();
    assert_eq!(d.layer_by_name("normal"), Some(2));
    assert_eq!(d.layer_by_name("NORMAL"), Some(2));
    assert_eq!(d.layer_by_name("bogus"), None);
    assert_eq!(d.layer_by_index(0), Some(0));
    assert_eq!(d.layer_by_index(-1), None);
    assert_eq!(d.layer_by_index(5), None);

    // shot ID by name across document
    assert_eq!(d.shot_id_by_name("Ripples", 0), 2);
    assert_eq!(d.shot_id_by_name("Rip", 1), 2);
    assert_eq!(d.shot_id_by_name("rip", 1), 0);
    assert_eq!(d.shot_id_by_name("RIPPLES", 2), 2);
    assert_eq!(d.shot_id_by_name("nope", 3), 0);
    // layer-scoped lookups: layer 3 (index 2) has Ripples and river
    assert_eq!(d.layer_shot_count(2), 2);
    assert_eq!(d.layer_shot_id_by_name(2, "Ripples", 0), 2);
    assert_eq!(d.layer_shot_id_by_name(2, "Logo", 0), 0);
    assert_eq!(d.layer_shot_id_by_index(2, 0), 2);
    assert_eq!(d.layer_shot_id_by_index(2, 1), 3);
    assert_eq!(d.layer_shot_id_by_index(2, 2), 0);

    // Go/preview/live via shot IDs (AutoLive off)
    let title_layer = d.layer_by_name("Title").unwrap();
    d.set_active_shot(title_layer, Some(d.shot_index_by_id(1).unwrap())).unwrap();
    assert!(d.shot_is_preview(1));
    assert!(!d.shot_is_live(1));
    d.go(title_layer).unwrap();
    assert!(d.shot_is_live(1));

    // AutoLive flag + mute + visibility properties
    assert_eq!(d.auto_live_flag(), 0);
    d.set_auto_live_flag(true);
    assert_eq!(d.auto_live_flag(), 1);
    assert_eq!(d.audio_muted_to_speaker_flag(), 0);
    d.set_audio_muted_to_speaker(true);
    assert_eq!(d.audio_muted_to_speaker_flag(), 1);
    assert_eq!(d.layer_visible_flag(2), 1);
    assert!(d.set_layer_visible(2, false));
    assert_eq!(d.layer_visible_flag(2), 0);
    assert!(!d.set_layer_visible(9, false));

    // remove by shot id
    assert!(!d.remove_shot_id(0));
    assert!(!d.remove_shot_id(99));
    assert!(d.remove_shot_id(3));
    assert_eq!(d.shots.len(), 2);
    // transition speed string property
    assert!(d.set_transition_speed_str("fastest"));
    assert_eq!(d.transition_speed_value(), "fastest");
    assert!(!d.set_transition_speed_str("nope"));
}
