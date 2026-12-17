use openstage_core::presets::{parse_presets, presets_in_group};

const PRESETS: &str = r#"<?xml version="1.0" encoding="utf-8" ?>
<preset_list version="7">
    <preset name="SRT Default: 1080p30 (4Mbps) x264 H.264" type="encoder" preset_supported="1" uuid="EB1EC534-BB88-4EA7-8B76-B279725E678A" merge_version="5" group="SRT">
        <movie format="SRT">
            <track type="1986618479" mo_enabled="1" mo_width="1920" mo_height="1080" codecname="x264" target_bit_rate="4000" fps="30" timescale="3000" />
            <track type="1635083375" mo_enabled="1" codecname="MPEG-4 Audio" bps="16" channels="2" samplerate="48000" timescale="48000" target_bit_rate="192" />
        </movie>
    </preset>
    <preset name="ProRes 1080p 16:9" type="encoder" preset_supported="1" uuid="11111111-2222-3333-4444-555555555555" merge_version="5" group="MezzanineMOV">
        <movie format="QuickTime">
            <track type="1986618479" mo_enabled="1" mo_width="1920" mo_height="1080" codecname="ProRes" target_bit_rate="0" fps="30" />
            <track type="1635083375" mo_enabled="1" codecname="LPCM" bps="24" channels="2" samplerate="48000" target_bit_rate="0" />
        </movie>
    </preset>
</preset_list>
"#;

#[test]
fn parses_encoder_presets() {
    let p = parse_presets(PRESETS).unwrap();
    assert_eq!(p.len(), 2);
    assert_eq!(p[0].name, "SRT Default: 1080p30 (4Mbps) x264 H.264");
    assert_eq!(p[0].group, "SRT");
    assert_eq!(p[0].format, "SRT");
    assert_eq!(p[0].video_codec, "x264");
    assert_eq!(p[0].video_bitrate_kbps, 4000);
    assert_eq!((p[0].width, p[0].height), (1920, 1080));
    assert_eq!(p[0].fps, "30");
    assert_eq!(p[0].audio_codec, "MPEG-4 Audio");
    assert_eq!(p[0].audio_bitrate_kbps, 192);
    assert_eq!(p[1].group, "MezzanineMOV");
    assert_eq!(p[1].format, "QuickTime");
    assert_eq!(p[1].video_codec, "ProRes");
    assert_eq!(p[1].audio_codec, "LPCM");
    assert_eq!(presets_in_group(&p, "SRT").len(), 1);
    assert_eq!(presets_in_group(&p, "nope").len(), 0);
    assert!(parse_presets("<other/>").is_err());
}
