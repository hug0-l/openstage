//! Automation API object-model semantics (cleanroom-spec/10 §5): Document/Layer/Shot
//! lookups, compare_method rules, 0-on-error shot IDs, Go/AutoLive/Visible, snapshot hooks.
use crate::document::{Document, TRANSITION_SPEEDS};

/// compare_method enum: 0 exact, 1 contains, 2 case-insensitive exact, 3 case-insensitive contains.
pub fn name_matches(candidate: &str, needle: &str, compare_method: i32) -> bool {
    match compare_method {
        0 => candidate == needle,
        1 => candidate.contains(needle),
        2 => candidate.to_lowercase() == needle.to_lowercase(),
        3 => candidate.to_lowercase().contains(&needle.to_lowercase()),
        _ => false,
    }
}

/// Shot IDs are 1-based externally; 0 means "not found".
pub fn id_of(index: usize) -> u32 { (index + 1) as u32 }
pub fn index_of(id: u32) -> Option<usize> { if id == 0 { None } else { Some((id - 1) as usize) } }

pub struct App {
    pub documents: Vec<Document>,
    /// Output/session state served by `/api/v1/state/outputs` (broadcast, record, ISO, snapshots).
    pub outputs: crate::outputs::OutputState,
}

impl Default for App { fn default() -> Self { Self::new() } }

impl App {
    pub fn new() -> Self {
        Self { documents: Vec::new(), outputs: crate::outputs::OutputState::new() }
    }

    pub fn open_document(&mut self, title: &str, doc: Document) -> usize {
        let mut doc = doc;
        doc.title = title.to_string();
        self.documents.push(doc);
        self.documents.len() - 1
    }

    /// `DocumentByIndex(index)` — 1-based, None if out of range.
    pub fn document_by_index(&mut self, index: i32) -> Option<&mut Document> {
        if index < 1 { return None; }
        self.documents.get_mut(index as usize - 1)
    }

    /// `DocumentByName(name, compare_method)` — compares the document title.
    pub fn document_by_name(&mut self, name: &str, compare_method: i32) -> Option<&mut Document> {
        self.documents.iter_mut().find(|d| name_matches(&d.title, name, compare_method))
    }

    pub fn document_by_name_ref(&self, name: &str, compare_method: i32) -> Option<&Document> {
        self.documents.iter().find(|d| name_matches(&d.title, name, compare_method))
    }
}

impl Document {
    /// `LayerByName(name)` — case-insensitive layer name lookup (0-based layer index).
    pub fn layer_by_name(&self, name: &str) -> Option<usize> {
        self.layer_names.iter().position(|l| l.eq_ignore_ascii_case(name))
    }

    /// `LayerByIndex(index)` — 0-based; None when out of range.
    pub fn layer_by_index(&self, index: i32) -> Option<usize> {
        if index < 0 || index as usize >= self.layer_names.len() { None } else { Some(index as usize) }
    }

    /// `ShotIDByName(name, compare_method)` — whole document; 0 if none matches.
    pub fn shot_id_by_name(&self, name: &str, compare_method: i32) -> u32 {
        self.shots.iter().position(|s| name_matches(&s.name, name, compare_method)).map(id_of).unwrap_or(0)
    }

    /// `DocLayer.ShotIDByName` — restricted to shots created on a 1-based layer.
    pub fn layer_shot_id_by_name(&self, layer_0: usize, name: &str, compare_method: i32) -> u32 {
        let layer_1 = (layer_0 + 1) as u32;
        self.shots.iter().position(|s| s.layer == Some(layer_1) && name_matches(&s.name, name, compare_method)).map(id_of).unwrap_or(0)
    }

    /// `DocLayer.ShotIDByIndex(index)` — 0 if out of range; indices are over the layer's shots.
    pub fn layer_shot_id_by_index(&self, layer_0: usize, index: usize) -> u32 {
        self.shots_on_layer((layer_0 + 1) as u32).get(index).map(|&i| id_of(i)).unwrap_or(0)
    }

    pub fn layer_shot_count(&self, layer_0: usize) -> usize {
        self.shots_on_layer((layer_0 + 1) as u32).len()
    }

    /// `ShotByShotID(shot_id)` -> shot index.
    pub fn shot_index_by_id(&self, shot_id: u32) -> Option<usize> {
        let idx = index_of(shot_id)?;
        if idx < self.shots.len() { Some(idx) } else { None }
    }

    /// `DocLayer.RemoveShotByID(shot_id)`; false when the id was invalid.
    pub fn remove_shot_id(&mut self, shot_id: u32) -> bool {
        match self.shot_index_by_id(shot_id) { Some(i) => { self.remove_shot(i); true } None => false }
    }

    /// `Shot.Live()` / `Shot.Preview()` for a shot id.
    pub fn shot_is_live(&self, shot_id: u32) -> bool {
        index_of(shot_id).map(|i| self.live.iter().any(|l| *l == Some(i))).unwrap_or(false)
    }
    pub fn shot_is_preview(&self, shot_id: u32) -> bool {
        index_of(shot_id).map(|i| self.preview.iter().any(|l| *l == Some(i))).unwrap_or(false)
    }

    /// `AutoLive` property: 0/1. Turning it on pushes preview selection live.
    pub fn set_auto_live_flag(&mut self, on: bool) { self.set_auto_live(on); }
    pub fn auto_live_flag(&self) -> i32 { if self.auto_live { 1 } else { 0 } }

    /// `TransitionSpeed` property helpers (string in / bool out).
    pub fn set_transition_speed_str(&mut self, s: &str) -> bool { self.set_transition_speed(s).is_ok() }
    pub fn transition_speed_value(&self) -> &str { &self.transition_speed }

    /// `AudioMutedToSpeaker` 0/1 property.
    pub fn set_audio_muted_to_speaker(&mut self, muted: bool) { self.audio_muted_to_speaker = muted; }
    pub fn audio_muted_to_speaker_flag(&self) -> i32 { if self.audio_muted_to_speaker { 1 } else { 0 } }

    /// `DocLayer.Visible` 0/1 property.
    pub fn set_layer_visible(&mut self, layer_0: usize, visible: bool) -> bool {
        if layer_0 < self.visible.len() { self.visible[layer_0] = visible; true } else { false }
    }
    pub fn layer_visible_flag(&self, layer_0: usize) -> i32 { if self.visible.get(layer_0).copied().unwrap_or(true) { 1 } else { 0 } }
}

pub fn valid_transition_speed(s: &str) -> bool { TRANSITION_SPEEDS.contains(&s) }
