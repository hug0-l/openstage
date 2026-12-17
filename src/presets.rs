//! Encoder preset XML loader (preset_list v7 vocabulary; cleanroom-spec/11 §6).
use crate::xml;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct EncoderPreset {
    pub name: String,
    pub group: String,
    pub uuid: String,
    pub format: String,
    pub video_codec: String,
    pub video_bitrate_kbps: u32,
    pub width: u32,
    pub height: u32,
    pub fps: String,
    pub audio_codec: String,
    pub audio_bitrate_kbps: u32,
}

const VIDEO_TRACK_TYPE: &str = "1986618479";
const AUDIO_TRACK_TYPE: &str = "1635083375";

pub fn parse_presets(src: &str) -> Result<Vec<EncoderPreset>, String> {
    let root = xml::parse(src)?;
    if root.name != "preset_list" {
        return Err("root element is not <preset_list>".into());
    }
    let mut out = Vec::new();
    for p in root.children.iter().filter(|n| n.name == "preset") {
        let mut e = EncoderPreset {
            name: p.attr("name").unwrap_or("").to_string(),
            group: p.attr("group").unwrap_or("").to_string(),
            uuid: p.attr("uuid").unwrap_or("").to_string(),
            ..Default::default()
        };
        if let Some(mv) = p.children.iter().find(|n| n.name == "movie") {
            e.format = mv.attr("format").unwrap_or("").to_string();
            for tr in mv.children.iter().filter(|n| n.name == "track") {
                match tr.attr("type") {
                    Some(VIDEO_TRACK_TYPE) => {
                        e.video_codec = tr.attr("codecname").unwrap_or("").to_string();
                        e.video_bitrate_kbps = tr.attr("target_bit_rate").and_then(|v| v.parse().ok()).unwrap_or(0);
                        e.width = tr.attr("mo_width").and_then(|v| v.parse().ok()).unwrap_or(0);
                        e.height = tr.attr("mo_height").and_then(|v| v.parse().ok()).unwrap_or(0);
                        e.fps = tr.attr("fps").unwrap_or("").to_string();
                    }
                    Some(AUDIO_TRACK_TYPE) => {
                        e.audio_codec = tr.attr("codecname").unwrap_or("").to_string();
                        e.audio_bitrate_kbps = tr.attr("target_bit_rate").and_then(|v| v.parse().ok()).unwrap_or(0);
                    }
                    _ => {}
                }
            }
        }
        out.push(e);
    }
    Ok(out)
}

pub fn presets_in_group(presets: &[EncoderPreset], group: &str) -> Vec<EncoderPreset> {
    presets.iter().filter(|p| p.group == group).cloned().collect()
}
