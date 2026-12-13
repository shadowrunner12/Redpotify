use crate::audio::eq::{EqSettings, EqSource, SharedEqState};
use crate::error::{AppError, AppResult};
use rodio::{Decoder, OutputStream, Sink, Source};
use serde::Serialize;
use std::fs::File;
use std::io::BufReader;
use std::path::PathBuf;
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

#[derive(Debug, Clone, Serialize)]
pub struct PlaybackState {
    pub is_playing: bool,
    pub is_loading: bool,
    pub position_ms: u64,
    pub duration_ms: u64,
    pub volume: f32,
    pub finished: bool,
    pub source_label: Option<String>,
}

enum PlayerCmd {
    LoadFile {
        path: PathBuf,
        duration_ms: u64,
        source_label: String,
    },
    Play,
    Pause,
    Stop,
    SetVolume(f32),
    Seek(Duration),
}

pub struct AudioPlayer {
    tx: Sender<PlayerCmd>,
    state: Arc<Mutex<PlaybackState>>,
    eq: Arc<SharedEqState>,
}

impl AudioPlayer {
    pub fn new() -> Self {
        let (tx, rx) = mpsc::channel::<PlayerCmd>();
        let state = Arc::new(Mutex::new(PlaybackState {
            is_playing: false,
            is_loading: false,
            position_ms: 0,
            duration_ms: 0,
            volume: 0.8,
            finished: false,
            source_label: None,
        }));
        let eq = Arc::new(SharedEqState::default());

        let state_bg = Arc::clone(&state);
        let eq_bg = Arc::clone(&eq);

        thread::spawn(move || {
            let output = OutputStream::try_default().ok();
            let mut sink: Option<Sink> = output
                .as_ref()
                .and_then(|(_, handle)| Sink::try_new(handle).ok());

            loop {
                while let Ok(cmd) = rx.try_recv() {
                    match cmd {
                        PlayerCmd::LoadFile {
                            path,
                            duration_ms,
                            source_label,
                        } => {
                            if let Some((_, handle)) = output.as_ref() {
                                if let Some(old) = sink.take() {
                                    old.stop();
                                }
                                if let Ok(file) = File::open(&path) {
                                    if let Ok(decoder) = Decoder::new(BufReader::new(file)) {
                                        let detected_ms = decoder
                                            .total_duration()
                                            .map(|d| d.as_millis() as u64)
                                            .unwrap_or(duration_ms);
                                        if let Ok(new_sink) = Sink::try_new(handle) {
                                            let vol = state_bg
                                                .lock()
                                                .map(|s| s.volume)
                                                .unwrap_or(0.8);
                                            new_sink.set_volume(vol);
                                            let eq_source = EqSource::new(
                                                decoder.convert_samples::<f32>(),
                                                Arc::clone(&eq_bg),
                                            );
                                            new_sink.append(eq_source);
                                            new_sink.play();
                                            sink = Some(new_sink);

                                            if let Ok(mut st) = state_bg.lock() {
                                                st.is_playing = true;
                                                st.is_loading = false;
                                                st.position_ms = 0;
                                                st.duration_ms = detected_ms.max(duration_ms);
                                                st.finished = false;
                                                st.source_label = Some(source_label);
                                            }
                                            continue;
                                        }
                                    }
                                }
                            }
                            if let Ok(mut st) = state_bg.lock() {
                                st.is_playing = false;
                                st.is_loading = false;
                                st.finished = false;
                            }
                        }
                        PlayerCmd::Play => {
                            if let Some(s) = sink.as_ref() {
                                s.play();
                                if let Ok(mut st) = state_bg.lock() {
                                    st.is_playing = true;
                                }
                            }
                        }
                        PlayerCmd::Pause => {
                            if let Some(s) = sink.as_ref() {
                                s.pause();
                                if let Ok(mut st) = state_bg.lock() {
                                    st.is_playing = false;
                                }
                            }
                        }
                        PlayerCmd::Stop => {
                            if let Some(s) = sink.as_ref() {
                                s.stop();
                            }
                            if let Ok(mut st) = state_bg.lock() {
                                st.is_playing = false;
                                st.position_ms = 0;
                                st.finished = false;
                            }
                        }
                        PlayerCmd::SetVolume(v) => {
                            let clamped = v.clamp(0.0, 1.5);
                            if let Some(s) = sink.as_ref() {
                                s.set_volume(clamped);
                            }
                            if let Ok(mut st) = state_bg.lock() {
                                st.volume = clamped;
                            }
                        }
                        PlayerCmd::Seek(pos) => {
                            if let Some(s) = sink.as_ref() {
                                let _ = s.try_seek(pos);
                                if let Ok(mut st) = state_bg.lock() {
                                    st.position_ms = pos.as_millis() as u64;
                                }
                            }
                        }
                    }
                }

                // Refresh live playback position
                if let Some(s) = sink.as_ref() {
                    if let Ok(mut st) = state_bg.lock() {
                        if !s.empty() {
                            st.position_ms = s.get_pos().as_millis() as u64;
                            st.is_playing = !s.is_paused();
                        } else if st.is_playing {
                            st.is_playing = false;
                            st.finished = true;
                        }
                    }
                }

                thread::sleep(Duration::from_millis(120));
            }
        });

        Self { tx, state, eq }
    }

    pub fn set_loading(&self, loading: bool) {
        if let Ok(mut st) = self.state.lock() {
            st.is_loading = loading;
            if loading {
                st.finished = false;
            }
        }
    }

    pub fn load_file(&self, path: PathBuf, duration_ms: u64, source_label: String) -> AppResult<()> {
        self.tx
            .send(PlayerCmd::LoadFile {
                path,
                duration_ms,
                source_label,
            })
            .map_err(|_| AppError::Config("Audio thread unavailable".to_string()))
    }

    pub fn play(&self) -> AppResult<()> {
        self.tx
            .send(PlayerCmd::Play)
            .map_err(|_| AppError::Config("Audio thread unavailable".to_string()))
    }

    pub fn pause(&self) -> AppResult<()> {
        self.tx
            .send(PlayerCmd::Pause)
            .map_err(|_| AppError::Config("Audio thread unavailable".to_string()))
    }

    pub fn stop(&self) -> AppResult<()> {
        self.tx
            .send(PlayerCmd::Stop)
            .map_err(|_| AppError::Config("Audio thread unavailable".to_string()))
    }

    pub fn set_volume(&self, volume: f32) -> AppResult<()> {
        self.tx
            .send(PlayerCmd::SetVolume(volume))
            .map_err(|_| AppError::Config("Audio thread unavailable".to_string()))
    }

    pub fn seek_ms(&self, ms: u64) -> AppResult<()> {
        self.tx
            .send(PlayerCmd::Seek(Duration::from_millis(ms)))
            .map_err(|_| AppError::Config("Audio thread unavailable".to_string()))
    }

    pub fn state(&self) -> PlaybackState {
        self.state.lock().expect("playback state poisoned").clone()
    }

    pub fn get_eq(&self) -> EqSettings {
        self.eq.snapshot()
    }

    pub fn set_eq(&self, cfg: &EqSettings) {
        self.eq.update(cfg);
    }
}

impl Default for AudioPlayer {
    fn default() -> Self {
        Self::new()
    }
}
