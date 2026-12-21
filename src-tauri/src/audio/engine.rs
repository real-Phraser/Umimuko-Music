use crate::audio::decoder::AudioDecoder;
use crate::audio::dsp::{CrossfadeCurve, CrossfadeMath, EqConfig, EqPreset, Equalizer};
use crate::audio::queue::{EditableQueue, RepeatMode, TrackRef};
use crate::audio::time_stretch::WsolaTimeStretcher;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use ringbuf::traits::{Consumer, Observer, Producer, Split};
use ringbuf::{HeapCons, HeapProd, HeapRb};
use rubato::{
    Resampler, SincFixedIn, SincInterpolationParameters, SincInterpolationType, WindowFunction,
};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicU8, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use thiserror::Error;

pub const MIN_PLAYBACK_RATE: f32 = 0.5;
pub const MAX_PLAYBACK_RATE: f32 = 2.0;
pub const DEFAULT_VOLUME: u8 = 80;
const RESAMPLER_CHUNK_FRAMES: usize = 1024;
/// Target post-DSP (WSOLA + EQ) ring buffer lookahead in milliseconds so speed & EQ changes
/// reach output almost immediately (~75ms) without risking callback underruns.
const TARGET_BUFFER_MS: usize = 75;

#[derive(Debug, Error)]
pub enum EngineError {
    #[error("no default audio output device available")]
    NoOutputDevice,
    #[error("audio device error: {0}")]
    Device(String),
    #[error("decoder error: {0}")]
    Decoder(String),
}

/// High-level playback state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PlaybackStatus {
    #[default]
    Stopped,
    Playing,
    Paused,
}

/// Events emitted by [`AudioEngine`] for UI / OS media session sync.
#[derive(Clone, Debug, Serialize)]
#[serde(tag = "event", content = "payload")]
pub enum AudioEvent {
    #[serde(rename = "playback:tick")]
    PlaybackTick {
        track_id: Option<String>,
        position_ms: u64,
        duration_ms: u64,
    },
    #[serde(rename = "playback:state")]
    PlaybackState {
        status: PlaybackStatus,
        track: Option<TrackRef>,
        position_ms: u64,
        duration_ms: u64,
        volume: u8,
        muted: bool,
        playback_rate: f32,
    },
    #[serde(rename = "queue:updated")]
    QueueUpdated {
        tracks: Vec<TrackRef>,
        keys: Vec<u64>,
        shuffle_order: Vec<usize>,
        current_index: Option<usize>,
        repeat_mode: RepeatMode,
        shuffled: bool,
    },
    #[serde(rename = "playback:error")]
    Error { message: String },
}

pub type EventCallback = Arc<dyn Fn(AudioEvent) + Send + Sync + 'static>;

enum EngineCommand {
    Play,
    Pause,
    TogglePlayPause,
    Stop,
    SeekMs(u64),
    Next,
    Prev,
    PlayIndex(usize),
    SetQueue {
        tracks: Vec<TrackRef>,
        start_index: Option<usize>,
        autoplay: bool,
    },
    MoveQueueItem {
        from: usize,
        to: usize,
    },
    RemoveQueueIndices(Vec<usize>),
    PlayNext(TrackRef),
    AddToQueue(TrackRef),
    ClearQueue,
    UpdateTrackMetadata(TrackRef),
    SetRepeatMode(RepeatMode),
    SetShuffled(bool),
    SetVolume(u8),
    SetMuted(bool),
    SetPlaybackRate(f32),
    SetEqConfig(EqConfig),
    ApplyEqPreset(EqPreset),
    SetCrossfade {
        duration_secs: f32,
        curve: CrossfadeCurve,
    },
    Shutdown,
}

struct SharedAudioState {
    playing: AtomicBool,
    muted: AtomicBool,
    volume_bits: AtomicU32,
    active_slot: AtomicU8,
    crossfade_active: AtomicBool,
    crossfade_curve: AtomicU8,
    crossfade_pos_frames: AtomicU64,
    crossfade_total_frames: AtomicU64,
    flush_req: [AtomicU64; 2],
    flush_ack: [AtomicU64; 2],
    played_frames: [AtomicU64; 2],
    stream_alive: AtomicBool,
    stream_errored: AtomicBool,
    shutdown: AtomicBool,
}

impl SharedAudioState {
    fn new() -> Self {
        Self {
            playing: AtomicBool::new(false),
            muted: AtomicBool::new(false),
            volume_bits: AtomicU32::new((f32::from(DEFAULT_VOLUME) / 100.0).to_bits()),
            active_slot: AtomicU8::new(0),
            crossfade_active: AtomicBool::new(false),
            crossfade_curve: AtomicU8::new(1), // EqualPower
            crossfade_pos_frames: AtomicU64::new(0),
            crossfade_total_frames: AtomicU64::new(0),
            flush_req: [AtomicU64::new(0), AtomicU64::new(0)],
            flush_ack: [AtomicU64::new(0), AtomicU64::new(0)],
            played_frames: [AtomicU64::new(0), AtomicU64::new(0)],
            stream_alive: AtomicBool::new(false),
            stream_errored: AtomicBool::new(false),
            shutdown: AtomicBool::new(false),
        }
    }

    fn set_volume_linear(&self, gain: f32) {
        self.volume_bits
            .store(gain.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
    }

    fn volume_linear(&self) -> f32 {
        f32::from_bits(self.volume_bits.load(Ordering::Relaxed))
    }
}

/// Snapshot of engine state for synchronous queries.
#[derive(Clone, Debug, Serialize)]
pub struct EngineSnapshot {
    pub status: PlaybackStatus,
    pub current_track: Option<TrackRef>,
    pub current_index: Option<usize>,
    pub position_ms: u64,
    pub duration_ms: u64,
    pub volume: u8,
    pub muted: bool,
    pub playback_rate: f32,
    pub repeat_mode: RepeatMode,
    pub shuffled: bool,
    pub crossfade_secs: f32,
    pub crossfade_curve: CrossfadeCurve,
}

type HostInitResult = Result<(HeapProd<f32>, HeapProd<f32>, u32, usize), EngineError>;

/// Dual-slot `cpal` + lock-free `ringbuf` audio engine with true gapless playback,
/// zero-skip crossfade, 10-band f64 EQ, `rubato` resampling, and pitch-preserving WSOLA speed.
pub struct AudioEngine {
    cmd_tx: mpsc::Sender<EngineCommand>,
    shared: Arc<SharedAudioState>,
    snapshot: Arc<Mutex<EngineSnapshot>>,
    _worker_thread: Option<thread::JoinHandle<()>>,
    _audio_thread: Option<thread::JoinHandle<()>>,
}

impl AudioEngine {
    /// Start the audio engine with an event callback.
    pub fn new(on_event: EventCallback) -> Result<Self, EngineError> {
        let (cmd_tx, cmd_rx) = mpsc::channel::<EngineCommand>();
        let shared = Arc::new(SharedAudioState::new());

        let snapshot = Arc::new(Mutex::new(EngineSnapshot {
            status: PlaybackStatus::Stopped,
            current_track: None,
            current_index: None,
            position_ms: 0,
            duration_ms: 0,
            volume: DEFAULT_VOLUME,
            muted: false,
            playback_rate: 1.0,
            repeat_mode: RepeatMode::Off,
            shuffled: false,
            crossfade_secs: 0.0,
            crossfade_curve: CrossfadeCurve::EqualPower,
        }));

        let (fmt_tx, fmt_rx) = mpsc::channel::<HostInitResult>();
        let shared_audio = Arc::clone(&shared);
        let audio_thread = thread::Builder::new()
            .name("umimuko-cpal-output".to_string())
            .spawn(move || {
                run_cpal_host(shared_audio, fmt_tx);
            })
            .map_err(|e| EngineError::Device(e.to_string()))?;

        let (prod0, prod1, sample_rate, channels) = fmt_rx
            .recv()
            .map_err(|e| EngineError::Device(e.to_string()))??;

        let snapshot_worker = Arc::clone(&snapshot);
        let shared_worker = Arc::clone(&shared);
        let worker_thread = thread::Builder::new()
            .name("umimuko-audio-decoder".to_string())
            .spawn(move || {
                run_decoder_worker(
                    cmd_rx,
                    shared_worker,
                    [prod0, prod1],
                    sample_rate,
                    channels,
                    snapshot_worker,
                    on_event,
                );
            })
            .map_err(|e| EngineError::Device(e.to_string()))?;

        Ok(Self {
            cmd_tx,
            shared,
            snapshot,
            _worker_thread: Some(worker_thread),
            _audio_thread: Some(audio_thread),
        })
    }

    pub fn snapshot(&self) -> EngineSnapshot {
        self.snapshot
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn play(&self) {
        let _ = self.cmd_tx.send(EngineCommand::Play);
    }

    pub fn pause(&self) {
        let _ = self.cmd_tx.send(EngineCommand::Pause);
    }

    pub fn toggle_play_pause(&self) {
        let _ = self.cmd_tx.send(EngineCommand::TogglePlayPause);
    }

    pub fn stop(&self) {
        let _ = self.cmd_tx.send(EngineCommand::Stop);
    }

    pub fn seek_ms(&self, position_ms: u64) {
        let _ = self.cmd_tx.send(EngineCommand::SeekMs(position_ms));
    }

    pub fn next(&self) {
        let _ = self.cmd_tx.send(EngineCommand::Next);
    }

    pub fn prev(&self) {
        let _ = self.cmd_tx.send(EngineCommand::Prev);
    }

    pub fn play_index(&self, index: usize) {
        let _ = self.cmd_tx.send(EngineCommand::PlayIndex(index));
    }

    pub fn set_queue(&self, tracks: Vec<TrackRef>, start_index: Option<usize>, autoplay: bool) {
        let _ = self.cmd_tx.send(EngineCommand::SetQueue {
            tracks,
            start_index,
            autoplay,
        });
    }

    pub fn move_queue_item(&self, from: usize, to: usize) {
        let _ = self.cmd_tx.send(EngineCommand::MoveQueueItem { from, to });
    }

    pub fn remove_queue_indices(&self, indices: Vec<usize>) {
        let _ = self.cmd_tx.send(EngineCommand::RemoveQueueIndices(indices));
    }

    pub fn play_next(&self, track: TrackRef) {
        let _ = self.cmd_tx.send(EngineCommand::PlayNext(track));
    }

    pub fn add_to_queue(&self, track: TrackRef) {
        let _ = self.cmd_tx.send(EngineCommand::AddToQueue(track));
    }

    pub fn clear_queue(&self) {
        let _ = self.cmd_tx.send(EngineCommand::ClearQueue);
    }

    pub fn update_track_metadata(&self, updated: TrackRef) {
        let _ = self.cmd_tx.send(EngineCommand::UpdateTrackMetadata(updated));
    }

    pub fn set_repeat_mode(&self, mode: RepeatMode) {
        let _ = self.cmd_tx.send(EngineCommand::SetRepeatMode(mode));
    }

    pub fn set_shuffled(&self, shuffled: bool) {
        let _ = self.cmd_tx.send(EngineCommand::SetShuffled(shuffled));
    }

    pub fn set_volume(&self, volume: u8) {
        let _ = self.cmd_tx.send(EngineCommand::SetVolume(volume.min(100)));
    }

    pub fn set_muted(&self, muted: bool) {
        let _ = self.cmd_tx.send(EngineCommand::SetMuted(muted));
    }

    pub fn set_playback_rate(&self, rate: f32) {
        let _ = self.cmd_tx.send(EngineCommand::SetPlaybackRate(
            rate.clamp(MIN_PLAYBACK_RATE, MAX_PLAYBACK_RATE),
        ));
    }

    pub fn set_eq_config(&self, config: EqConfig) {
        let _ = self.cmd_tx.send(EngineCommand::SetEqConfig(config));
    }

    pub fn apply_eq_preset(&self, preset: EqPreset) {
        let _ = self.cmd_tx.send(EngineCommand::ApplyEqPreset(preset));
    }

    pub fn set_crossfade(&self, duration_secs: f32, curve: CrossfadeCurve) {
        let _ = self.cmd_tx.send(EngineCommand::SetCrossfade {
            duration_secs: CrossfadeMath::clamp_duration_secs(duration_secs),
            curve,
        });
    }
}

impl Drop for AudioEngine {
    fn drop(&mut self) {
        self.shared.shutdown.store(true, Ordering::Release);
        let _ = self.cmd_tx.send(EngineCommand::Shutdown);
        if let Some(h) = self._worker_thread.take() {
            let _ = h.join();
        }
        if let Some(h) = self._audio_thread.take() {
            let _ = h.join();
        }
    }
}

fn build_typed_output_stream<T>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    shared: Arc<SharedAudioState>,
    mut cons: [HeapCons<f32>; 2],
    sample_rate: u32,
    channels: usize,
) -> Result<cpal::Stream, cpal::BuildStreamError>
where
    T: cpal::SizedSample + cpal::FromSample<f32>,
{
    let ch = channels.max(1);
    let ramp_step = 1.0_f32 / ((sample_rate as f32 * 0.005).max(1.0));
    let mut current_gain: f32 = 0.0;
    let err_shared = Arc::clone(&shared);

    device.build_output_stream(
        config,
        move |output: &mut [T], _: &cpal::OutputCallbackInfo| {
            // 1. Handle synchronized flush requests BEFORE checking playing state.
            for (s, slot) in cons.iter_mut().enumerate() {
                let req = shared.flush_req[s].load(Ordering::Acquire);
                let ack = shared.flush_ack[s].load(Ordering::Relaxed);
                if req != ack {
                    slot.clear();
                    shared.played_frames[s].store(0, Ordering::Relaxed);
                    shared.flush_ack[s].store(req, Ordering::Release);
                }
            }

            let is_playing = shared.playing.load(Ordering::Acquire);
            let target_gain = if is_playing && !shared.muted.load(Ordering::Acquire) {
                shared.volume_linear()
            } else {
                0.0
            };

            if !is_playing && current_gain <= 1e-5 {
                current_gain = 0.0;
                output.fill(T::EQUILIBRIUM);
                return;
            }

            let pri = (shared.active_slot.load(Ordering::Acquire) as usize).min(1);
            let sec = 1 - pri;
            let xfade = shared.crossfade_active.load(Ordering::Acquire);
            let total_xfade = shared.crossfade_total_frames.load(Ordering::Relaxed);
            let curve = if shared.crossfade_curve.load(Ordering::Relaxed) == 0 {
                CrossfadeCurve::Linear
            } else {
                CrossfadeCurve::EqualPower
            };

            let mut frames_pri = 0u64;
            let mut frames_sec = 0u64;

            for frame in output.chunks_mut(ch) {
                if (current_gain - target_gain).abs() <= ramp_step {
                    current_gain = target_gain;
                } else if current_gain < target_gain {
                    current_gain += ramp_step;
                } else {
                    current_gain -= ramp_step;
                }

                let mut xfade_g = (1.0_f32, 0.0_f32);
                if xfade && total_xfade > 0 {
                    let pos = shared.crossfade_pos_frames.load(Ordering::Relaxed);
                    let progress = (pos as f32 / total_xfade as f32).clamp(0.0, 1.0);
                    xfade_g = CrossfadeMath::gains(curve, progress);
                    if pos < total_xfade {
                        shared.crossfade_pos_frames.store(pos + 1, Ordering::Relaxed);
                    }
                    // Keep progress at 1.0 (0.0 outgoing, 1.0 incoming) until worker swaps active_slot.
                }

                let mut got_pri = false;
                let mut got_sec = false;
                for sample_out in frame.iter_mut() {
                    let a = match cons[pri].try_pop() {
                        Some(v) => {
                            got_pri = true;
                            v
                        }
                        None => 0.0,
                    };
                    let mixed = if xfade {
                        let b = match cons[sec].try_pop() {
                            Some(v) => {
                                got_sec = true;
                                v
                            }
                            None => 0.0,
                        };
                        a * xfade_g.0 + b * xfade_g.1
                    } else {
                        a
                    };
                    *sample_out = T::from_sample((mixed * current_gain).clamp(-1.0, 1.0));
                }
                if got_pri {
                    frames_pri += 1;
                }
                if got_sec {
                    frames_sec += 1;
                }
            }

            if frames_pri > 0 {
                shared.played_frames[pri].fetch_add(frames_pri, Ordering::Relaxed);
            }
            if frames_sec > 0 {
                shared.played_frames[sec].fetch_add(frames_sec, Ordering::Relaxed);
            }
        },
        move |_err| {
            err_shared.stream_errored.store(true, Ordering::Release);
        },
        None,
    )
}

fn open_default_stream(
    shared: &Arc<SharedAudioState>,
    cons: [HeapCons<f32>; 2],
) -> Result<(cpal::Stream, u32, usize), EngineError> {
    let host = cpal::default_host();
    let device = host
        .default_output_device()
        .ok_or(EngineError::NoOutputDevice)?;
    let supported_config = device
        .default_output_config()
        .map_err(|e| EngineError::Device(e.to_string()))?;

    let sample_rate = supported_config.sample_rate().0.max(1);
    let channels = (supported_config.channels() as usize).max(1);
    let sample_format = supported_config.sample_format();
    let config: cpal::StreamConfig = supported_config.into();

    let stream = match sample_format {
        cpal::SampleFormat::F32 => build_typed_output_stream::<f32>(
            &device,
            &config,
            Arc::clone(shared),
            cons,
            sample_rate,
            channels,
        ),
        cpal::SampleFormat::I16 => build_typed_output_stream::<i16>(
            &device,
            &config,
            Arc::clone(shared),
            cons,
            sample_rate,
            channels,
        ),
        cpal::SampleFormat::U16 => build_typed_output_stream::<u16>(
            &device,
            &config,
            Arc::clone(shared),
            cons,
            sample_rate,
            channels,
        ),
        cpal::SampleFormat::I32 => build_typed_output_stream::<i32>(
            &device,
            &config,
            Arc::clone(shared),
            cons,
            sample_rate,
            channels,
        ),
        cpal::SampleFormat::F64 => build_typed_output_stream::<f64>(
            &device,
            &config,
            Arc::clone(shared),
            cons,
            sample_rate,
            channels,
        ),
        other => {
            return Err(EngineError::Device(format!(
                "unsupported output sample format: {other:?}"
            )));
        }
    }
    .map_err(|e| EngineError::Device(e.to_string()))?;

    stream
        .play()
        .map_err(|e| EngineError::Device(e.to_string()))?;

    Ok((stream, sample_rate, channels))
}

fn run_cpal_host(shared: Arc<SharedAudioState>, fmt_tx: mpsc::Sender<HostInitResult>) {
    let host = cpal::default_host();
    let Some(device) = host.default_output_device() else {
        let _ = fmt_tx.send(Err(EngineError::NoOutputDevice));
        return;
    };
    let supported_config = match device.default_output_config() {
        Ok(cfg) => cfg,
        Err(e) => {
            let _ = fmt_tx.send(Err(EngineError::Device(e.to_string())));
            return;
        }
    };

    let sample_rate = supported_config.sample_rate().0.max(1);
    let channels = (supported_config.channels() as usize).max(1);
    let rb_capacity = (sample_rate as usize) * channels; // Exact multiple of channels, ~1s max capacity
    let rb0 = HeapRb::<f32>::new(rb_capacity);
    let rb1 = HeapRb::<f32>::new(rb_capacity);
    let (prod0, cons0) = rb0.split();
    let (prod1, cons1) = rb1.split();

    let (mut _stream, actual_sr, actual_ch) = match open_default_stream(&shared, [cons0, cons1]) {
        Ok(res) => res,
        Err(e) => {
            let _ = fmt_tx.send(Err(e));
            return;
        }
    };

    shared.stream_alive.store(true, Ordering::Release);
    let _ = fmt_tx.send(Ok((prod0, prod1, actual_sr, actual_ch)));

    while !shared.shutdown.load(Ordering::Acquire) {
        if shared.stream_errored.swap(false, Ordering::AcqRel) {
            tracing::warn!("cpal stream error flagged; attempting output stream recovery");
            let _ = _stream.pause();
            // Note: consumers remain owned by old stream on drop, so mark stream_alive false if recovery isn't possible.
            shared.stream_alive.store(false, Ordering::Release);
            break;
        }
        thread::sleep(Duration::from_millis(200));
    }
    shared.stream_alive.store(false, Ordering::Release);
}

const FLUSH_TIMEOUT: Duration = Duration::from_millis(150);

fn is_flush_pending(shared: &SharedAudioState, slot: usize) -> bool {
    let slot = slot.min(1);
    shared.flush_req[slot].load(Ordering::Acquire) != shared.flush_ack[slot].load(Ordering::Acquire)
}

fn request_flush(shared: &SharedAudioState, slot: usize) -> u64 {
    let slot = slot.min(1);
    let target = shared.flush_req[slot].fetch_add(1, Ordering::AcqRel) + 1;
    let deadline = Instant::now() + FLUSH_TIMEOUT;
    while shared.flush_ack[slot].load(Ordering::Acquire) < target {
        if !shared.stream_alive.load(Ordering::Acquire) {
            shared.played_frames[slot].store(0, Ordering::Relaxed);
            shared.flush_ack[slot].store(target, Ordering::Release);
            break;
        }
        if Instant::now() >= deadline {
            break;
        }
        thread::sleep(Duration::from_millis(1));
    }
    target
}

fn request_flush_both(shared: &SharedAudioState) -> [u64; 2] {
    let targets = [
        shared.flush_req[0].fetch_add(1, Ordering::AcqRel) + 1,
        shared.flush_req[1].fetch_add(1, Ordering::AcqRel) + 1,
    ];
    let deadline = Instant::now() + FLUSH_TIMEOUT;
    loop {
        let mut all_acked = true;
        let stream_alive = shared.stream_alive.load(Ordering::Acquire);
        for (slot, &target) in targets.iter().enumerate() {
            if shared.flush_ack[slot].load(Ordering::Acquire) < target {
                if !stream_alive {
                    shared.played_frames[slot].store(0, Ordering::Relaxed);
                    shared.flush_ack[slot].store(target, Ordering::Release);
                } else {
                    all_acked = false;
                }
            }
        }
        if all_acked || Instant::now() >= deadline {
            break;
        }
        thread::sleep(Duration::from_millis(1));
    }
    targets
}

fn fill_and_activate_secondary(
    sec: &mut ActiveStream,
    prod: &mut HeapProd<f32>,
    shared: &SharedAudioState,
    sec_slot: usize,
    device_ch: usize,
    playback_rate: f32,
    pending_crossfade_total_frames: &mut Option<u64>,
) -> u64 {
    let sec_slot = sec_slot.min(1);
    if is_flush_pending(shared, sec_slot)
        || shared.flush_ack[sec_slot].load(Ordering::Acquire) < sec.min_flush_ack
    {
        return 0;
    }
    let pushed = sec.fill_producer(prod, device_ch, playback_rate) as u64;
    if let Some(total_frames) = pending_crossfade_total_frames.take() {
        shared
            .crossfade_total_frames
            .store(total_frames.max(1), Ordering::Relaxed);
        shared.crossfade_pos_frames.store(0, Ordering::Relaxed);
        shared.crossfade_active.store(true, Ordering::Release);
    }
    pushed
}

struct ActiveStream {
    decoder: AudioDecoder,
    track_id: String,
    device_sr: u32,
    duration_ms: u64,
    media_pos_ms: f64,
    slot_frame_offset: u64,
    last_seen_played_frames: u64,
    min_flush_ack: u64,
    raw_in_buf: Vec<f32>,
    resampler: Option<SincFixedIn<f32>>,
    resampler_in_planar: Vec<Vec<f32>>,
    resampler_out_planar: Vec<Vec<f32>>,
    time_stretcher: WsolaTimeStretcher,
    pending_out: Vec<f32>,
    eq: Equalizer,
    eof_reached: bool,
}

impl ActiveStream {
    fn open(
        track: &TrackRef,
        device_sr: u32,
        device_ch: usize,
        eq_config: &EqConfig,
        playback_rate: f32,
    ) -> Result<Self, String> {
        let decoder = AudioDecoder::open(&track.path).map_err(|e| e.to_string())?;
        let duration_ms = if decoder.duration_ms() > 0 {
            decoder.duration_ms()
        } else {
            track.duration_ms
        };
        let src_sr = decoder.sample_rate().max(1);
        let device_ch = device_ch.max(1);

        let resampler = if src_sr != device_sr {
            let params = SincInterpolationParameters {
                sinc_len: 64,
                f_cutoff: 0.95,
                interpolation: SincInterpolationType::Linear,
                oversampling_factor: 128,
                window: WindowFunction::BlackmanHarris2,
            };
            let ratio = f64::from(device_sr) / f64::from(src_sr);
            SincFixedIn::<f32>::new(ratio, 1.1, params, RESAMPLER_CHUNK_FRAMES, device_ch)
                .map(Some)
                .unwrap_or(None)
        } else {
            None
        };

        let resampler_in_planar = vec![vec![0.0; RESAMPLER_CHUNK_FRAMES]; device_ch];
        let max_out = resampler
            .as_ref()
            .map(|r| r.output_frames_max())
            .unwrap_or(RESAMPLER_CHUNK_FRAMES);
        let resampler_out_planar = vec![vec![0.0; max_out]; device_ch];

        let mut time_stretcher = WsolaTimeStretcher::new(device_sr, device_ch);
        time_stretcher.set_rate(playback_rate);

        let mut eq = Equalizer::new(device_sr, device_ch);
        eq.apply_config(eq_config);

        Ok(Self {
            decoder,
            track_id: track.id.clone(),
            device_sr: device_sr.max(1),
            duration_ms,
            media_pos_ms: 0.0,
            slot_frame_offset: 0,
            last_seen_played_frames: 0,
            min_flush_ack: 0,
            raw_in_buf: Vec::new(),
            resampler,
            resampler_in_planar,
            resampler_out_planar,
            time_stretcher,
            pending_out: Vec::new(),
            eq,
            eof_reached: false,
        })
    }

    fn is_fully_drained(&self) -> bool {
        self.eof_reached && self.raw_in_buf.is_empty() && self.pending_out.is_empty()
    }

    fn reset_dsp_for_seek(&mut self, actual_ms: u64, min_flush_ack: u64) {
        self.media_pos_ms = actual_ms as f64;
        self.slot_frame_offset = 0;
        self.last_seen_played_frames = 0;
        self.min_flush_ack = min_flush_ack;
        self.raw_in_buf.clear();
        self.pending_out.clear();
        if let Some(r) = self.resampler.as_mut() {
            r.reset();
        }
        self.time_stretcher.reset();
        self.eq.reset_state();
        self.eof_reached = false;
    }

    fn target_buffered_samples(&self, device_ch: usize) -> usize {
        let target_frames = ((self.device_sr as usize * TARGET_BUFFER_MS) / 1000).max(512);
        target_frames * device_ch.max(1)
    }

    fn push_pending_to_prod(&mut self, prod: &mut HeapProd<f32>, device_ch: usize) -> usize {
        if self.pending_out.is_empty() {
            return 0;
        }
        let target = self.target_buffered_samples(device_ch);
        let occupied = prod.occupied_len();
        if occupied >= target {
            return 0;
        }
        let budget = (target - occupied).min(prod.vacant_len());
        let max_writable = budget - (budget % device_ch);
        let usable = self.pending_out.len() - (self.pending_out.len() % device_ch);
        let to_push = usable.min(max_writable);
        if to_push == 0 {
            return 0;
        }
        let pushed = prod.push_slice(&self.pending_out[..to_push]);
        let pushed_aligned = pushed - (pushed % device_ch);
        if pushed_aligned > 0 {
            self.pending_out.drain(..pushed_aligned);
        }
        pushed_aligned / device_ch
    }

    /// Decode, map channels, resample (`rubato`), time-stretch (WSOLA), EQ, and push whole frames into `prod`.
    /// Never discards unpushed tail samples when `prod` reaches its target lookahead or capacity.
    /// Returns the number of frames pushed to `prod`.
    fn fill_producer(
        &mut self,
        prod: &mut HeapProd<f32>,
        device_ch: usize,
        playback_rate: f32,
    ) -> usize {
        let device_ch = device_ch.max(1);
        let mut total_pushed_frames = self.push_pending_to_prod(prod, device_ch);
        if !self.pending_out.is_empty() || self.is_fully_drained() {
            return total_pushed_frames;
        }

        let target = self.target_buffered_samples(device_ch);
        let occupied = prod.occupied_len();
        if occupied >= target {
            return total_pushed_frames;
        }
        let budget = (target - occupied).min(prod.vacant_len());
        if budget < device_ch * 256 && !(self.eof_reached && !self.raw_in_buf.is_empty()) {
            return total_pushed_frames;
        }

        self.time_stretcher.set_rate(playback_rate);

        let src_ch = self.decoder.channels().max(1);
        let mut raw = Vec::new();
        while !self.eof_reached && (self.raw_in_buf.len() / device_ch) < RESAMPLER_CHUNK_FRAMES * 2
        {
            raw.clear();
            match self.decoder.next_interleaved_samples(&mut raw) {
                Ok(0) => {
                    self.eof_reached = true;
                    break;
                }
                Ok(_) => {
                    append_mapped_channels(&raw, src_ch, &mut self.raw_in_buf, device_ch);
                }
                Err(e) => {
                    tracing::warn!("decode error: {e}");
                    self.eof_reached = true;
                    break;
                }
            }
        }

        let mut newly_produced = Vec::new();

        if let Some(resampler) = self.resampler.as_mut() {
            let mut processed_interleaved = Vec::new();
            while (self.raw_in_buf.len() / device_ch) >= RESAMPLER_CHUNK_FRAMES
                && (processed_interleaved.is_empty() || processed_interleaved.len() < budget)
            {
                for f in 0..RESAMPLER_CHUNK_FRAMES {
                    for c in 0..device_ch {
                        self.resampler_in_planar[c][f] = self.raw_in_buf[f * device_ch + c];
                    }
                }
                self.raw_in_buf.drain(..RESAMPLER_CHUNK_FRAMES * device_ch);

                if let Ok((_, out_frames)) = resampler.process_into_buffer(
                    &self.resampler_in_planar,
                    &mut self.resampler_out_planar,
                    None,
                ) {
                    let base = processed_interleaved.len();
                    processed_interleaved.resize(base + out_frames * device_ch, 0.0);
                    for f in 0..out_frames {
                        for c in 0..device_ch {
                            processed_interleaved[base + f * device_ch + c] =
                                self.resampler_out_planar[c][f];
                        }
                    }
                }
            }

            if self.eof_reached && !self.raw_in_buf.is_empty() && (self.raw_in_buf.len() / device_ch) < RESAMPLER_CHUNK_FRAMES {
                let rem_frames = self.raw_in_buf.len() / device_ch;
                if rem_frames > 0 {
                    let partial_planar: Vec<Vec<f32>> = (0..device_ch)
                        .map(|c| {
                            (0..rem_frames)
                                .map(|f| self.raw_in_buf[f * device_ch + c])
                                .collect()
                        })
                        .collect();
                    self.raw_in_buf.clear();
                    if let Ok((_, out_frames)) = resampler.process_partial_into_buffer(
                        Some(&partial_planar),
                        &mut self.resampler_out_planar,
                        None,
                    ) {
                        let base = processed_interleaved.len();
                        processed_interleaved.resize(base + out_frames * device_ch, 0.0);
                        for f in 0..out_frames {
                            for c in 0..device_ch {
                                processed_interleaved[base + f * device_ch + c] =
                                    self.resampler_out_planar[c][f];
                            }
                        }
                    }
                }
            }

            self.time_stretcher
                .process(&processed_interleaved, &mut newly_produced);
            if self.eof_reached && self.raw_in_buf.is_empty() {
                self.time_stretcher.flush(&mut newly_produced);
            }
        } else {
            let max_frames = (budget / device_ch).clamp(256, 2048);
            let avail_frames = self.raw_in_buf.len() / device_ch;
            let take_frames = avail_frames.min(max_frames);
            if take_frames > 0 {
                let take_samples = take_frames * device_ch;
                self.time_stretcher
                    .process(&self.raw_in_buf[..take_samples], &mut newly_produced);
                self.raw_in_buf.drain(..take_samples);
            }
            if self.eof_reached && self.raw_in_buf.is_empty() {
                self.time_stretcher.flush(&mut newly_produced);
            }
        }

        let usable = newly_produced.len() - (newly_produced.len() % device_ch);
        if usable > 0 {
            self.eq.process_interleaved(&mut newly_produced[..usable]);
            self.pending_out.extend_from_slice(&newly_produced[..usable]);
        }

        total_pushed_frames += self.push_pending_to_prod(prod, device_ch);
        total_pushed_frames
    }

    fn update_position_ms(
        &mut self,
        shared: &SharedAudioState,
        slot: usize,
        device_sr: u32,
        playback_rate: f32,
    ) -> (u64, u64) {
        let slot = slot.min(1);
        let req = shared.flush_req[slot].load(Ordering::Acquire);
        let ack = shared.flush_ack[slot].load(Ordering::Acquire);
        if req != ack || ack < self.min_flush_ack {
            let pos = if self.duration_ms > 0 {
                (self.media_pos_ms.round() as u64).min(self.duration_ms)
            } else {
                self.media_pos_ms.round() as u64
            };
            return (pos, self.duration_ms);
        }

        let total_played = shared.played_frames[slot].load(Ordering::Relaxed);
        let rel_frames = total_played.saturating_sub(self.slot_frame_offset);
        if rel_frames < self.last_seen_played_frames {
            self.last_seen_played_frames = rel_frames;
        }
        let delta_frames = rel_frames.saturating_sub(self.last_seen_played_frames);
        self.last_seen_played_frames = rel_frames;

        if delta_frames > 0 {
            let delta_ms = (delta_frames as f64 / f64::from(device_sr.max(1)))
                * 1000.0
                * f64::from(playback_rate.max(MIN_PLAYBACK_RATE));
            self.media_pos_ms += delta_ms;
        }

        let pos = if self.duration_ms > 0 {
            (self.media_pos_ms.round() as u64).min(self.duration_ms)
        } else {
            self.media_pos_ms.round() as u64
        };
        (pos, self.duration_ms)
    }
}

fn append_mapped_channels(raw: &[f32], src_ch: usize, out: &mut Vec<f32>, dst_ch: usize) {
    let frames = raw.len() / src_ch.max(1);
    out.reserve(frames * dst_ch);
    for f in 0..frames {
        let base = f * src_ch;
        if src_ch == dst_ch {
            out.extend_from_slice(&raw[base..base + src_ch]);
        } else if src_ch == 1 {
            let mono = raw[base];
            for _ in 0..dst_ch {
                out.push(mono);
            }
        } else if dst_ch == 1 {
            let sum: f32 = raw[base..base + src_ch].iter().sum();
            out.push(sum / src_ch as f32);
        } else {
            for c in 0..dst_ch {
                let sc = c.min(src_ch - 1);
                out.push(raw[base + sc]);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn run_decoder_worker(
    cmd_rx: mpsc::Receiver<EngineCommand>,
    shared: Arc<SharedAudioState>,
    mut prods: [HeapProd<f32>; 2],
    device_sr: u32,
    device_ch: usize,
    snapshot: Arc<Mutex<EngineSnapshot>>,
    on_event: EventCallback,
) {
    let mut queue = EditableQueue::new();
    let mut status = PlaybackStatus::Stopped;
    let mut volume: u8 = DEFAULT_VOLUME;
    let mut muted = false;
    let mut playback_rate: f32 = 1.0;
    let mut eq_config = EqConfig::default();
    let mut crossfade_secs: f32 = 0.0;
    let mut crossfade_curve = CrossfadeCurve::EqualPower;

    let mut active_slot: usize = 0;
    let mut pushed_frames: [u64; 2] = [0, 0];
    let mut primary: Option<ActiveStream> = None;
    let mut secondary: Option<ActiveStream> = None;
    let mut pending_crossfade_total_frames: Option<u64> = None;
    let mut gapless_next: Option<ActiveStream> = None;
    let mut gapless_boundary_frames: Option<u64> = None;
    let mut last_tick = Instant::now();

    let emit_state = |status: PlaybackStatus,
                      queue: &EditableQueue,
                      pos_ms: u64,
                      dur_ms: u64,
                      volume: u8,
                      muted: bool,
                      rate: f32,
                      xfade_secs: f32,
                      xfade_curve: CrossfadeCurve| {
        let track = queue.current_track().cloned();
        {
            let mut snap = snapshot.lock().unwrap_or_else(|e| e.into_inner());
            snap.status = status;
            snap.current_track = track.clone();
            snap.current_index = queue.current_index();
            snap.position_ms = pos_ms;
            snap.duration_ms = dur_ms;
            snap.volume = volume;
            snap.muted = muted;
            snap.playback_rate = rate;
            snap.repeat_mode = queue.repeat_mode();
            snap.shuffled = queue.is_shuffled();
            snap.crossfade_secs = xfade_secs;
            snap.crossfade_curve = xfade_curve;
        }
        on_event(AudioEvent::PlaybackState {
            status,
            track,
            position_ms: pos_ms,
            duration_ms: dur_ms,
            volume,
            muted,
            playback_rate: rate,
        });
    };

    let emit_queue = |queue: &EditableQueue| {
        on_event(AudioEvent::QueueUpdated {
            tracks: queue.tracks().to_vec(),
            keys: queue.keys().to_vec(),
            shuffle_order: queue.shuffle_order().to_vec(),
            current_index: queue.current_index(),
            repeat_mode: queue.repeat_mode(),
            shuffled: queue.is_shuffled(),
        });
    };

    let cancel_transitions = |secondary: &mut Option<ActiveStream>,
                              pending_crossfade_total_frames: &mut Option<u64>,
                              gapless_next: &mut Option<ActiveStream>,
                              gapless_boundary_frames: &mut Option<u64>,
                              shared: &Arc<SharedAudioState>,
                              active_slot: usize| {
        *secondary = None;
        *pending_crossfade_total_frames = None;
        *gapless_next = None;
        *gapless_boundary_frames = None;
        shared.crossfade_active.store(false, Ordering::Release);
        request_flush(shared, 1 - active_slot);
    };

    loop {
        // Wake immediately on incoming commands (4ms refill tick when Playing, 250ms idle wait when Paused/Stopped).
        let wait_timeout = if status == PlaybackStatus::Playing {
            Duration::from_millis(4)
        } else {
            Duration::from_millis(250)
        };
        let first_cmd = match cmd_rx.recv_timeout(wait_timeout) {
            Ok(c) => Some(c),
            Err(mpsc::RecvTimeoutError::Timeout) => None,
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
        };

        let mut pending_cmds = Vec::new();
        if let Some(c) = first_cmd {
            pending_cmds.push(c);
        }
        while let Ok(c) = cmd_rx.try_recv() {
            pending_cmds.push(c);
        }

        for cmd in pending_cmds {
            match cmd {
                EngineCommand::Shutdown => return,
                EngineCommand::Play => {
                    if primary.is_none() {
                        if let Some(track) = queue.current_track().cloned() {
                            match ActiveStream::open(
                                &track,
                                device_sr,
                                device_ch,
                                &eq_config,
                                playback_rate,
                            ) {
                                Ok(s) => primary = Some(s),
                                Err(msg) => {
                                    on_event(AudioEvent::Error { message: msg });
                                    continue;
                                }
                            }
                        }
                    }
                    if primary.is_some() {
                        status = PlaybackStatus::Playing;
                        shared.playing.store(true, Ordering::Release);
                        let (pos, dur) =
                            current_pos_dur(&mut primary, &shared, active_slot, device_sr, playback_rate);
                        emit_state(
                            status,
                            &queue,
                            pos,
                            dur,
                            volume,
                            muted,
                            playback_rate,
                            crossfade_secs,
                            crossfade_curve,
                        );
                    }
                }
                EngineCommand::Pause => {
                    status = PlaybackStatus::Paused;
                    shared.playing.store(false, Ordering::Release);
                    let (pos, dur) =
                        current_pos_dur(&mut primary, &shared, active_slot, device_sr, playback_rate);
                    emit_state(
                        status,
                        &queue,
                        pos,
                        dur,
                        volume,
                        muted,
                        playback_rate,
                        crossfade_secs,
                        crossfade_curve,
                    );
                }
                EngineCommand::TogglePlayPause => {
                    if status == PlaybackStatus::Playing {
                        status = PlaybackStatus::Paused;
                        shared.playing.store(false, Ordering::Release);
                    } else if primary.is_some() || queue.current_track().is_some() {
                        if primary.is_none() {
                            if let Some(track) = queue.current_track().cloned() {
                                if let Ok(s) = ActiveStream::open(
                                    &track,
                                    device_sr,
                                    device_ch,
                                    &eq_config,
                                    playback_rate,
                                ) {
                                    primary = Some(s);
                                }
                            }
                        }
                        if primary.is_some() {
                            status = PlaybackStatus::Playing;
                            shared.playing.store(true, Ordering::Release);
                        }
                    }
                    let (pos, dur) =
                        current_pos_dur(&mut primary, &shared, active_slot, device_sr, playback_rate);
                    emit_state(
                        status,
                        &queue,
                        pos,
                        dur,
                        volume,
                        muted,
                        playback_rate,
                        crossfade_secs,
                        crossfade_curve,
                    );
                }
                EngineCommand::Stop => {
                    status = PlaybackStatus::Stopped;
                    shared.playing.store(false, Ordering::Release);
                    shared.crossfade_active.store(false, Ordering::Release);
                    request_flush_both(&shared);
                    pushed_frames = [0, 0];
                    primary = None;
                    secondary = None;
                    pending_crossfade_total_frames = None;
                    gapless_next = None;
                    gapless_boundary_frames = None;
                    emit_state(
                        status,
                        &queue,
                        0,
                        0,
                        volume,
                        muted,
                        playback_rate,
                        crossfade_secs,
                        crossfade_curve,
                    );
                }
                EngineCommand::SeekMs(ms) => {
                    cancel_transitions(
                        &mut secondary,
                        &mut pending_crossfade_total_frames,
                        &mut gapless_next,
                        &mut gapless_boundary_frames,
                        &shared,
                        active_slot,
                    );
                    pushed_frames[1 - active_slot] = 0;
                    if let Some(stream) = primary.as_mut() {
                        match stream.decoder.seek_ms(ms) {
                            Ok(actual_ms) => {
                                let flush_target = request_flush(&shared, active_slot);
                                pushed_frames[active_slot] = 0;
                                stream.reset_dsp_for_seek(actual_ms, flush_target);
                                let dur = stream.duration_ms;
                                emit_state(
                                    status,
                                    &queue,
                                    actual_ms,
                                    dur,
                                    volume,
                                    muted,
                                    playback_rate,
                                    crossfade_secs,
                                    crossfade_curve,
                                );
                            }
                            Err(e) => on_event(AudioEvent::Error {
                                message: format!("seek failed: {e}"),
                            }),
                        }
                    }
                }
                EngineCommand::Next => {
                    if let Some(track) = queue.advance_next(true).cloned() {
                        load_track_as_primary(
                            &track,
                            &mut primary,
                            &mut secondary,
                            &mut pending_crossfade_total_frames,
                            &mut gapless_next,
                            &mut gapless_boundary_frames,
                            &shared,
                            active_slot,
                            &mut pushed_frames,
                            device_sr,
                            device_ch,
                            &eq_config,
                            playback_rate,
                            &mut status,
                            true,
                            &on_event,
                        );
                        emit_queue(&queue);
                        let (pos, dur) =
                            current_pos_dur(&mut primary, &shared, active_slot, device_sr, playback_rate);
                        emit_state(
                            status,
                            &queue,
                            pos,
                            dur,
                            volume,
                            muted,
                            playback_rate,
                            crossfade_secs,
                            crossfade_curve,
                        );
                    }
                }
                EngineCommand::Prev => {
                    let (pos, _) =
                        current_pos_dur(&mut primary, &shared, active_slot, device_sr, playback_rate);
                    if pos > 3000 {
                        cancel_transitions(
                            &mut secondary,
                            &mut pending_crossfade_total_frames,
                            &mut gapless_next,
                            &mut gapless_boundary_frames,
                            &shared,
                            active_slot,
                        );
                        pushed_frames[1 - active_slot] = 0;
                        if let Some(stream) = primary.as_mut() {
                            if let Ok(actual_ms) = stream.decoder.seek_ms(0) {
                                let flush_target = request_flush(&shared, active_slot);
                                pushed_frames[active_slot] = 0;
                                stream.reset_dsp_for_seek(actual_ms, flush_target);
                            }
                        }
                    } else if let Some(track) = queue.advance_prev().cloned() {
                        let was_playing = status == PlaybackStatus::Playing;
                        load_track_as_primary(
                            &track,
                            &mut primary,
                            &mut secondary,
                            &mut pending_crossfade_total_frames,
                            &mut gapless_next,
                            &mut gapless_boundary_frames,
                            &shared,
                            active_slot,
                            &mut pushed_frames,
                            device_sr,
                            device_ch,
                            &eq_config,
                            playback_rate,
                            &mut status,
                            was_playing,
                            &on_event,
                        );
                        emit_queue(&queue);
                    }
                    let (pos, dur) =
                        current_pos_dur(&mut primary, &shared, active_slot, device_sr, playback_rate);
                    emit_state(
                        status,
                        &queue,
                        pos,
                        dur,
                        volume,
                        muted,
                        playback_rate,
                        crossfade_secs,
                        crossfade_curve,
                    );
                }
                EngineCommand::PlayIndex(index) => {
                    if let Some(track) = queue.set_current_index(index).cloned() {
                        load_track_as_primary(
                            &track,
                            &mut primary,
                            &mut secondary,
                            &mut pending_crossfade_total_frames,
                            &mut gapless_next,
                            &mut gapless_boundary_frames,
                            &shared,
                            active_slot,
                            &mut pushed_frames,
                            device_sr,
                            device_ch,
                            &eq_config,
                            playback_rate,
                            &mut status,
                            true,
                            &on_event,
                        );
                        emit_queue(&queue);
                        let (pos, dur) =
                            current_pos_dur(&mut primary, &shared, active_slot, device_sr, playback_rate);
                        emit_state(
                            status,
                            &queue,
                            pos,
                            dur,
                            volume,
                            muted,
                            playback_rate,
                            crossfade_secs,
                            crossfade_curve,
                        );
                    }
                }
                EngineCommand::SetQueue {
                    tracks,
                    start_index,
                    autoplay,
                } => {
                    queue.set_tracks(tracks, start_index);
                    emit_queue(&queue);
                    if let Some(track) = queue.current_track().cloned() {
                        load_track_as_primary(
                            &track,
                            &mut primary,
                            &mut secondary,
                            &mut pending_crossfade_total_frames,
                            &mut gapless_next,
                            &mut gapless_boundary_frames,
                            &shared,
                            active_slot,
                            &mut pushed_frames,
                            device_sr,
                            device_ch,
                            &eq_config,
                            playback_rate,
                            &mut status,
                            autoplay,
                            &on_event,
                        );
                    } else {
                        status = PlaybackStatus::Stopped;
                        shared.playing.store(false, Ordering::Release);
                        shared.crossfade_active.store(false, Ordering::Release);
                        secondary = None;
                        pending_crossfade_total_frames = None;
                        gapless_next = None;
                        gapless_boundary_frames = None;
                        request_flush_both(&shared);
                        pushed_frames = [0, 0];
                        primary = None;
                    }
                    let (pos, dur) =
                        current_pos_dur(&mut primary, &shared, active_slot, device_sr, playback_rate);
                    emit_state(
                        status,
                        &queue,
                        pos,
                        dur,
                        volume,
                        muted,
                        playback_rate,
                        crossfade_secs,
                        crossfade_curve,
                    );
                }
                EngineCommand::MoveQueueItem { from, to } => {
                    if queue.move_item(from, to) {
                        emit_queue(&queue);
                    }
                }
                EngineCommand::RemoveQueueIndices(indices) => {
                    let prev_idx = queue.current_index();
                    let active_removed = prev_idx
                        .map(|curr| indices.contains(&curr))
                        .unwrap_or(false);
                    if queue.remove_indices(&indices) > 0 {
                        if active_removed {
                            let was_playing = status == PlaybackStatus::Playing;
                            if let Some(next_track) = queue.current_track().cloned() {
                                load_track_as_primary(
                                    &next_track,
                                    &mut primary,
                                    &mut secondary,
                                    &mut pending_crossfade_total_frames,
                                    &mut gapless_next,
                                    &mut gapless_boundary_frames,
                                    &shared,
                                    active_slot,
                                    &mut pushed_frames,
                                    device_sr,
                                    device_ch,
                                    &eq_config,
                                    playback_rate,
                                    &mut status,
                                    was_playing,
                                    &on_event,
                                );
                            } else {
                                status = PlaybackStatus::Stopped;
                                shared.playing.store(false, Ordering::Release);
                                shared.crossfade_active.store(false, Ordering::Release);
                                secondary = None;
                                pending_crossfade_total_frames = None;
                                gapless_next = None;
                                gapless_boundary_frames = None;
                                request_flush_both(&shared);
                                pushed_frames = [0, 0];
                                primary = None;
                            }
                            let (pos, dur) = current_pos_dur(
                                &mut primary,
                                &shared,
                                active_slot,
                                device_sr,
                                playback_rate,
                            );
                            emit_state(
                                status,
                                &queue,
                                pos,
                                dur,
                                volume,
                                muted,
                                playback_rate,
                                crossfade_secs,
                                crossfade_curve,
                            );
                        }
                        emit_queue(&queue);
                    }
                }
                EngineCommand::PlayNext(track) => {
                    let was_empty = queue.is_empty();
                    queue.play_next(track);
                    if was_empty {
                        let _ = queue.set_current_index(0);
                        if let Some(curr) = queue.current_track().cloned() {
                            load_track_as_primary(
                                &curr,
                                &mut primary,
                                &mut secondary,
                                &mut pending_crossfade_total_frames,
                                &mut gapless_next,
                                &mut gapless_boundary_frames,
                                &shared,
                                active_slot,
                                &mut pushed_frames,
                                device_sr,
                                device_ch,
                                &eq_config,
                                playback_rate,
                                &mut status,
                                true,
                                &on_event,
                            );
                            let (pos, dur) = current_pos_dur(
                                &mut primary,
                                &shared,
                                active_slot,
                                device_sr,
                                playback_rate,
                            );
                            emit_state(
                                status,
                                &queue,
                                pos,
                                dur,
                                volume,
                                muted,
                                playback_rate,
                                crossfade_secs,
                                crossfade_curve,
                            );
                        }
                    }
                    emit_queue(&queue);
                }
                EngineCommand::AddToQueue(track) => {
                    let was_empty = queue.is_empty();
                    queue.add_to_queue(track);
                    if was_empty {
                        let _ = queue.set_current_index(0);
                        if let Some(curr) = queue.current_track().cloned() {
                            load_track_as_primary(
                                &curr,
                                &mut primary,
                                &mut secondary,
                                &mut pending_crossfade_total_frames,
                                &mut gapless_next,
                                &mut gapless_boundary_frames,
                                &shared,
                                active_slot,
                                &mut pushed_frames,
                                device_sr,
                                device_ch,
                                &eq_config,
                                playback_rate,
                                &mut status,
                                true,
                                &on_event,
                            );
                            let (pos, dur) = current_pos_dur(
                                &mut primary,
                                &shared,
                                active_slot,
                                device_sr,
                                playback_rate,
                            );
                            emit_state(
                                status,
                                &queue,
                                pos,
                                dur,
                                volume,
                                muted,
                                playback_rate,
                                crossfade_secs,
                                crossfade_curve,
                            );
                        }
                    }
                    emit_queue(&queue);
                }
                EngineCommand::ClearQueue => {
                    queue.clear();
                    status = PlaybackStatus::Stopped;
                    shared.playing.store(false, Ordering::Release);
                    shared.crossfade_active.store(false, Ordering::Release);
                    request_flush_both(&shared);
                    pushed_frames = [0, 0];
                    primary = None;
                    secondary = None;
                    pending_crossfade_total_frames = None;
                    gapless_next = None;
                    gapless_boundary_frames = None;
                    emit_queue(&queue);
                    emit_state(
                        status,
                        &queue,
                        0,
                        0,
                        volume,
                        muted,
                        playback_rate,
                        crossfade_secs,
                        crossfade_curve,
                    );
                }
                EngineCommand::UpdateTrackMetadata(updated) => {
                    if queue.update_track_metadata(&updated) {
                        let (pos, dur) = current_pos_dur(
                            &mut primary,
                            &shared,
                            active_slot,
                            device_sr,
                            playback_rate,
                        );
                        emit_queue(&queue);
                        emit_state(
                            status,
                            &queue,
                            pos,
                            dur,
                            volume,
                            muted,
                            playback_rate,
                            crossfade_secs,
                            crossfade_curve,
                        );
                    }
                }
                EngineCommand::SetRepeatMode(mode) => {
                    queue.set_repeat_mode(mode);
                    emit_queue(&queue);
                }
                EngineCommand::SetShuffled(shuffled) => {
                    queue.set_shuffled(shuffled);
                    emit_queue(&queue);
                }
                EngineCommand::SetVolume(v) => {
                    volume = v.min(100);
                    shared.set_volume_linear(f32::from(volume) / 100.0);
                    let (pos, dur) =
                        current_pos_dur(&mut primary, &shared, active_slot, device_sr, playback_rate);
                    emit_state(
                        status,
                        &queue,
                        pos,
                        dur,
                        volume,
                        muted,
                        playback_rate,
                        crossfade_secs,
                        crossfade_curve,
                    );
                }
                EngineCommand::SetMuted(m) => {
                    muted = m;
                    shared.muted.store(m, Ordering::Release);
                    let (pos, dur) =
                        current_pos_dur(&mut primary, &shared, active_slot, device_sr, playback_rate);
                    emit_state(
                        status,
                        &queue,
                        pos,
                        dur,
                        volume,
                        muted,
                        playback_rate,
                        crossfade_secs,
                        crossfade_curve,
                    );
                }
                EngineCommand::SetPlaybackRate(rate) => {
                    // Flush current media_pos_ms before changing rate so position never jumps.
                    let _ =
                        current_pos_dur(&mut primary, &shared, active_slot, device_sr, playback_rate);
                    playback_rate = rate.clamp(MIN_PLAYBACK_RATE, MAX_PLAYBACK_RATE);
                    if let Some(p) = primary.as_mut() {
                        p.time_stretcher.set_rate(playback_rate);
                    }
                    if let Some(s) = secondary.as_mut() {
                        s.time_stretcher.set_rate(playback_rate);
                    }
                    if let Some(g) = gapless_next.as_mut() {
                        g.time_stretcher.set_rate(playback_rate);
                    }
                    let (pos, dur) =
                        current_pos_dur(&mut primary, &shared, active_slot, device_sr, playback_rate);
                    emit_state(
                        status,
                        &queue,
                        pos,
                        dur,
                        volume,
                        muted,
                        playback_rate,
                        crossfade_secs,
                        crossfade_curve,
                    );
                }
                EngineCommand::SetEqConfig(cfg) => {
                    eq_config = cfg;
                    if let Some(s) = primary.as_mut() {
                        s.eq.apply_config(&eq_config);
                    }
                    if let Some(s) = secondary.as_mut() {
                        s.eq.apply_config(&eq_config);
                    }
                    if let Some(g) = gapless_next.as_mut() {
                        g.eq.apply_config(&eq_config);
                    }
                }
                EngineCommand::ApplyEqPreset(preset) => {
                    eq_config = EqConfig::from_preset(preset);
                    if let Some(s) = primary.as_mut() {
                        s.eq.apply_config(&eq_config);
                    }
                    if let Some(s) = secondary.as_mut() {
                        s.eq.apply_config(&eq_config);
                    }
                    if let Some(g) = gapless_next.as_mut() {
                        g.eq.apply_config(&eq_config);
                    }
                }
                EngineCommand::SetCrossfade {
                    duration_secs,
                    curve,
                } => {
                    crossfade_secs = CrossfadeMath::clamp_duration_secs(duration_secs);
                    crossfade_curve = curve;
                    shared.crossfade_curve.store(
                        match curve {
                            CrossfadeCurve::Linear => 0,
                            CrossfadeCurve::EqualPower => 1,
                        },
                        Ordering::Relaxed,
                    );
                }
            }
        }

        if status == PlaybackStatus::Playing {
            let sec_slot = 1 - active_slot;
            let mut primary_finished = false;
            let active_flush_pending =
                shared.stream_alive.load(Ordering::Acquire) && is_flush_pending(&shared, active_slot);

            if let Some(p) = primary.as_mut() {
                if !active_flush_pending && !p.is_fully_drained() {
                    pushed_frames[active_slot] +=
                        p.fill_producer(&mut prods[active_slot], device_ch, playback_rate) as u64;
                }

                let (pos_ms, dur_ms) =
                    p.update_position_ms(&shared, active_slot, device_sr, playback_rate);

                // Trigger crossfade only when all CrossfadeMath.kt guards pass.
                if !active_flush_pending && secondary.is_none() && gapless_next.is_none() {
                    let xfade_ms = (crossfade_secs * 1000.0) as u64;
                    let next_idx_opt = queue.peek_next_auto();
                    if let Some(eff_ms) = CrossfadeMath::should_trigger(
                        dur_ms,
                        pos_ms,
                        xfade_ms,
                        playback_rate,
                        queue.repeat_mode() == RepeatMode::One,
                        next_idx_opt.is_some(),
                    ) {
                        if let Some(next_track) =
                            next_idx_opt.and_then(|idx| queue.tracks().get(idx)).cloned()
                        {
                            let sec_flush_target = request_flush(&shared, sec_slot);
                            pushed_frames[sec_slot] = 0;
                            if let Ok(mut sec) = ActiveStream::open(
                                &next_track,
                                device_sr,
                                device_ch,
                                &eq_config,
                                playback_rate,
                            ) {
                                sec.min_flush_ack = sec_flush_target;
                                let total_frames =
                                    ((eff_ms as f64 / 1000.0) * f64::from(device_sr)) as u64;
                                pending_crossfade_total_frames = Some(total_frames.max(1));
                                secondary = Some(sec);
                            }
                        }
                    }
                }

                // True gapless lookahead: if primary fully drained and no crossfade is active,
                // pre-open next track and append directly into active slot without flushing.
                if !active_flush_pending
                    && p.is_fully_drained()
                    && secondary.is_none()
                    && gapless_next.is_none()
                {
                    if let Some(next_track) = queue
                        .peek_next_auto()
                        .and_then(|idx| queue.tracks().get(idx))
                        .cloned()
                    {
                        if let Ok(mut next_stream) = ActiveStream::open(
                            &next_track,
                            device_sr,
                            device_ch,
                            &eq_config,
                            playback_rate,
                        ) {
                            gapless_boundary_frames = Some(pushed_frames[active_slot]);
                            next_stream.slot_frame_offset = pushed_frames[active_slot];
                            next_stream.min_flush_ack =
                                shared.flush_ack[active_slot].load(Ordering::Acquire);
                            pushed_frames[active_slot] += next_stream.fill_producer(
                                &mut prods[active_slot],
                                device_ch,
                                playback_rate,
                            ) as u64;
                            gapless_next = Some(next_stream);
                        }
                    }
                }

                if let Some(sec) = secondary.as_mut() {
                    pushed_frames[sec_slot] += fill_and_activate_secondary(
                        sec,
                        &mut prods[sec_slot],
                        &shared,
                        sec_slot,
                        device_ch,
                        playback_rate,
                        &mut pending_crossfade_total_frames,
                    );
                }
                if !active_flush_pending {
                    if let Some(g) = gapless_next.as_mut() {
                        pushed_frames[active_slot] +=
                            g.fill_producer(&mut prods[active_slot], device_ch, playback_rate)
                                as u64;
                    }
                }

                if !active_flush_pending {
                    if let Some(boundary) = gapless_boundary_frames {
                        let played_in_slot =
                            shared.played_frames[active_slot].load(Ordering::Relaxed);
                        if played_in_slot >= boundary {
                            if let Some(g) = gapless_next.take() {
                                gapless_boundary_frames = None;
                                let _ = queue.advance_next(false);
                                primary = Some(g);
                                emit_queue(&queue);
                                let (pos, dur) = current_pos_dur(
                                    &mut primary,
                                    &shared,
                                    active_slot,
                                    device_sr,
                                    playback_rate,
                                );
                                emit_state(
                                    status,
                                    &queue,
                                    pos,
                                    dur,
                                    volume,
                                    muted,
                                    playback_rate,
                                    crossfade_secs,
                                    crossfade_curve,
                                );
                            }
                        }
                    } else {
                        let played_in_slot =
                            shared.played_frames[active_slot].load(Ordering::Relaxed);
                        primary_finished =
                            p.is_fully_drained() && played_in_slot >= pushed_frames[active_slot];
                    }
                }
            }

            if primary_finished {
                if let Some(sec) = secondary.take() {
                    // Dual-slot handoff: atomically switch active_slot to sec_slot,
                    // turn off crossfade, and flush the old outgoing slot. Zero samples dropped!
                    pending_crossfade_total_frames = None;
                    let old_slot = active_slot;
                    active_slot = 1 - active_slot;
                    shared
                        .active_slot
                        .store(active_slot as u8, Ordering::Release);
                    shared.crossfade_active.store(false, Ordering::Release);
                    request_flush(&shared, old_slot);
                    pushed_frames[old_slot] = 0;

                    let _ = queue.advance_next(false);
                    primary = Some(sec);
                    emit_queue(&queue);
                    let (pos, dur) =
                        current_pos_dur(&mut primary, &shared, active_slot, device_sr, playback_rate);
                    emit_state(
                        status,
                        &queue,
                        pos,
                        dur,
                        volume,
                        muted,
                        playback_rate,
                        crossfade_secs,
                        crossfade_curve,
                    );
                } else if let Some(next_track) = queue.advance_next(false).cloned() {
                    load_track_as_primary(
                        &next_track,
                        &mut primary,
                        &mut secondary,
                        &mut pending_crossfade_total_frames,
                        &mut gapless_next,
                        &mut gapless_boundary_frames,
                        &shared,
                        active_slot,
                        &mut pushed_frames,
                        device_sr,
                        device_ch,
                        &eq_config,
                        playback_rate,
                        &mut status,
                        true,
                        &on_event,
                    );
                    emit_queue(&queue);
                    let (pos, dur) =
                        current_pos_dur(&mut primary, &shared, active_slot, device_sr, playback_rate);
                    emit_state(
                        status,
                        &queue,
                        pos,
                        dur,
                        volume,
                        muted,
                        playback_rate,
                        crossfade_secs,
                        crossfade_curve,
                    );
                } else {
                    status = PlaybackStatus::Stopped;
                    shared.playing.store(false, Ordering::Release);
                    shared.crossfade_active.store(false, Ordering::Release);
                    request_flush_both(&shared);
                    pushed_frames = [0, 0];
                    primary = None;
                    secondary = None;
                    pending_crossfade_total_frames = None;
                    gapless_next = None;
                    gapless_boundary_frames = None;
                    emit_state(
                        status,
                        &queue,
                        0,
                        0,
                        volume,
                        muted,
                        playback_rate,
                        crossfade_secs,
                        crossfade_curve,
                    );
                }
            }

            if last_tick.elapsed() >= Duration::from_millis(100) {
                last_tick = Instant::now();
                let (pos, dur) =
                    current_pos_dur(&mut primary, &shared, active_slot, device_sr, playback_rate);
                let track_id = primary.as_ref().map(|p| p.track_id.clone());
                {
                    let mut snap = snapshot.lock().unwrap_or_else(|e| e.into_inner());
                    snap.position_ms = pos;
                    snap.duration_ms = dur;
                }
                on_event(AudioEvent::PlaybackTick {
                    track_id,
                    position_ms: pos,
                    duration_ms: dur,
                });
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn load_track_as_primary(
    track: &TrackRef,
    primary: &mut Option<ActiveStream>,
    secondary: &mut Option<ActiveStream>,
    pending_crossfade_total_frames: &mut Option<u64>,
    gapless_next: &mut Option<ActiveStream>,
    gapless_boundary_frames: &mut Option<u64>,
    shared: &Arc<SharedAudioState>,
    active_slot: usize,
    pushed_frames: &mut [u64; 2],
    device_sr: u32,
    device_ch: usize,
    eq_config: &EqConfig,
    playback_rate: f32,
    status: &mut PlaybackStatus,
    autoplay: bool,
    on_event: &EventCallback,
) {
    shared.crossfade_active.store(false, Ordering::Release);
    *secondary = None;
    *pending_crossfade_total_frames = None;
    *gapless_next = None;
    *gapless_boundary_frames = None;
    let flush_targets = request_flush_both(shared);
    *pushed_frames = [0, 0];
    let active_flush_target = flush_targets[active_slot.min(1)];

    match ActiveStream::open(track, device_sr, device_ch, eq_config, playback_rate) {
        Ok(mut stream) => {
            stream.min_flush_ack = active_flush_target;
            *primary = Some(stream);
            *status = if autoplay {
                PlaybackStatus::Playing
            } else {
                PlaybackStatus::Paused
            };
            shared.playing.store(autoplay, Ordering::Release);
        }
        Err(msg) => {
            *primary = None;
            *status = PlaybackStatus::Stopped;
            shared.playing.store(false, Ordering::Release);
            on_event(AudioEvent::Error { message: msg });
        }
    }
}

fn current_pos_dur(
    primary: &mut Option<ActiveStream>,
    shared: &SharedAudioState,
    active_slot: usize,
    device_sr: u32,
    playback_rate: f32,
) -> (u64, u64) {
    match primary.as_mut() {
        Some(p) => p.update_position_ms(shared, active_slot, device_sr, playback_rate),
        None => (0, 0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::File;
    use std::io::Write;
    use std::path::PathBuf;

    fn write_test_wav(path: &PathBuf, sample_rate: u32, channels: u16, duration_ms: u64) {
        let num_frames = (sample_rate as u64 * duration_ms / 1000) as u32;
        let bits_per_sample: u16 = 16;
        let byte_rate = sample_rate * u32::from(channels) * u32::from(bits_per_sample / 8);
        let block_align = channels * (bits_per_sample / 8);
        let data_size = num_frames * u32::from(block_align);
        let riff_size = 36 + data_size;

        let mut file = File::create(path).expect("create temp wav");
        file.write_all(b"RIFF").unwrap();
        file.write_all(&riff_size.to_le_bytes()).unwrap();
        file.write_all(b"WAVE").unwrap();
        file.write_all(b"fmt ").unwrap();
        file.write_all(&16u32.to_le_bytes()).unwrap();
        file.write_all(&1u16.to_le_bytes()).unwrap(); // PCM
        file.write_all(&channels.to_le_bytes()).unwrap();
        file.write_all(&sample_rate.to_le_bytes()).unwrap();
        file.write_all(&byte_rate.to_le_bytes()).unwrap();
        file.write_all(&block_align.to_le_bytes()).unwrap();
        file.write_all(&bits_per_sample.to_le_bytes()).unwrap();
        file.write_all(b"data").unwrap();
        file.write_all(&data_size.to_le_bytes()).unwrap();

        for frame in 0..num_frames {
            let t = frame as f32 / sample_rate as f32;
            let sample = (t * 440.0 * std::f32::consts::TAU).sin() * 0.25;
            let pcm = (sample * i16::MAX as f32) as i16;
            for _ in 0..channels {
                file.write_all(&pcm.to_le_bytes()).unwrap();
            }
        }
        file.flush().unwrap();
    }

    #[test]
    fn test_wav_decode_seek_and_audio_engine_lifecycle() {
        let wav_path = std::env::temp_dir().join(format!(
            "umimuko_engine_test_{}.wav",
            std::process::id()
        ));
        write_test_wav(&wav_path, 44100, 2, 500);

        let mut dec = AudioDecoder::open(&wav_path).expect("open wav");
        assert_eq!(dec.sample_rate(), 44100);
        assert_eq!(dec.channels(), 2);
        assert!(dec.duration_ms() >= 450);

        let mut samples = Vec::new();
        let count = dec.next_interleaved_samples(&mut samples).expect("decode wav");
        assert!(count > 0);
        let seeked_ms = dec.seek_ms(200).expect("seek wav");
        assert!(seeked_ms <= 500);

        let events = Arc::new(Mutex::new(Vec::<AudioEvent>::new()));
        let events_cb = Arc::clone(&events);
        match AudioEngine::new(Arc::new(move |ev| {
            if let Ok(mut guard) = events_cb.lock() {
                guard.push(ev);
            }
        })) {
            Ok(engine) => {
                fn wait_for_status(
                    engine: &AudioEngine,
                    expected: PlaybackStatus,
                ) -> EngineSnapshot {
                    let deadline = std::time::Instant::now() + Duration::from_secs(2);
                    loop {
                        let snap = engine.snapshot();
                        if snap.status == expected || std::time::Instant::now() >= deadline {
                            assert_eq!(snap.status, expected);
                            return snap;
                        }
                        thread::sleep(Duration::from_millis(10));
                    }
                }

                let track = TrackRef {
                    id: "test-wav-1".to_string(),
                    path: wav_path.to_string_lossy().to_string(),
                    title: "Test Tone".to_string(),
                    artist: "Umimuko".to_string(),
                    album: "Tests".to_string(),
                    duration_ms: 500,
                    artwork_path: None,
                };
                engine.set_queue(vec![track], Some(0), true);
                let snap_playing = wait_for_status(&engine, PlaybackStatus::Playing);
                assert_eq!(snap_playing.volume, DEFAULT_VOLUME);

                engine.seek_ms(150);
                thread::sleep(Duration::from_millis(40));

                engine.pause();
                wait_for_status(&engine, PlaybackStatus::Paused);

                engine.play();
                wait_for_status(&engine, PlaybackStatus::Playing);

                engine.stop();
                wait_for_status(&engine, PlaybackStatus::Stopped);
            }
            Err(EngineError::NoOutputDevice | EngineError::Device(_)) => {}
            Err(other) => panic!("unexpected AudioEngine::new error: {other}"),
        }

        let _ = std::fs::remove_file(&wav_path);
    }

    #[test]
    fn test_wav_decoder_mono_and_seek_clamping_and_missing_file() {
        let wav_path = std::env::temp_dir().join(format!(
            "umimuko_mono_test_{}.wav",
            std::process::id()
        ));
        write_test_wav(&wav_path, 48000, 1, 300);

        let mut dec = AudioDecoder::open(&wav_path).expect("open mono wav");
        assert_eq!(dec.sample_rate(), 48000);
        assert_eq!(dec.channels(), 1);
        assert_eq!(dec.seek_ms(0).unwrap(), 0);
        let clamped = dec.seek_ms(999_999).unwrap();
        assert!(clamped <= 400);

        let missing = std::env::temp_dir().join("umimuko_nonexistent_audio.wav");
        assert!(AudioDecoder::open(&missing).is_err());

        let _ = std::fs::remove_file(&wav_path);
    }

    #[test]
    fn test_crossfade_curve_and_gain_ramp_constants() {
        assert_eq!(DEFAULT_VOLUME, 80);
        let (a0, b0) = crate::audio::dsp::CrossfadeMath::gains(
            crate::audio::dsp::CrossfadeCurve::EqualPower,
            0.0,
        );
        assert!((a0 - 1.0).abs() < 1e-5 && b0.abs() < 1e-5);
        let (a1, b1) = crate::audio::dsp::CrossfadeMath::gains(
            crate::audio::dsp::CrossfadeCurve::EqualPower,
            1.0,
        );
        assert!(a1.abs() < 1e-5 && (b1 - 1.0).abs() < 1e-5);
    }

    #[test]
    fn test_resampler_small_ringbuf_drops_zero_frames() {
        let wav_path = std::env::temp_dir().join(format!(
            "umimuko_resample_ringbuf_{}.wav",
            std::process::id()
        ));
        write_test_wav(&wav_path, 44100, 2, 500);

        let track = TrackRef {
            id: "test-resample-1".to_string(),
            path: wav_path.to_string_lossy().to_string(),
            title: "Resample Test".to_string(),
            artist: "Umimuko".to_string(),
            album: "Tests".to_string(),
            duration_ms: 500,
            artwork_path: None,
        };

        let mut stream = ActiveStream::open(&track, 48000, 2, &EqConfig::default(), 1.0)
            .expect("open 44.1k wav for 48k output");
        let rb = HeapRb::<f32>::new(512 * 2);
        let (mut prod, mut cons) = rb.split();

        let mut total_popped_samples = 0usize;
        let mut pop_buf = vec![0.0_f32; 480 * 2];
        for _ in 0..200 {
            stream.fill_producer(&mut prod, 2, 1.0);
            let popped = cons.pop_slice(&mut pop_buf);
            total_popped_samples += popped;
            if stream.is_fully_drained() && cons.is_empty() {
                break;
            }
        }
        let popped_frames = total_popped_samples / 2;
        assert!(
            (22_800..=25_200).contains(&popped_frames),
            "expected ~24000 frames (500ms @ 48kHz), got {popped_frames}"
        );

        let _ = std::fs::remove_file(&wav_path);
    }

    #[test]
    fn test_fill_producer_caps_lookahead_for_low_latency_speed_changes() {
        let wav_path = std::env::temp_dir().join(format!(
            "umimuko_low_latency_lookahead_{}.wav",
            std::process::id()
        ));
        write_test_wav(&wav_path, 48000, 2, 1500);

        let track = TrackRef {
            id: "test-lookahead-1".to_string(),
            path: wav_path.to_string_lossy().to_string(),
            title: "Lookahead Test".to_string(),
            artist: "Umimuko".to_string(),
            album: "Tests".to_string(),
            duration_ms: 1500,
            artwork_path: None,
        };

        let mut stream = ActiveStream::open(&track, 48000, 2, &EqConfig::default(), 1.0)
            .expect("open 48k wav");
        // Large 1-second ring buffer (96,000 samples)
        let rb = HeapRb::<f32>::new(48000 * 2);
        let (mut prod, _cons) = rb.split();

        for _ in 0..10 {
            stream.fill_producer(&mut prod, 2, 1.0);
        }
        // Occupied frames must remain capped at ~75ms (3,600 frames = 7,200 samples), not 48,000 frames!
        let occupied_frames = prod.occupied_len() / 2;
        assert!(
            occupied_frames <= 4800,
            "expected low-latency lookahead <= 100ms (4800 frames), got {occupied_frames}"
        );
        assert!(occupied_frames >= 2000);

        let _ = std::fs::remove_file(&wav_path);
    }

    #[test]
    fn test_update_position_ignores_stale_played_frames_until_flush_ack() {
        let wav_path = std::env::temp_dir().join(format!(
            "umimuko_stale_flush_{}.wav",
            std::process::id()
        ));
        write_test_wav(&wav_path, 48000, 2, 1000);

        let track = TrackRef {
            id: "test-stale-flush-1".to_string(),
            path: wav_path.to_string_lossy().to_string(),
            title: "Stale Flush Test".to_string(),
            artist: "Umimuko".to_string(),
            album: "Tests".to_string(),
            duration_ms: 1000,
            artwork_path: None,
        };

        let shared = SharedAudioState::new();
        // Simulate previous finished track leaving stale played_frames before callback flushes.
        shared.played_frames[0].store(480_000, Ordering::Relaxed);
        shared.flush_req[0].store(1, Ordering::Release);
        shared.flush_ack[0].store(0, Ordering::Release);

        let mut stream = ActiveStream::open(&track, 48000, 2, &EqConfig::default(), 1.0)
            .expect("open 48k wav");
        stream.min_flush_ack = 1;

        // Before flush_ack catches up, position must stay at 0 (never jump to duration_ms).
        let (pos_pending, dur_pending) = stream.update_position_ms(&shared, 0, 48000, 1.0);
        assert_eq!(pos_pending, 0);
        assert!(dur_pending >= 900);

        // Once callback flushes and acknowledges generation 1, frames count normally from 0.
        shared.played_frames[0].store(0, Ordering::Relaxed);
        shared.flush_ack[0].store(1, Ordering::Release);
        let (pos_after_flush, _) = stream.update_position_ms(&shared, 0, 48000, 1.0);
        assert_eq!(pos_after_flush, 0);

        shared.played_frames[0].store(24_000, Ordering::Relaxed); // 500ms @ 48kHz
        let (pos_mid, _) = stream.update_position_ms(&shared, 0, 48000, 1.0);
        assert_eq!(pos_mid, 500);

        let _ = std::fs::remove_file(&wav_path);
    }

    #[test]
    fn test_request_flush_both_when_stream_not_alive() {
        let shared = SharedAudioState::new();
        shared.played_frames[0].store(12_345, Ordering::Relaxed);
        shared.played_frames[1].store(67_890, Ordering::Relaxed);

        let targets = request_flush_both(&shared);
        assert_eq!(targets, [1, 1]);
        assert_eq!(shared.flush_req[0].load(Ordering::Acquire), 1);
        assert_eq!(shared.flush_req[1].load(Ordering::Acquire), 1);
        assert_eq!(shared.flush_ack[0].load(Ordering::Acquire), 1);
        assert_eq!(shared.flush_ack[1].load(Ordering::Acquire), 1);
        assert_eq!(shared.played_frames[0].load(Ordering::Relaxed), 0);
        assert_eq!(shared.played_frames[1].load(Ordering::Relaxed), 0);
        assert!(!is_flush_pending(&shared, 0));
        assert!(!is_flush_pending(&shared, 1));

        let next_targets = request_flush_both(&shared);
        assert_eq!(next_targets, [2, 2]);
        assert_eq!(shared.flush_ack[0].load(Ordering::Acquire), 2);
        assert_eq!(shared.flush_ack[1].load(Ordering::Acquire), 2);
    }

    #[test]
    fn test_request_flush_both_increments_and_waits_in_parallel() {
        let shared = Arc::new(SharedAudioState::new());
        shared.stream_alive.store(true, Ordering::Release);
        shared.played_frames[0].store(1_000, Ordering::Relaxed);
        shared.played_frames[1].store(2_000, Ordering::Relaxed);

        let ack_shared = Arc::clone(&shared);
        let ack_thread = thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(2);
            loop {
                if ack_shared.flush_req[0].load(Ordering::Acquire) == 1
                    && ack_shared.flush_req[1].load(Ordering::Acquire) == 1
                {
                    ack_shared.played_frames[1].store(0, Ordering::Relaxed);
                    ack_shared.flush_ack[1].store(1, Ordering::Release);
                    ack_shared.played_frames[0].store(0, Ordering::Relaxed);
                    ack_shared.flush_ack[0].store(1, Ordering::Release);
                    return true;
                }
                if Instant::now() >= deadline {
                    return false;
                }
                thread::sleep(Duration::from_millis(1));
            }
        });

        let targets = request_flush_both(&shared);
        assert!(ack_thread.join().expect("ack thread joined"));
        assert_eq!(targets, [1, 1]);
        assert_eq!(shared.flush_ack[0].load(Ordering::Acquire), 1);
        assert_eq!(shared.flush_ack[1].load(Ordering::Acquire), 1);
        assert_eq!(shared.played_frames[0].load(Ordering::Relaxed), 0);
        assert_eq!(shared.played_frames[1].load(Ordering::Relaxed), 0);
    }

    #[test]
    fn test_request_flush_both_shares_single_timeout_deadline() {
        let shared = SharedAudioState::new();
        shared.stream_alive.store(true, Ordering::Release);

        let start = Instant::now();
        let targets = request_flush_both(&shared);
        let elapsed = start.elapsed();

        assert_eq!(targets, [1, 1]);
        assert!(is_flush_pending(&shared, 0));
        assert!(is_flush_pending(&shared, 1));
        assert!(
            elapsed < FLUSH_TIMEOUT * 2 - Duration::from_millis(20),
            "expected single shared flush timeout, elapsed {elapsed:?}"
        );
    }

    #[test]
    fn test_crossfade_defers_fill_and_activation_until_sec_flush_acked() {
        let wav_path = std::env::temp_dir().join(format!(
            "umimuko_xfade_defer_{}.wav",
            std::process::id()
        ));
        write_test_wav(&wav_path, 48000, 2, 500);

        let track = TrackRef {
            id: "test-xfade-defer-1".to_string(),
            path: wav_path.to_string_lossy().to_string(),
            title: "Crossfade Defer Test".to_string(),
            artist: "Umimuko".to_string(),
            album: "Tests".to_string(),
            duration_ms: 500,
            artwork_path: None,
        };

        let shared = SharedAudioState::new();
        shared.stream_alive.store(true, Ordering::Release);
        let rb = HeapRb::<f32>::new(48000 * 2);
        let (mut prod, _cons) = rb.split();

        let mut sec = ActiveStream::open(&track, 48000, 2, &EqConfig::default(), 1.0)
            .expect("open 48k wav");
        sec.min_flush_ack = 1;
        let mut pending_total = Some(24_000);

        // Case 1: flush_ack has not reached min_flush_ack yet (even if req == ack == 0).
        let pushed_before_req = fill_and_activate_secondary(
            &mut sec,
            &mut prod,
            &shared,
            1,
            2,
            1.0,
            &mut pending_total,
        );
        assert_eq!(pushed_before_req, 0);
        assert_eq!(prod.occupied_len(), 0);
        assert!(!shared.crossfade_active.load(Ordering::Acquire));
        assert_eq!(pending_total, Some(24_000));

        // Case 2: flush timed out (req = 1, ack = 0).
        shared.flush_req[1].store(1, Ordering::Release);
        let pushed_pending = fill_and_activate_secondary(
            &mut sec,
            &mut prod,
            &shared,
            1,
            2,
            1.0,
            &mut pending_total,
        );
        assert_eq!(pushed_pending, 0);
        assert_eq!(prod.occupied_len(), 0);
        assert!(!shared.crossfade_active.load(Ordering::Acquire));
        assert_eq!(pending_total, Some(24_000));

        // Case 3: ack reached min_flush_ack (1), but a newer flush (2) is still pending.
        shared.flush_req[1].store(2, Ordering::Release);
        shared.flush_ack[1].store(1, Ordering::Release);
        let pushed_newer_pending = fill_and_activate_secondary(
            &mut sec,
            &mut prod,
            &shared,
            1,
            2,
            1.0,
            &mut pending_total,
        );
        assert_eq!(pushed_newer_pending, 0);
        assert_eq!(prod.occupied_len(), 0);
        assert!(!shared.crossfade_active.load(Ordering::Acquire));
        assert_eq!(pending_total, Some(24_000));

        // Case 4: callback acknowledges latest flush (req == ack == 2 >= min_flush_ack).
        shared.flush_ack[1].store(2, Ordering::Release);
        let pushed_ready = fill_and_activate_secondary(
            &mut sec,
            &mut prod,
            &shared,
            1,
            2,
            1.0,
            &mut pending_total,
        );
        assert!(pushed_ready > 0);
        assert!(prod.occupied_len() > 0);
        assert!(shared.crossfade_active.load(Ordering::Acquire));
        assert_eq!(shared.crossfade_total_frames.load(Ordering::Relaxed), 24_000);
        assert_eq!(shared.crossfade_pos_frames.load(Ordering::Relaxed), 0);
        assert!(pending_total.is_none());

        let _ = std::fs::remove_file(&wav_path);
    }
}
