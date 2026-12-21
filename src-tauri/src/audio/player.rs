use crate::audio::eq::{EqSettings, EqSource, SharedEqState};
use crate::error::{AppError, AppResult};
use rodio::source::SeekError;
use rodio::{Decoder, OutputStream, OutputStreamHandle, Sink, Source};
use serde::Serialize;
use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::process::Child;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

pub const STREAM_SAMPLE_RATE: u32 = 44_100;
pub const STREAM_CHANNELS: u16 = 2;
/// Max ~25 minutes of stereo 44.1 kHz i16 PCM in RAM (~252 MB ceiling; typical 3.5-min track uses ~35 MB).
const MAX_BUFFER_SAMPLES: usize = 44_100 * 2 * 1500;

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

pub struct PcmInner {
    pub samples: Vec<i16>,
    pub eof: bool,
    pub aborted: bool,
    pub error: Option<String>,
}

fn kill_child_tree(mut child: Child) {
    thread::spawn(move || {
        #[cfg(windows)]
        let maybe_pid = match child.try_wait() {
            Ok(None) => Some(child.id()),
            _ => None,
        };

        let _ = child.kill();
        let _ = child.wait();

        #[cfg(windows)]
        if let Some(pid) = maybe_pid {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            let mut tk = std::process::Command::new("taskkill");
            tk.creation_flags(CREATE_NO_WINDOW);
            let _ = tk
                .args(["/F", "/T", "/PID", &pid.to_string()])
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status();
        }
    });
}

/// Shared live PCM stream buffer fed by `yt-dlp` + `ffmpeg` in real time.
/// Allows playback to begin as soon as the first ~0.2s of audio arrives, supports O(1) seeking,
/// and kills child processes immediately when switching tracks.
pub struct SharedPcmBuffer {
    pub inner: Mutex<PcmInner>,
    pub cvar: Condvar,
    pub read_cursor: AtomicUsize,
    children: Mutex<Vec<Child>>,
}

impl SharedPcmBuffer {
    pub fn new(children: Vec<Child>) -> Arc<Self> {
        Arc::new(Self {
            inner: Mutex::new(PcmInner {
                samples: Vec::with_capacity(44_100 * 2 * 30),
                eof: false,
                aborted: false,
                error: None,
            }),
            cvar: Condvar::new(),
            read_cursor: AtomicUsize::new(0),
            children: Mutex::new(children),
        })
    }

    /// Push little-endian `s16le` PCM bytes from FFmpeg stdout. Returns `false` if stream was aborted.
    pub fn push_s16le_bytes(&self, bytes: &[u8]) -> bool {
        let Ok(mut guard) = self.inner.lock() else {
            return false;
        };
        if guard.aborted {
            return false;
        }
        let available_space = MAX_BUFFER_SAMPLES.saturating_sub(guard.samples.len());
        let pairs = (bytes.len() / 2).min(available_space);
        guard.samples.reserve(pairs);
        for i in 0..pairs {
            guard
                .samples
                .push(i16::from_le_bytes([bytes[i * 2], bytes[i * 2 + 1]]));
        }
        self.cvar.notify_all();
        true
    }

    pub fn finish(&self, error: Option<String>) {
        if let Ok(mut guard) = self.inner.lock() {
            guard.eof = true;
            if error.is_some() {
                guard.error = error;
            }
            self.cvar.notify_all();
        }
        self.reap_children();
    }

    pub fn is_aborted(&self) -> bool {
        self.inner.lock().map(|g| g.aborted).unwrap_or(true)
    }

    /// Register a newly spawned child process (`ffmpeg`) so track switching kills it immediately.
    /// Returns `false` and kills `child` immediately if the stream was already aborted.
    pub fn register_child(&self, child: Child) -> bool {
        if self.is_aborted() {
            kill_child_tree(child);
            return false;
        }
        if let Ok(mut kids) = self.children.lock() {
            if self.is_aborted() {
                kill_child_tree(child);
                return false;
            }
            kids.push(child);
            true
        } else {
            kill_child_tree(child);
            false
        }
    }

    /// Non-blocking check whether child at `index` (e.g. `0` for `yt-dlp`) is still running.
    pub fn is_child_running(&self, index: usize) -> bool {
        let Ok(mut kids) = self.children.lock() else {
            return false;
        };
        let Some(child) = kids.get_mut(index) else {
            return false;
        };
        matches!(child.try_wait(), Ok(None))
    }

    /// Non-blocking query of exit code once a child has finished.
    pub fn child_exit_code(&self, index: usize) -> Option<i32> {
        let Ok(mut kids) = self.children.lock() else {
            return None;
        };
        let child = kids.get_mut(index)?;
        match child.try_wait() {
            Ok(Some(status)) => status.code(),
            _ => None,
        }
    }

    /// Immediately abort streaming and kill `yt-dlp` / `deno` / `ffmpeg` process trees (< 0.2 ms).
    pub fn abort_and_kill(&self) {
        if let Ok(mut guard) = self.inner.lock() {
            guard.aborted = true;
            guard.eof = true;
            self.cvar.notify_all();
        }
        if let Ok(mut kids) = self.children.lock() {
            for child in kids.drain(..) {
                kill_child_tree(child);
            }
        }
    }

    fn reap_children(&self) {
        let drained: Vec<Child> = self
            .children
            .lock()
            .map(|mut kids| kids.drain(..).collect())
            .unwrap_or_default();
        if !drained.is_empty() {
            thread::spawn(move || {
                for mut child in drained {
                    let _ = child.wait();
                }
            });
        }
    }

    /// Block until at least `min_samples` arrive (e.g. ~0.3s of audio) or stream ends/errors.
    pub fn wait_for_prebuffer(&self, min_samples: usize, timeout: Duration) -> Result<(), String> {
        let deadline = Instant::now() + timeout;
        let mut guard = self
            .inner
            .lock()
            .map_err(|_| "stream buffer poisoned".to_string())?;
        loop {
            if guard.aborted {
                return Err("playback switched".to_string());
            }
            if guard.samples.len() >= min_samples {
                return Ok(());
            }
            if guard.eof {
                if !guard.samples.is_empty() {
                    return Ok(());
                }
                return Err(guard
                    .error
                    .clone()
                    .unwrap_or_else(|| "audio stream returned 0 bytes".to_string()));
            }
            let now = Instant::now();
            if now >= deadline {
                return Err("timed out waiting for first audio packets".to_string());
            }
            let (next_guard, _) = self
                .cvar
                .wait_timeout(guard, deadline - now)
                .map_err(|_| "stream wait error".to_string())?;
            guard = next_guard;
        }
    }
}

impl Drop for SharedPcmBuffer {
    fn drop(&mut self) {
        self.abort_and_kill();
    }
}

/// Low-CPU chunk-cached `rodio::Source` reading from `SharedPcmBuffer`.
pub struct LiveStreamSource {
    buf: Arc<SharedPcmBuffer>,
    duration_ms: u64,
    local_chunk: [i16; 1024],
    chunk_start: usize,
    chunk_len: usize,
}

impl LiveStreamSource {
    pub fn new(buf: Arc<SharedPcmBuffer>, duration_ms: u64) -> Self {
        Self {
            buf,
            duration_ms,
            local_chunk: [0; 1024],
            chunk_start: 0,
            chunk_len: 0,
        }
    }
}

impl Iterator for LiveStreamSource {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        let idx = self.buf.read_cursor.load(Ordering::Relaxed);
        if idx >= self.chunk_start && idx < self.chunk_start + self.chunk_len {
            let s = self.local_chunk[idx - self.chunk_start];
            self.buf.read_cursor.store(idx + 1, Ordering::Relaxed);
            return Some(f32::from(s) / 32768.0);
        }

        let Ok(mut guard) = self.buf.inner.lock() else {
            return None;
        };
        if guard.aborted {
            return None;
        }
        if idx >= guard.samples.len() && !guard.eof {
            let (next_guard, _) = self
                .buf
                .cvar
                .wait_timeout(guard, Duration::from_millis(25))
                .ok()?;
            guard = next_guard;
            if guard.aborted {
                return None;
            }
        }

        if idx < guard.samples.len() {
            let count = (guard.samples.len() - idx).min(self.local_chunk.len());
            self.local_chunk[..count].copy_from_slice(&guard.samples[idx..idx + count]);
            self.chunk_start = idx;
            self.chunk_len = count;
            let s = self.local_chunk[0];
            self.buf.read_cursor.store(idx + 1, Ordering::Relaxed);
            Some(f32::from(s) / 32768.0)
        } else if guard.eof {
            None
        } else {
            // Brief network stall: emit silence without advancing cursor so Sink never terminates early
            Some(0.0)
        }
    }
}

impl Source for LiveStreamSource {
    fn current_frame_len(&self) -> Option<usize> {
        None
    }

    fn channels(&self) -> u16 {
        STREAM_CHANNELS
    }

    fn sample_rate(&self) -> u32 {
        STREAM_SAMPLE_RATE
    }

    fn total_duration(&self) -> Option<Duration> {
        if self.duration_ms > 0 {
            Some(Duration::from_millis(self.duration_ms))
        } else {
            None
        }
    }

    fn try_seek(&mut self, pos: Duration) -> Result<(), SeekError> {
        let target_frame = (pos.as_secs_f64() * f64::from(STREAM_SAMPLE_RATE)) as usize;
        let desired_idx = target_frame.saturating_mul(STREAM_CHANNELS as usize);
        let max_idx = self
            .buf
            .inner
            .lock()
            .map(|g| g.samples.len() & !1)
            .unwrap_or(0);
        let aligned = (desired_idx & !1).min(max_idx);
        self.buf.read_cursor.store(aligned, Ordering::SeqCst);
        self.chunk_len = 0;
        Ok(())
    }
}

enum PlayerCmd {
    LoadFile {
        path: PathBuf,
        duration_ms: u64,
        source_label: String,
        reply: Sender<Result<(), String>>,
    },
    LoadStream {
        buffer: Arc<SharedPcmBuffer>,
        duration_ms: u64,
        source_label: String,
        reply: Sender<Result<(), String>>,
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
    live_stream: Arc<Mutex<Option<Arc<SharedPcmBuffer>>>>,
}

fn open_sink(
    handle: &OutputStreamHandle,
    path: &Path,
    duration_ms: u64,
    volume: f32,
    eq: Arc<SharedEqState>,
) -> Result<(Sink, u64), String> {
    let file = File::open(path).map_err(|e| format!("cannot open audio file: {e}"))?;
    let decoder = Decoder::new(BufReader::new(file))
        .map_err(|e| format!("unsupported or corrupt audio file: {e}"))?;
    let detected_ms = decoder
        .total_duration()
        .map(|d| d.as_millis() as u64)
        .unwrap_or(duration_ms);
    let sink = Sink::try_new(handle).map_err(|e| format!("audio output error: {e}"))?;
    sink.set_volume(volume);
    sink.append(EqSource::new(decoder.convert_samples::<f32>(), eq));
    sink.play();
    Ok((sink, detected_ms.max(duration_ms)))
}

fn open_live_sink(
    handle: &OutputStreamHandle,
    buffer: Arc<SharedPcmBuffer>,
    duration_ms: u64,
    volume: f32,
    eq: Arc<SharedEqState>,
) -> Result<Sink, String> {
    let sink = Sink::try_new(handle).map_err(|e| format!("audio output error: {e}"))?;
    sink.set_volume(volume);
    let src = LiveStreamSource::new(buffer, duration_ms);
    sink.append(EqSource::new(src, eq));
    sink.play();
    Ok(sink)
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
        let live_stream: Arc<Mutex<Option<Arc<SharedPcmBuffer>>>> = Arc::new(Mutex::new(None));

        let state_bg = Arc::clone(&state);
        let eq_bg = Arc::clone(&eq);
        let live_bg = Arc::clone(&live_stream);

        thread::spawn(move || {
            let output = OutputStream::try_default().ok();
            let mut sink: Option<Sink> = output
                .as_ref()
                .and_then(|(_, handle)| Sink::try_new(handle).ok());

            loop {
                // Wake immediately on commands instead of sleeping 120ms before stopping!
                let first_cmd = rx.recv_timeout(Duration::from_millis(80)).ok();
                for cmd in first_cmd.into_iter().chain(std::iter::from_fn(|| rx.try_recv().ok())) {
                    match cmd {
                        PlayerCmd::LoadFile {
                            path,
                            duration_ms,
                            source_label,
                            reply,
                        } => {
                            if let Ok(mut live) = live_bg.lock() {
                                if let Some(old_buf) = live.take() {
                                    old_buf.abort_and_kill();
                                }
                            }
                            if let Some(old) = sink.take() {
                                old.stop();
                            }
                            let result = match output.as_ref() {
                                None => Err("No audio output device found".to_string()),
                                Some((_, handle)) => {
                                    let vol = state_bg.lock().map(|s| s.volume).unwrap_or(0.8);
                                    let eq_for_load = Arc::clone(&eq_bg);
                                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                                        open_sink(handle, &path, duration_ms, vol, eq_for_load)
                                    }))
                                    .unwrap_or_else(|_| {
                                        Err("The audio decoder crashed on this file".to_string())
                                    })
                                }
                            };
                            match result {
                                Ok((new_sink, total_ms)) => {
                                    sink = Some(new_sink);
                                    if let Ok(mut st) = state_bg.lock() {
                                        st.is_playing = true;
                                        st.is_loading = false;
                                        st.position_ms = 0;
                                        st.duration_ms = total_ms;
                                        st.finished = false;
                                        st.source_label = Some(source_label);
                                    }
                                    let _ = reply.send(Ok(()));
                                }
                                Err(msg) => {
                                    if let Ok(mut st) = state_bg.lock() {
                                        st.is_playing = false;
                                        st.is_loading = false;
                                        st.finished = false;
                                    }
                                    let _ = reply.send(Err(msg));
                                }
                            }
                        }
                        PlayerCmd::LoadStream {
                            buffer,
                            duration_ms,
                            source_label,
                            reply,
                        } => {
                            if let Ok(mut live) = live_bg.lock() {
                                if let Some(old_buf) = live.take() {
                                    if !Arc::ptr_eq(&old_buf, &buffer) {
                                        old_buf.abort_and_kill();
                                    }
                                }
                            }
                            if let Some(old) = sink.take() {
                                old.stop();
                            }
                            let result = match output.as_ref() {
                                None => Err("No audio output device found".to_string()),
                                Some((_, handle)) => {
                                    let vol = state_bg.lock().map(|s| s.volume).unwrap_or(0.8);
                                    open_live_sink(
                                        handle,
                                        Arc::clone(&buffer),
                                        duration_ms,
                                        vol,
                                        Arc::clone(&eq_bg),
                                    )
                                }
                            };
                            match result {
                                Ok(new_sink) => {
                                    sink = Some(new_sink);
                                    if let Ok(mut live) = live_bg.lock() {
                                        *live = Some(buffer);
                                    }
                                    if let Ok(mut st) = state_bg.lock() {
                                        st.is_playing = true;
                                        st.is_loading = false;
                                        st.position_ms = 0;
                                        st.duration_ms = duration_ms;
                                        st.finished = false;
                                        st.source_label = Some(source_label);
                                    }
                                    let _ = reply.send(Ok(()));
                                }
                                Err(msg) => {
                                    buffer.abort_and_kill();
                                    if let Ok(mut st) = state_bg.lock() {
                                        st.is_playing = false;
                                        st.is_loading = false;
                                        st.finished = false;
                                    }
                                    let _ = reply.send(Err(msg));
                                }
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
                            if let Ok(mut live) = live_bg.lock() {
                                if let Some(old_buf) = live.take() {
                                    old_buf.abort_and_kill();
                                }
                            }
                            if let Some(s) = sink.take() {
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
                                    if let Some(buf) = live_bg.lock().ok().and_then(|g| g.clone()) {
                                        let cur = buf.read_cursor.load(Ordering::Relaxed) as u64;
                                        st.position_ms = (cur * 1000)
                                            / (u64::from(STREAM_SAMPLE_RATE)
                                                * u64::from(STREAM_CHANNELS));
                                    } else {
                                        st.position_ms = pos.as_millis() as u64;
                                    }
                                }
                            }
                        }
                    }
                }

                // Refresh live playback position
                if let Some(s) = sink.as_ref() {
                    let live_opt = live_bg.lock().ok().and_then(|g| g.clone());
                    if let Ok(mut st) = state_bg.lock() {
                        if !s.empty() {
                            if let Some(buf) = live_opt {
                                let cur = buf.read_cursor.load(Ordering::Relaxed) as u64;
                                st.position_ms = (cur * 1000)
                                    / (u64::from(STREAM_SAMPLE_RATE) * u64::from(STREAM_CHANNELS));
                            } else {
                                st.position_ms = s.get_pos().as_millis() as u64;
                            }
                            st.is_playing = !s.is_paused();
                        } else if st.is_playing {
                            st.is_playing = false;
                            st.finished = true;
                        }
                    }
                }
            }
        });

        Self {
            tx,
            state,
            eq,
            live_stream,
        }
    }

    /// Immediately stop the currently playing track (kills active stream child processes + stops Sink in < 1 ms)
    /// and mark the player as loading the next track.
    pub fn stop_for_track_switch(&self) {
        if let Ok(mut live) = self.live_stream.lock() {
            if let Some(old_buf) = live.take() {
                old_buf.abort_and_kill();
            }
        }
        let _ = self.tx.send(PlayerCmd::Stop);
        if let Ok(mut st) = self.state.lock() {
            st.is_playing = false;
            st.is_loading = true;
            st.position_ms = 0;
            st.finished = false;
        }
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
        let (reply_tx, reply_rx) = mpsc::channel();
        self.tx
            .send(PlayerCmd::LoadFile {
                path,
                duration_ms,
                source_label,
                reply: reply_tx,
            })
            .map_err(|_| AppError::Config("Audio thread unavailable".to_string()))?;
        match reply_rx.recv_timeout(Duration::from_secs(10)) {
            Ok(Ok(())) => Ok(()),
            Ok(Err(msg)) => Err(AppError::Config(msg)),
            Err(_) => Err(AppError::Config("Audio thread did not respond".to_string())),
        }
    }

    pub fn load_stream(
        &self,
        buffer: Arc<SharedPcmBuffer>,
        duration_ms: u64,
        source_label: String,
    ) -> AppResult<()> {
        let (reply_tx, reply_rx) = mpsc::channel();
        self.tx
            .send(PlayerCmd::LoadStream {
                buffer,
                duration_ms,
                source_label,
                reply: reply_tx,
            })
            .map_err(|_| AppError::Config("Audio thread unavailable".to_string()))?;
        match reply_rx.recv_timeout(Duration::from_secs(10)) {
            Ok(Ok(())) => Ok(()),
            Ok(Err(msg)) => Err(AppError::Config(msg)),
            Err(_) => Err(AppError::Config("Audio thread did not respond".to_string())),
        }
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
        if let Ok(mut live) = self.live_stream.lock() {
            if let Some(old_buf) = live.take() {
                old_buf.abort_and_kill();
            }
        }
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
        self.state.lock().unwrap_or_else(|e| e.into_inner()).clone()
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_pcm_buffer_streams_and_seeks_accurately() {
        let buf = SharedPcmBuffer::new(Vec::new());
        // Push 1 second of stereo 44.1 kHz samples (88,200 i16 samples)
        let raw: Vec<u8> = (0..88_200i32)
            .flat_map(|i| ((i % 16000) as i16).to_le_bytes())
            .collect();
        assert!(buf.push_s16le_bytes(&raw));
        buf.finish(None);

        assert!(buf.wait_for_prebuffer(1000, Duration::from_secs(1)).is_ok());
        let mut src = LiveStreamSource::new(Arc::clone(&buf), 1000);
        assert!(src.next().is_some());
        assert!(src.try_seek(Duration::from_millis(500)).is_ok());
        assert_eq!(buf.read_cursor.load(Ordering::SeqCst), 44_100);
    }
}
