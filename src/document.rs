//! OpenStage document model: `.wcst` v4 subset with round-trip preservation and
//! the layer/preview/live switching state machine (AutoLive / Go semantics).
use crate::transition_bank::TransitionBank;
use crate::xml::{self, Node};

pub const DEFAULT_LAYERS: [&str; 5] = ["Title", "Foreground", "Normal", "Background", "Audio"];
pub const TRANSITION_SPEEDS: [&str; 5] = ["slowest", "slow", "normal", "fast", "fastest"];

#[derive(Clone, Debug, PartialEq)]
pub struct Asset {
    pub name: String,
    pub unique_id: String,
    pub kind: String,        // shot | file | veil
    pub media_type: String,  // numeric string
    pub url: Option<String>,
    pub created_for_layer: Option<u32>,
    pub attrs: Vec<(String, String)>, // full attribute list for lossless round-trip
}

#[derive(Clone, Debug, PartialEq)]
pub struct Shot {
    pub unique_id: String,
    pub name: String,
    pub kind: String, // asset type (shot/veil)
    pub layer: Option<u32>, // 1-based created_for_layer
    pub node: Node,
}

#[derive(Clone, Debug)]
pub struct Document {
    pub root_attrs: Vec<(String, String)>,
    pub assets: Vec<Asset>,
    pub shots: Vec<Shot>,
    pub others: Vec<Node>, // preserved unknown top-level children
    // runtime switching state
    pub layer_names: Vec<String>,
    pub preview: Vec<Option<usize>>,
    pub live: Vec<Option<usize>>,
    pub auto_live: bool,
    pub transition_speed: String,
    pub active_transition_index: u8, // 1 or 2
    pub visible: [bool; 5],
    pub audio_muted_to_speaker: bool,
    pub title: String,
    /// Transition bank stored as `.wcst` document members
    /// `transition_0..2_unique_id` and `transition_selected` (default slot 1).
    pub transition_bank: TransitionBank,
}

fn attr<'a>(n: &'a Node, k: &str) -> &'a str { n.attr(k).unwrap_or("") }

impl Document {
    pub fn new() -> Self {
        Self {
            root_attrs: vec![("version".into(), "4".into())],
            assets: Vec::new(),
            shots: Vec::new(),
            others: Vec::new(),
            layer_names: DEFAULT_LAYERS.iter().map(|s| s.to_string()).collect(),
            preview: vec![None; 5],
            live: vec![None; 5],
            auto_live: false,
            transition_speed: "normal".into(),
            active_transition_index: 1,
            visible: [true; 5],
            audio_muted_to_speaker: false,
            title: String::new(),
            transition_bank: TransitionBank::default(),
        }
    }

    pub fn from_wcst_str(src: &str) -> Result<Self, String> {
        let root = xml::parse(src)?;
        if root.name != "document" { return Err("root element is not <document>".into()); }
        let mut d = Document::new();
        d.transition_bank = TransitionBank::from_root_attrs(&root.attrs);
        // Transition-bank attributes live in `transition_bank` and are merged
        // back by `to_wcst_string`, so the preserved attribute set excludes them.
        d.root_attrs = root
            .attrs
            .iter()
            .filter(|(k, _)| !crate::transition_bank::is_document_field(k))
            .cloned()
            .collect();
        for ch in &root.children {
            match ch.name.as_str() {
                "assets" => {
                    for a in &ch.children {
                        if a.name != "asset" { d.others.push(a.clone()); continue; }
                        let created = attr(a, "created_for_layer").parse::<u32>().ok();
                        d.assets.push(Asset {
                            name: attr(a, "name").to_string(),
                            unique_id: attr(a, "unique_id").to_string(),
                            kind: attr(a, "type").to_string(),
                            media_type: attr(a, "media-type").to_string(),
                            url: a.attr("url").map(|s| s.to_string()),
                            created_for_layer: created,
                            attrs: a.attrs.clone(),
                        });
                    }
                }
                "shots" => {
                    for s in &ch.children {
                        if s.name != "shot" { d.others.push(s.clone()); continue; }
                        let uid = attr(s, "unique_id").to_string();
                        let asset = d.assets.iter().find(|a| a.unique_id == uid);
                        d.shots.push(Shot {
                            unique_id: uid.clone(),
                            name: asset.map(|a| a.name.clone()).unwrap_or_default(),
                            kind: asset.map(|a| a.kind.clone()).unwrap_or_default(),
                            layer: asset.and_then(|a| a.created_for_layer),
                            node: s.clone(),
                        });
                    }
                }
                _ => d.others.push(ch.clone()),
            }
        }
        Ok(d)
    }

    pub fn to_wcst_string(&self) -> String {
        // Transition-bank document members are merged into the `<document>`
        // attributes on write; `root_attrs` itself stays the parsed set.
        let mut root = Node {
            name: "document".into(),
            attrs: self.transition_bank.merge_root_attrs(&self.root_attrs),
            children: Vec::new(),
            text: String::new(),
        };
        let asset_nodes: Vec<Node> = self.assets.iter().map(|a| Node { name: "asset".into(), attrs: a.attrs.clone(), children: Vec::new(), text: String::new() }).collect();
        root.children.push(Node { name: "assets".into(), attrs: Vec::new(), children: asset_nodes, text: String::new() });
        let shot_nodes: Vec<Node> = self.shots.iter().map(|s| s.node.clone()).collect();
        root.children.push(Node { name: "shots".into(), attrs: Vec::new(), children: shot_nodes, text: String::new() });
        for o in &self.others { root.children.push(o.clone()); }
        // keep root children order: assets, shots, others (matches observed sample)
        xml::to_string(&root)
    }

    /// Shot indices created on a 1-based `.wcst` layer.
    pub fn shots_on_layer(&self, layer_1_based: u32) -> Vec<usize> {
        (0..self.shots.len()).filter(|&i| self.shots[i].layer == Some(layer_1_based)).collect()
    }

    pub fn shot_by_unique_id(&self, uid: &str) -> Option<usize> {
        self.shots.iter().position(|s| s.unique_id == uid)
    }

    /// Asset referenced by a shot (`shot.unique_id == asset.unique_id`).
    pub fn asset_for_shot(&self, shot_index: usize) -> Option<&Asset> {
        let shot = self.shots.get(shot_index)?;
        self.assets.iter().find(|a| a.unique_id == shot.unique_id)
    }

    /// Local media file path attached to a 1-based shot ID, when the shot's
    /// asset carries a non-empty `url` attribute (as written by
    /// `add_shot_with_media` / `.wcst` assets). `None` for unknown shots or
    /// asset-less shots — callers show a generated slate instead.
    pub fn shot_media_path(&self, shot_id_1based: u32) -> Option<String> {
        if shot_id_1based == 0 { return None; }
        let idx = (shot_id_1based - 1) as usize;
        if idx >= self.shots.len() { return None; }
        let asset = self.asset_for_shot(idx)?;
        let url = asset
            .url
            .as_deref()
            .or_else(|| asset.attrs.iter().find(|(k, _)| k == "url").map(|(_, v)| v.as_str()))?;
        let trimmed = url.trim();
        if trimmed.is_empty() { None } else { Some(trimmed.to_string()) }
    }

    /// `AddShotWithMedia`: create a shot/asset pair on a layer. Returns shot index.
    pub fn add_shot_with_media(&mut self, layer_1_based: u32, filepath: &str) -> usize {
        let name = filepath.rsplit(['/', '\\']).next().unwrap_or(filepath).to_string();
        let uid = format!("doc::{}", name);
        let asset = Asset {
            name: name.clone(), unique_id: uid.clone(), kind: "shot".into(), media_type: "1".into(),
            url: Some(filepath.into()), created_for_layer: Some(layer_1_based),
            attrs: vec![
                ("name".into(), name.clone()), ("unique_id".into(), uid.clone()), ("type".into(), "shot".into()),
                ("media-type".into(), "1".into()), ("url".into(), filepath.into()),
                ("created_for_layer".into(), layer_1_based.to_string()),
            ],
        };
        self.assets.push(asset);
        let node = Node { name: "shot".into(), attrs: vec![("unique_id".into(), uid.clone()), ("event_type".into(), "2".into())], children: Vec::new(), text: String::new() };
        self.shots.push(Shot { unique_id: uid, name, kind: "shot".into(), layer: Some(layer_1_based), node });
        self.shots.len() - 1
    }

    pub fn remove_shot(&mut self, idx: usize) {
        if idx >= self.shots.len() { return; }
        let uid = self.shots[idx].unique_id.clone();
        self.shots.remove(idx);
        // fix runtime references
        for v in [&mut self.preview, &mut self.live] {
            for slot in v.iter_mut() {
                *slot = match *slot {
                    Some(x) if x == idx => None,
                    Some(x) if x > idx => Some(x - 1),
                    other => other,
                };
            }
        }
        let _ = uid;
    }

    /// Set the active shot on a layer (0-based layer, shot index). Mirrors `ActiveShotID`:
    /// with AutoLive off it only updates the preview/selection; with AutoLive on it goes live.
    pub fn set_active_shot(&mut self, layer: usize, shot: Option<usize>) -> Result<(), String> {
        if layer >= self.layer_names.len() { return Err("layer index out of range".into()); }
        if let Some(s) = shot {
            if s >= self.shots.len() { return Err("shot id out of range".into()); }
        }
        self.preview[layer] = shot;
        if self.auto_live { self.live[layer] = shot; }
        Ok(())
    }

    /// `Go()`: bring this layer's preview (or current live if no preview) live.
    pub fn go(&mut self, layer: usize) -> Result<(), String> {
        if layer >= self.layer_names.len() { return Err("layer index out of range".into()); }
        self.live[layer] = self.preview[layer];
        Ok(())
    }

    pub fn active_shot_id(&self, layer: usize) -> Option<usize> { self.preview.get(layer).copied().flatten() }
    pub fn live_shot_id(&self, layer: usize) -> Option<usize> { self.live.get(layer).copied().flatten() }
    pub fn preview_shot_id(&self, layer: usize) -> Option<usize> { self.preview.get(layer).copied().flatten() }

    pub fn set_auto_live(&mut self, on: bool) {
        self.auto_live = on;
        if on { self.live = self.preview.clone(); }
    }

    pub fn set_transition_speed(&mut self, s: &str) -> Result<(), String> {
        if TRANSITION_SPEEDS.contains(&s) { self.transition_speed = s.to_string(); Ok(()) } else { Err("bad transition speed".into()) }
    }

    pub fn set_active_transition_index(&mut self, idx: u8) -> Result<(), String> {
        if idx == 1 || idx == 2 { self.active_transition_index = idx; Ok(()) } else { Err("must be 1 or 2".into()) }
    }

    pub fn swap_live_preview(&mut self, layer: usize) -> Result<(), String> {
        if layer >= self.layer_names.len() { return Err("layer index out of range".into()); }
        std::mem::swap(&mut self.live[layer], &mut self.preview[layer]);
        Ok(())
    }
}

impl Default for Document { fn default() -> Self { Self::new() } }
