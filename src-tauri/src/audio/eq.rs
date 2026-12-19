use rodio::source::SeekError;
use rodio::Source;
use serde::{Deserialize, Serialize};
use std::f32::consts::PI;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::Arc;
use std::time::Duration;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct EqSettings {
    pub enabled: bool,
    pub bass_db: f32,
    pub mid_db: f32,
    pub treble_db: f32,
}

impl Default for EqSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            bass_db: 0.0,
            mid_db: 0.0,
            treble_db: 0.0,
        }
    }
}

/// Lock-free atomic EQ parameters shared with the audio thread (stored as dB * 10).
#[derive(Debug, Default)]
pub struct SharedEqState {
    enabled: AtomicI32,
    bass_db_x10: AtomicI32,
    mid_db_x10: AtomicI32,
    treble_db_x10: AtomicI32,
}

impl SharedEqState {
    pub fn update(&self, cfg: &EqSettings) {
        self.enabled
            .store(if cfg.enabled { 1 } else { 0 }, Ordering::Relaxed);
        self.bass_db_x10.store(
            (cfg.bass_db.clamp(-12.0, 12.0) * 10.0) as i32,
            Ordering::Relaxed,
        );
        self.mid_db_x10.store(
            (cfg.mid_db.clamp(-12.0, 12.0) * 10.0) as i32,
            Ordering::Relaxed,
        );
        self.treble_db_x10.store(
            (cfg.treble_db.clamp(-12.0, 12.0) * 10.0) as i32,
            Ordering::Relaxed,
        );
    }

    pub fn snapshot(&self) -> EqSettings {
        EqSettings {
            enabled: self.enabled.load(Ordering::Relaxed) != 0,
            bass_db: self.bass_db_x10.load(Ordering::Relaxed) as f32 / 10.0,
            mid_db: self.mid_db_x10.load(Ordering::Relaxed) as f32 / 10.0,
            treble_db: self.treble_db_x10.load(Ordering::Relaxed) as f32 / 10.0,
        }
    }
}

/// Simple lightweight 1st-order crossover 3-band EQ (very low CPU for old laptops).
/// Maintains independent filter state per audio channel so stereo L/R samples never crosstalk.
pub struct EqSource<S> {
    inner: S,
    eq: Arc<SharedEqState>,
    channels: usize,
    channel_idx: usize,
    low_lp: Vec<f32>,
    high_lp: Vec<f32>,
    alpha_low: f32,
    alpha_high: f32,
}

impl<S> EqSource<S>
where
    S: Source<Item = f32>,
{
    pub fn new(inner: S, eq: Arc<SharedEqState>) -> Self {
        let sr = inner.sample_rate().max(8000) as f32;
        let channels = (inner.channels().max(1) as usize).min(8);
        let alpha_low = 1.0 - (-2.0 * PI * 250.0 / sr).exp();
        let alpha_high = 1.0 - (-2.0 * PI * 4000.0 / sr).exp();
        Self {
            inner,
            eq,
            channels,
            channel_idx: 0,
            low_lp: vec![0.0; channels],
            high_lp: vec![0.0; channels],
            alpha_low,
            alpha_high,
        }
    }
}

fn db_to_gain(db: f32) -> f32 {
    10.0_f32.powf(db / 20.0)
}

impl<S> Iterator for EqSource<S>
where
    S: Source<Item = f32>,
{
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        let sample = self.inner.next()?;
        let ch = self.channel_idx;
        self.channel_idx = (self.channel_idx + 1) % self.channels;

        if self.eq.enabled.load(Ordering::Relaxed) == 0 {
            return Some(sample);
        }

        let low_state = &mut self.low_lp[ch];
        let high_state = &mut self.high_lp[ch];
        *low_state += self.alpha_low * (sample - *low_state);
        *high_state += self.alpha_high * (sample - *high_state);

        let low = *low_state;
        let mid = *high_state - *low_state;
        let high = sample - *high_state;

        let g_low = db_to_gain(self.eq.bass_db_x10.load(Ordering::Relaxed) as f32 / 10.0);
        let g_mid = db_to_gain(self.eq.mid_db_x10.load(Ordering::Relaxed) as f32 / 10.0);
        let g_high = db_to_gain(self.eq.treble_db_x10.load(Ordering::Relaxed) as f32 / 10.0);

        Some((low * g_low + mid * g_mid + high * g_high).clamp(-1.0, 1.0))
    }
}

impl<S> Source for EqSource<S>
where
    S: Source<Item = f32>,
{
    fn current_frame_len(&self) -> Option<usize> {
        self.inner.current_frame_len()
    }

    fn channels(&self) -> u16 {
        self.inner.channels()
    }

    fn sample_rate(&self) -> u32 {
        self.inner.sample_rate()
    }

    fn total_duration(&self) -> Option<Duration> {
        self.inner.total_duration()
    }

    fn try_seek(&mut self, pos: Duration) -> Result<(), SeekError> {
        self.channel_idx = 0;
        self.low_lp.fill(0.0);
        self.high_lp.fill(0.0);
        self.inner.try_seek(pos)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_eq_clamps_and_roundtrips() {
        let shared = SharedEqState::default();
        shared.update(&EqSettings {
            enabled: true,
            bass_db: 18.0,
            mid_db: -3.5,
            treble_db: 4.0,
        });
        let snap = shared.snapshot();
        assert!(snap.enabled);
        assert_eq!(snap.bass_db, 12.0);
        assert_eq!(snap.mid_db, -3.5);
        assert_eq!(snap.treble_db, 4.0);
    }
}
