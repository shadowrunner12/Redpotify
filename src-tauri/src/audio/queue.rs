use crate::spotify::models::SpotifyTrack;
use rand::seq::SliceRandom;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum RepeatMode {
    Off,
    All,
    One,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QueueSnapshot {
    pub tracks: Vec<SpotifyTrack>,
    pub current_index: Option<usize>,
    pub shuffle: bool,
    pub repeat: RepeatMode,
}

pub struct PlaybackQueue {
    tracks: Vec<SpotifyTrack>,
    order: Vec<usize>,
    order_pos: Option<usize>,
    shuffle: bool,
    repeat: RepeatMode,
}

impl Default for PlaybackQueue {
    fn default() -> Self {
        Self {
            tracks: Vec::new(),
            order: Vec::new(),
            order_pos: None,
            shuffle: false,
            repeat: RepeatMode::Off,
        }
    }
}

impl PlaybackQueue {
    pub fn set_queue(&mut self, tracks: Vec<SpotifyTrack>, start_index: usize) {
        self.tracks = tracks;
        self.rebuild_order(Some(start_index));
    }

    pub fn add_to_queue(&mut self, track: SpotifyTrack) {
        let idx = self.tracks.len();
        self.tracks.push(track);
        self.order.push(idx);
        if self.order_pos.is_none() {
            self.order_pos = Some(0);
        }
    }

    pub fn remove_at(&mut self, queue_idx: usize) {
        if queue_idx >= self.tracks.len() {
            return;
        }
        let current_track_id = self.current_track().map(|t| t.id.clone());
        self.tracks.remove(queue_idx);
        let new_start = current_track_id
            .and_then(|id| self.tracks.iter().position(|t| t.id == id));
        self.rebuild_order(new_start);
    }

    pub fn clear(&mut self) {
        self.tracks.clear();
        self.order.clear();
        self.order_pos = None;
    }

    pub fn current_track(&self) -> Option<&SpotifyTrack> {
        let pos = self.order_pos?;
        let idx = *self.order.get(pos)?;
        self.tracks.get(idx)
    }

    pub fn jump_to_index(&mut self, track_index: usize) -> Option<SpotifyTrack> {
        if track_index >= self.tracks.len() {
            return None;
        }
        if let Some(pos) = self.order.iter().position(|&i| i == track_index) {
            self.order_pos = Some(pos);
        }
        self.current_track().cloned()
    }

    pub fn peek_next_track(&self) -> Option<SpotifyTrack> {
        let pos = self.order_pos?;
        if self.repeat == RepeatMode::One {
            return self.current_track().cloned();
        }
        if pos + 1 < self.order.len() {
            let idx = *self.order.get(pos + 1)?;
            self.tracks.get(idx).cloned()
        } else if self.repeat == RepeatMode::All && !self.order.is_empty() {
            let idx = *self.order.first()?;
            self.tracks.get(idx).cloned()
        } else {
            None
        }
    }

    pub fn next_track(&mut self) -> Option<SpotifyTrack> {
        let pos = self.order_pos?;
        if self.repeat == RepeatMode::One {
            return self.current_track().cloned();
        }
        if pos + 1 < self.order.len() {
            self.order_pos = Some(pos + 1);
            self.current_track().cloned()
        } else if self.repeat == RepeatMode::All && !self.order.is_empty() {
            self.order_pos = Some(0);
            self.current_track().cloned()
        } else {
            None
        }
    }

    pub fn prev_track(&mut self) -> Option<SpotifyTrack> {
        let pos = self.order_pos?;
        if pos > 0 {
            self.order_pos = Some(pos - 1);
            self.current_track().cloned()
        } else if self.repeat == RepeatMode::All && !self.order.is_empty() {
            self.order_pos = Some(self.order.len() - 1);
            self.current_track().cloned()
        } else {
            self.current_track().cloned()
        }
    }

    pub fn set_shuffle(&mut self, enabled: bool) {
        if self.shuffle == enabled {
            return;
        }
        let current_idx = self.order_pos.and_then(|p| self.order.get(p).copied());
        self.shuffle = enabled;
        self.rebuild_order(current_idx);
    }

    pub fn cycle_repeat(&mut self) -> RepeatMode {
        self.repeat = match self.repeat {
            RepeatMode::Off => RepeatMode::All,
            RepeatMode::All => RepeatMode::One,
            RepeatMode::One => RepeatMode::Off,
        };
        self.repeat
    }

    pub fn snapshot(&self) -> QueueSnapshot {
        let current_index = self.order_pos.and_then(|p| self.order.get(p).copied());
        QueueSnapshot {
            tracks: self.tracks.clone(),
            current_index,
            shuffle: self.shuffle,
            repeat: self.repeat,
        }
    }

    fn rebuild_order(&mut self, keep_index: Option<usize>) {
        if self.tracks.is_empty() {
            self.order.clear();
            self.order_pos = None;
            return;
        }
        let mut indices: Vec<usize> = (0..self.tracks.len()).collect();
        if self.shuffle {
            let mut rng = rand::thread_rng();
            if let Some(cur) = keep_index.filter(|&i| i < self.tracks.len()) {
                indices.retain(|&i| i != cur);
                indices.shuffle(&mut rng);
                indices.insert(0, cur);
                self.order = indices;
                self.order_pos = Some(0);
            } else {
                indices.shuffle(&mut rng);
                self.order = indices;
                self.order_pos = Some(0);
            }
        } else {
            self.order = indices;
            self.order_pos = keep_index
                .filter(|&i| i < self.tracks.len())
                .or(Some(0));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dummy_track(id: &str) -> SpotifyTrack {
        SpotifyTrack {
            id: id.to_string(),
            name: format!("Track {id}"),
            artists: vec!["Artist".to_string()],
            album_name: "Album".to_string(),
            duration_ms: 180_000,
            cover_url: None,
            is_liked: false,
        }
    }

    #[test]
    fn queue_next_prev_and_repeat() {
        let mut q = PlaybackQueue::default();
        q.set_queue(vec![dummy_track("1"), dummy_track("2")], 0);
        assert_eq!(q.current_track().unwrap().id, "1");
        assert_eq!(q.next_track().unwrap().id, "2");
        assert!(q.next_track().is_none());
        q.cycle_repeat(); // All
        assert_eq!(q.next_track().unwrap().id, "1");
    }

    #[test]
    fn shuffle_keeps_current_track_first() {
        let mut q = PlaybackQueue::default();
        let tracks = (0..10).map(|i| dummy_track(&i.to_string())).collect();
        q.set_queue(tracks, 4);
        q.set_shuffle(true);
        assert_eq!(q.current_track().unwrap().id, "4");
    }
}
