use openstage_core::Document;

const SAMPLE: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<document version="4" original_document_path="tutorial/default.wcst" os="macosx">
	<assets>
		<asset name="Logo" unique_id="tutorial::logo.png_shot" type="shot" media-type="9" veil_track_count="0" created_for_layer="1" video_tracks="2" still_image_tracks="2" alpha_track_count="2" audio_tracks="0" />
		<asset name="Ripples" unique_id="tutorial::ripples.jpg_shot" type="shot" media-type="9" created_for_layer="3" audio_tracks="0" video_tracks="1" still_image_tracks="1" veil_track_count="0" alpha_track_count="0" />
		<asset name="" type="veil" media-type="7" unique_id="tutorial::veil_title" veil_track_count="1" alpha_track_count="1" />
		<asset url="tutorial/logo.png" video_tracks="1" still_image_tracks="1" name="logo.png" media-type="1" type="file" unique_id="tutorial::logo.png" />
	</assets>
	<shots>
		<shot unique_id="tutorial::logo.png_shot" event_type="2">
			<event unique_id="one_quad" start_time="0" end_time="0" event_type="4" channel_id="2" zorder="5">
				<event obj_pos="2.746,1.931" start_time="0" end_time="0" event_type="2" channel_id="1" mute="0" volume="0.5">
					<event play_flags="0" start_time="0" end_time="0" event_type="1" channel_id="1" ro_media_type="1986618479" media_in="0" media_out="0" default_action="2" />
				</event>
			</event>
		</shot>
		<shot event_type="2" unique_id="tutorial::ripples.jpg_shot">
			<event event_type="4" channel_id="1" zorder="2" unique_id="one_quad">
				<event event_type="2" channel_id="1" unique_id="tutorial::ripples.jpg">
					<event event_type="1" channel_id="1" ro_media_type="1986618479" />
				</event>
			</event>
		</shot>
		<shot event_type="2" unique_id="tutorial::veil_title">
			<event event_type="4" channel_id="1" zorder="10" unique_id="one_quad">
				<veil_graphic category="plain" type="veil_template" name="Just Color" unique_id="veil_template-gray1" input_count="3" color="136,136,136,136" width="720" height="90" text="">
					<area flow="v" border="10,10,10,10">
						<text text_id="1" text="Relaxation Techniques" font_id="arial_24" color="0,0,0" shadow="1" name="" />
					</area>
				</veil_graphic>
			</event>
		</shot>
	</shots>
	<extra foo="bar"><x a="1" /></extra>
</document>
"#;

#[test]
fn parses_wcst_assets_shots_and_layers() {
    let d = Document::from_wcst_str(SAMPLE).unwrap();
    assert_eq!(d.assets.len(), 4);
    assert_eq!(d.shots.len(), 3);
    assert_eq!(d.shots[0].name, "Logo");
    assert_eq!(d.shots[0].layer, Some(1));
    assert_eq!(d.shots[1].name, "Ripples");
    assert_eq!(d.shots[2].kind, "veil"); // no matching asset -> defaults, layer None
    assert_eq!(d.layer_names, vec!["Title", "Foreground", "Normal", "Background", "Audio"]);
    assert_eq!(d.shots_on_layer(3), vec![1usize]);
    assert_eq!(d.others.len(), 1);
    assert_eq!(d.others[0].name, "extra");
    assert_eq!(d.root_attrs.iter().find(|(k, _)| k == "version").unwrap().1, "4");
    // nested event tree preserved
    let first = &d.shots[0].node.children[0];
    assert_eq!(first.name, "event");
    assert_eq!(first.children.len(), 1);
    assert_eq!(first.children[0].children[0].attr("ro_media_type"), Some("1986618479"));
}

#[test]
fn roundtrip_serialize_reparse_is_lossless_for_model() {
    let d = Document::from_wcst_str(SAMPLE).unwrap();
    let text = d.to_wcst_string();
    let d2 = Document::from_wcst_str(&text).unwrap();
    assert_eq!(d.assets, d2.assets);
    assert_eq!(d.shots, d2.shots);
    assert_eq!(d.others, d2.others);
    assert_eq!(d.root_attrs, d2.root_attrs);
    // generated XML must be parseable twice
    let d3 = Document::from_wcst_str(&d2.to_wcst_string()).unwrap();
    assert_eq!(d2.shots, d3.shots);
}

#[test]
fn invalid_documents_rejected() {
    assert!(Document::from_wcst_str("<notdocument/>").is_err());
    assert!(Document::from_wcst_str("<document><assets></document>").is_err());
    assert!(Document::from_wcst_str("").is_err());
}

#[test]
fn switching_semantics_autolive_go_preview_live() {
    let mut d = Document::from_wcst_str(SAMPLE).unwrap();
    assert!(!d.auto_live);
    assert_eq!(d.live_shot_id(1), None);
    // manual: select preview, nothing live until Go
    d.set_active_shot(1, Some(0)).unwrap();
    assert_eq!(d.preview_shot_id(1), Some(0));
    assert_eq!(d.live_shot_id(1), None);
    // other layers unaffected
    assert_eq!(d.preview_shot_id(2), None);
    d.go(1).unwrap();
    assert_eq!(d.live_shot_id(1), Some(0));
    // layer isolation
    d.set_active_shot(2, Some(1)).unwrap();
    d.go(2).unwrap();
    assert_eq!(d.live_shot_id(2), Some(1));
    assert_eq!(d.live_shot_id(1), Some(0));
    // AutoLive on: selection goes live immediately
    d.set_auto_live(true);
    d.set_active_shot(1, Some(1)).unwrap();
    assert_eq!(d.live_shot_id(1), Some(1));
    // flip-flop swaps preview and live for a layer
    d.swap_live_preview(1).unwrap();
    assert_eq!(d.live_shot_id(1), Some(1));
    assert_eq!(d.preview_shot_id(1), Some(1));
    // invalid ids rejected
    assert!(d.set_active_shot(9, Some(0)).is_err());
    assert!(d.set_active_shot(1, Some(99)).is_err());
}

#[test]
fn add_remove_shot_and_adjust_indices() {
    let mut d = Document::from_wcst_str(SAMPLE).unwrap();
    let idx = d.add_shot_with_media(3, "C:/media/clip 1.mov");
    assert_eq!(d.shots[idx].name, "clip 1.mov");
    assert_eq!(d.shots_on_layer(3), vec![1usize, idx]);
    d.set_active_shot(3, Some(idx)).unwrap();
    d.go(3).unwrap();
    assert_eq!(d.live_shot_id(3), Some(idx));
    // removing an earlier shot shifts references
    d.set_active_shot(1, Some(0)).unwrap();
    d.go(1).unwrap();
    d.remove_shot(0);
    assert_eq!(d.live_shot_id(1), None); // shot 0 removed -> live cleared? live[1] was 0 -> cleared
    assert!(d.live_shot_id(3).is_some());
    assert_eq!(d.shots.len(), 3);
}

#[test]
fn transition_properties() {
    let mut d = Document::new();
    assert_eq!(d.transition_speed, "normal");
    for s in ["slowest", "slow", "normal", "fast", "fastest"] {
        assert!(d.set_transition_speed(s).is_ok());
    }
    assert!(d.set_transition_speed("ludicrous").is_err());
    assert!(d.set_active_transition_index(1).is_ok());
    assert!(d.set_active_transition_index(2).is_ok());
    assert!(d.set_active_transition_index(3).is_err());
}
