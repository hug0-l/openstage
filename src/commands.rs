//! Command runtime: preloads the 679-token inventory from [`crate::commands_list`]
//! into a [`CommandRegistry`] and binds the core transport / UI commands to real
//! state changes through [`crate::CommandContext`].
//!
//! Every identifier in Appendix A of `evidence/wirecast-native-strings.md` is
//! registered, so URI dispatch (`openstage://` / `wirecast://`) and the command
//! endpoint accept the whole vocabulary.  Commands without a mapped effect are
//! accepted as no-ops and still recorded as invoked by the server state.
use serde_json::{json, Value};

use crate::commands_list::COMMAND_NAMES;
use crate::{CommandContext, CommandRegistry};

/// Playback / transport state owned by the server (OpenStage-owned schema).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaybackState {
    pub playing: bool,
    pub paused: bool,
    pub loop_playlist: bool,
    pub loop_shot: bool,
    pub captions: bool,
    pub autoplay: bool,
    /// 0-based active layer index used by layer/go commands.
    pub active_layer: usize,
    /// Step counter moved by play/pause/step commands.
    pub step: i64,
    /// Replay speed selector (`normal`, `double`, `half`, `quarter`).
    pub replay_speed: String,
}

impl Default for PlaybackState {
    fn default() -> Self {
        Self {
            playing: false,
            paused: false,
            loop_playlist: false,
            loop_shot: false,
            captions: false,
            autoplay: false,
            active_layer: 0,
            step: 0,
            replay_speed: "normal".to_string(),
        }
    }
}

impl PlaybackState {
    pub fn new() -> Self { Self::default() }

    /// Toggle play/pause: playing -> paused, paused/stopped -> playing.
    pub fn toggle_play(&mut self) {
        if self.playing {
            self.playing = false;
            self.paused = true;
        } else {
            self.playing = true;
            self.paused = false;
        }
    }

    pub fn step_by(&mut self, delta: i64) {
        self.step = self.step.saturating_add(delta);
    }

    pub fn mode(&self) -> &'static str {
        if self.playing {
            "playing"
        } else if self.paused {
            "paused"
        } else {
            "stopped"
        }
    }

    pub fn to_json(&self) -> Value {
        json!({
            "mode": self.mode(),
            "playing": self.playing,
            "paused": self.paused,
            "loop": self.loop_playlist,
            "loopShot": self.loop_shot,
            "captions": self.captions,
            "autoplay": self.autoplay,
            "activeLayer": self.active_layer,
            "step": self.step,
            "replaySpeed": self.replay_speed,
        })
    }
}

/// Layer-selection commands mapped to 0-based layer indices (Title, Foreground,
/// Normal, Background, Audio).
const LAYER_COMMANDS: [(&str, usize); 10] = [
    ("cmd_go_text_layer", 0),
    ("cmd_open_text_layer", 0),
    ("cmd_go_fore_layer", 1),
    ("cmd_open_fore_layer", 1),
    ("cmd_go_normal_layer", 2),
    ("cmd_open_norm_layer", 2),
    ("cmd_go_back_layer", 3),
    ("cmd_open_back_layer", 3),
    ("cmd_go_audio_layer", 4),
    ("cmd_open_audio_layer", 4),
];

/// Step commands mapped to a step delta.
const STEP_COMMANDS: [(&str, i64); 5] = [
    ("cmd_next", 1),
    ("cmd_playlist_next", 1),
    ("cmd_next_marker", 1),
    ("cmd_playlist_previous", -1),
    ("cmd_prev_marker", -1),
];

/// Replay speed commands mapped to the selector token.
const REPLAY_SPEED_COMMANDS: [(&str, &str); 4] = [
    ("cmd_replay_speed_normal", "normal"),
    ("cmd_replay_speed_double", "double"),
    ("cmd_replay_speed_half", "half"),
    ("cmd_replay_speed_quarter", "quarter"),
];

fn toggle_autolive(ctx: &mut CommandContext<'_>) {
    if let Some(doc) = ctx.doc.as_deref_mut() {
        let next = !doc.auto_live;
        doc.set_auto_live(next);
    }
}

fn toggle_master_mute(ctx: &mut CommandContext<'_>) {
    if let Some(doc) = ctx.doc.as_deref_mut() {
        doc.audio_muted_to_speaker = !doc.audio_muted_to_speaker;
    }
}

fn active_layer(ctx: &CommandContext<'_>) -> usize {
    match ctx.doc.as_deref() {
        Some(doc) if !doc.layer_names.is_empty() => ctx.playback.active_layer.min(doc.layer_names.len() - 1),
        _ => ctx.playback.active_layer,
    }
}

/// Register all 679 evidence identifiers, then bind real handlers for the mapped
/// core commands (re-registration replaces the placeholder handler).
pub fn preload_commands(reg: &mut CommandRegistry) {
    for name in COMMAND_NAMES {
        reg.register_with(name, |_ctx| {});
    }

    // --- switch / layer state ---
    reg.register_with("cmd_switch_go", |ctx| {
        let active = ctx.playback.active_layer;
        if let Some(doc) = ctx.doc.as_deref_mut() {
            if doc.layer_names.is_empty() {
                return;
            }
            let active = active.min(doc.layer_names.len() - 1);
            let layer = if doc.preview.get(active).and_then(|p| *p).is_some() {
                active
            } else {
                doc.preview.iter().position(|p| p.is_some()).unwrap_or(active)
            };
            let _ = doc.go(layer);
        }
    });
    reg.register_with("cmd_toggle_autolive", toggle_autolive);
    reg.register_with("cmd_autolive_toggle", toggle_autolive);
    reg.register_with("cmd_toggle_flipflop", |ctx| {
        let layer = active_layer(ctx);
        if let Some(doc) = ctx.doc.as_deref_mut() {
            let _ = doc.swap_live_preview(layer);
        }
    });
    for (name, layer) in LAYER_COMMANDS {
        reg.register_with(name, move |ctx| {
            ctx.playback.active_layer = layer;
        });
    }

    // --- transport / playback ---
    reg.register_with("cmd_play_all", |ctx| {
        ctx.playback.playing = true;
        ctx.playback.paused = false;
    });
    reg.register_with("cmd_pause_all", |ctx| {
        ctx.playback.playing = false;
        ctx.playback.paused = true;
    });
    reg.register_with("cmd_playpause_toggle", |ctx| ctx.playback.toggle_play());
    reg.register_with("cmd_preview_media_toggle_play", |ctx| ctx.playback.toggle_play());
    for (name, delta) in STEP_COMMANDS {
        reg.register_with(name, move |ctx| ctx.playback.step_by(delta));
    }
    reg.register_with("cmd_playback_toggle_autoplay", |ctx| {
        ctx.playback.autoplay = !ctx.playback.autoplay;
    });
    reg.register_with("cmd_playlist_loop", |ctx| {
        ctx.playback.loop_playlist = !ctx.playback.loop_playlist;
    });
    reg.register_with("cmd_when_finished_grp_loop", |ctx| {
        ctx.playback.loop_playlist = !ctx.playback.loop_playlist;
    });
    reg.register_with("cmd_playlist_loop_shot_", |ctx| {
        ctx.playback.loop_shot = !ctx.playback.loop_shot;
    });
    reg.register_with("cmd_live_captions_help", |ctx| {
        ctx.playback.captions = !ctx.playback.captions;
    });
    for (name, speed) in REPLAY_SPEED_COMMANDS {
        reg.register_with(name, move |ctx| {
            ctx.playback.replay_speed = speed.to_string();
        });
    }

    // --- audio / output toggles ---
    reg.register_with("cmd_toggle_master_mute", toggle_master_mute);
    reg.register_with("cmd_audio_mute", toggle_master_mute);
    reg.register_with("cmd_toggle_master_audio", toggle_master_mute);
    reg.register_with("cmd_broadcast_toggle", |ctx| {
        if ctx.outputs.broadcast {
            ctx.outputs.stop_broadcast();
        } else if let Some(dest) = ctx.outputs.destinations.first().cloned() {
            let _ = ctx.outputs.start_broadcast(&dest);
        }
    });
    reg.register_with("cmd_save_to_disk_toggle", |ctx| {
        let now = ctx.now_ms;
        ctx.outputs.toggle_record(now);
    });
    reg.register_with("cmd_replay_and_iso_toggle", |ctx| {
        ctx.outputs.toggle_iso();
    });
    reg.register_with("cmd_replay_and_iso_toggle_", |ctx| {
        ctx.outputs.toggle_iso();
    });
}

/// A fresh registry with the full 679-command inventory preloaded.
pub fn preloaded_registry() -> CommandRegistry {
    let mut reg = CommandRegistry::new();
    preload_commands(&mut reg);
    reg
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::automation::App;
    use crate::commands_list::COMMAND_COUNT;
    use crate::document::Document;
    use crate::outputs::OutputState;
    use crate::CommandContext;

    fn ctx_for<'a>(
        doc: &'a mut Document,
        playback: &'a mut PlaybackState,
        outputs: &'a mut OutputState,
    ) -> CommandContext<'a> {
        CommandContext { doc: Some(doc), playback, outputs, now_ms: 10 }
    }

    #[test]
    fn preloads_all_evidence_identifiers_once() {
        let reg = preloaded_registry();
        assert_eq!(COMMAND_COUNT, 679);
        assert_eq!(reg.len(), 679);
        let names = reg.names();
        assert_eq!(names.len(), 679);
        assert!(names.contains(&"cmd_switch_go".to_string()));
        assert!(names.contains(&"cmd_main_go_".to_string()));
        // no duplicates
        let mut sorted = names.clone();
        sorted.dedup();
        assert_eq!(sorted.len(), 679);
    }

    #[test]
    fn core_commands_mutate_state() {
        let mut reg = preloaded_registry();
        let mut app = App::new();
        app.open_document("show", Document::new());
        let doc = &mut app.documents[0];
        let mut playback = PlaybackState::new();
        let mut outputs = OutputState::new();
        outputs.add_destination("rtmp://example/live");

        let mut c = ctx_for(doc, &mut playback, &mut outputs);
        assert!(reg.trigger_with("cmd_toggle_autolive", &mut c));
        assert!(c.doc.as_deref().unwrap().auto_live);

        // preview a shot on Normal (layer 2) via AutoLive off selection
        if let Some(doc) = c.doc.as_deref_mut() {
            doc.set_auto_live(false);
            doc.preview[2] = None;
            doc.shots.clear();
        }
        // go without preview keeps live empty; cmd_switch_go must still succeed
        assert!(reg.trigger_with("cmd_switch_go", &mut c));
        assert!(reg.trigger_with("cmd_play_all", &mut c));
        assert!(c.playback.playing);
        assert!(reg.trigger_with("cmd_playpause_toggle", &mut c));
        assert!(c.playback.paused);
        assert!(reg.trigger_with("cmd_pause_all", &mut c));
        assert!(reg.trigger_with("cmd_playlist_next", &mut c));
        assert_eq!(c.playback.step, 1);
        assert!(reg.trigger_with("cmd_playlist_previous", &mut c));
        assert_eq!(c.playback.step, 0);
        assert!(reg.trigger_with("cmd_playlist_loop", &mut c));
        assert!(c.playback.loop_playlist);
        assert!(reg.trigger_with("cmd_playlist_loop_shot_", &mut c));
        assert!(c.playback.loop_shot);
        assert!(reg.trigger_with("cmd_live_captions_help", &mut c));
        assert!(c.playback.captions);
        assert!(reg.trigger_with("cmd_go_normal_layer", &mut c));
        assert_eq!(c.playback.active_layer, 2);
        assert!(reg.trigger_with("cmd_toggle_master_mute", &mut c));
        assert!(c.doc.as_deref().unwrap().audio_muted_to_speaker);
        assert!(reg.trigger_with("cmd_broadcast_toggle", &mut c));
        assert!(c.outputs.broadcast);
    }
}
