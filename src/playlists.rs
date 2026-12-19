//! Playlist model for the Web GUI / HTTP API (OpenStage-owned schema).
//!
//! A playlist is an ordered list of 1-based shot IDs belonging to the loaded
//! document (`stats.json` `shots[].id`). `ServerState` starts with two empty
//! playlists (`Playlist 1`, `Playlist 2`); shot ids are validated against the
//! open document by the action handlers before they are stored here.
use serde_json::{json, Value};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Playlist {
    pub name: String,
    /// 1-based shot IDs in playlist order (duplicates allowed).
    pub shot_ids: Vec<u32>,
}

impl Playlist {
    pub fn new(name: &str) -> Self {
        Self { name: name.to_string(), shot_ids: Vec::new() }
    }

    /// True when `shot` is present at least once.
    pub fn contains(&self, shot: u32) -> bool {
        self.shot_ids.contains(&shot)
    }

    /// Append a shot id; duplicates are kept (a playlist is a running order).
    pub fn add(&mut self, shot: u32) {
        self.shot_ids.push(shot);
    }

    /// Remove the first occurrence of `shot`; false when it was not present.
    pub fn remove(&mut self, shot: u32) -> bool {
        if let Some(pos) = self.shot_ids.iter().position(|&id| id == shot) {
            self.shot_ids.remove(pos);
            true
        } else {
            false
        }
    }

    pub fn clear(&mut self) {
        self.shot_ids.clear();
    }

    /// Drop ids that do not refer to a shot of a document with `shot_count` shots.
    pub fn retain_valid(&mut self, shot_count: usize) {
        self.shot_ids.retain(|&id| id >= 1 && (id as usize) <= shot_count);
    }

    /// JSON form used inside `stats.json` and action responses. `index` is 1-based.
    pub fn to_json(&self, index_1_based: usize) -> Value {
        json!({
            "index": index_1_based,
            "name": self.name,
            "shotIds": self.shot_ids,
            "count": self.shot_ids.len(),
        })
    }
}

/// Default playlists created with every fresh server / opened document.
pub fn default_playlists() -> Vec<Playlist> {
    vec![Playlist::new("Playlist 1"), Playlist::new("Playlist 2")]
}

/// JSON array for a playlist slice.
pub fn playlists_json(playlists: &[Playlist]) -> Value {
    Value::Array(playlists.iter().enumerate().map(|(i, p)| p.to_json(i + 1)).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_and_mutations() {
        let mut ps = default_playlists();
        assert_eq!(ps.len(), 2);
        assert_eq!(ps[0].name, "Playlist 1");
        assert_eq!(ps[1].name, "Playlist 2");
        assert!(ps[0].shot_ids.is_empty());

        ps[0].add(2);
        ps[0].add(4);
        ps[0].add(2);
        assert_eq!(ps[0].shot_ids, vec![2, 4, 2]);
        assert!(ps[0].contains(4));
        assert_eq!(ps[0].to_json(1)["count"], 3);
        assert_eq!(ps[0].to_json(1)["shotIds"], json!([2, 4, 2]));

        // remove deletes the first occurrence only
        assert!(ps[0].remove(2));
        assert_eq!(ps[0].shot_ids, vec![4, 2]);
        assert!(!ps[0].remove(9));

        ps[0].retain_valid(3);
        assert_eq!(ps[0].shot_ids, vec![2]);
        ps[0].clear();
        assert!(ps[0].shot_ids.is_empty());

        let v = playlists_json(&ps);
        assert_eq!(v[1]["name"], "Playlist 2");
        assert_eq!(v[1]["index"], 2);
    }
}
