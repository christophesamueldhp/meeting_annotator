use std::borrow::Cow;
use std::fs::{File, OpenOptions};
use std::io::{BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Sender, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use annotator_core::audio::{SAMPLE_RATE, StreamResampler};
use anyhow::{Context, Result, anyhow, bail};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use hound::{SampleFormat, WavSpec, WavWriter};
use serde::Serialize;

use crate::lock;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Track {
    Mic,
    System,
}

impl Track {
    fn name(self) -> &'static str {
        match self {
            Track::Mic => "Microphone",
            Track::System => "System audio",
        }
    }
}

const CLOCK_TRANSITION: u64 = 1;
const CLOCK_PAUSED: u64 = 2;

pub struct ActiveClock {
    started_at: Instant,
    control: Mutex<ClockState>,
    generation: AtomicU64,
    paused_total_ns: AtomicU64,
    resumed_at_ns: AtomicU64,
}

struct ClockState {
    started_at: Instant,
    paused_at: Option<Instant>,
    paused_total: Duration,
}

impl ClockState {
    fn elapsed_at(&self, now: Instant) -> Duration {
        self.paused_at
            .unwrap_or(now)
            .saturating_duration_since(self.started_at)
            .saturating_sub(self.paused_total)
    }
}

impl ActiveClock {
    pub fn new(started_at: Instant) -> Self {
        Self {
            started_at,
            control: Mutex::new(ClockState {
                started_at,
                paused_at: None,
                paused_total: Duration::ZERO,
            }),
            generation: AtomicU64::new(0),
            paused_total_ns: AtomicU64::new(0),
            resumed_at_ns: AtomicU64::new(0),
        }
    }

    pub fn is_paused(&self) -> bool {
        lock(&self.control).paused_at.is_some()
    }

    pub fn pause(&self) -> f64 {
        self.pause_at(Instant::now).as_secs_f64()
    }

    fn pause_at(&self, now: impl FnOnce() -> Instant) -> Duration {
        let mut state = lock(&self.control);
        if let Some(paused_at) = state.paused_at {
            return state.elapsed_at(paused_at);
        }
        self.generation.fetch_add(1, Ordering::SeqCst);
        let now = now();
        state.paused_at = Some(now);
        self.generation.fetch_add(1, Ordering::SeqCst);
        state.elapsed_at(now)
    }

    pub fn resume(&self) -> f64 {
        self.resume_at(Instant::now).as_secs_f64()
    }

    fn resume_at(&self, now: impl FnOnce() -> Instant) -> Duration {
        let mut state = lock(&self.control);
        let Some(paused_at) = state.paused_at else {
            return state.elapsed_at(now());
        };
        self.generation.fetch_add(1, Ordering::SeqCst);
        let now = now();
        state.paused_at = None;
        state.paused_total += now.saturating_duration_since(paused_at);
        self.paused_total_ns
            .store(nanos(state.paused_total), Ordering::SeqCst);
        self.resumed_at_ns.store(
            nanos(now.saturating_duration_since(self.started_at)),
            Ordering::SeqCst,
        );
        self.generation.fetch_add(1, Ordering::SeqCst);
        state.elapsed_at(now)
    }

    pub fn active_elapsed(&self) -> Duration {
        lock(&self.control).elapsed_at(Instant::now())
    }

    fn position_at(&self, now: impl FnOnce() -> Instant) -> Option<CapturePosition> {
        let generation = self.generation.load(Ordering::SeqCst);
        if generation & (CLOCK_TRANSITION | CLOCK_PAUSED) != 0 {
            return None;
        }
        let paused = Duration::from_nanos(self.paused_total_ns.load(Ordering::SeqCst));
        let resume = Duration::from_nanos(self.resumed_at_ns.load(Ordering::SeqCst));
        let now = now().saturating_duration_since(self.started_at);
        if self.generation.load(Ordering::SeqCst) != generation {
            return None;
        }
        Some(CapturePosition {
            elapsed: now.saturating_sub(paused),
            resumed_at: (generation != 0).then(|| self.started_at + resume),
            since_resume: now.saturating_sub(resume),
            dropped: 0,
        })
    }
}

fn nanos(duration: Duration) -> u64 {
    duration.as_nanos().try_into().unwrap_or(u64::MAX)
}

#[derive(Clone, Copy)]
struct CapturePosition {
    elapsed: Duration,
    resumed_at: Option<Instant>,
    since_resume: Duration,
    dropped: u64,
}

pub(crate) struct DraftAudio {
    pub start_frame: u64,
    pub resumed_at: Option<Instant>,
    pub pcm: Vec<f32>,
}

struct WavSink {
    writer: WavWriter<BufWriter<File>>,
    resampler: StreamResampler,
    input_rate: u32,
    unflushed: usize,
    written: u64,
    needs_align: bool,
    last_elapsed: Option<Duration>,
    has_sound: Arc<AtomicBool>,
    has_sound_local: bool,
    resumed_at: Option<Instant>,
    live: Option<Sender<DraftAudio>>,
    scratch: Vec<f32>,
}

impl WavSink {
    pub fn create(path: &Path, input_rate: u32) -> Result<Self> {
        let spec = WavSpec {
            channels: 1,
            sample_rate: SAMPLE_RATE,
            bits_per_sample: 16,
            sample_format: SampleFormat::Int,
        };
        let mut writer = WavWriter::create(path, spec)?;
        writer.flush()?; // leaves a valid (empty) WAV header on disk right away
        Ok(Self {
            writer,
            resampler: StreamResampler::new(input_rate)?,
            input_rate,
            unflushed: 0,
            written: 0,
            needs_align: true,
            last_elapsed: None,
            has_sound: Arc::new(AtomicBool::new(false)),
            has_sound_local: false,
            resumed_at: None,
            live: None,
            scratch: Vec::new(),
        })
    }

    pub fn with_live(mut self, live: Sender<DraftAudio>) -> Self {
        self.live = Some(live);
        self
    }

    fn align(&mut self, position: CapturePosition, frames: usize, input_rate: u32) -> Result<()> {
        let chunk_seconds = frames as f64 / f64::from(input_rate);
        let missed_audio = self.last_elapsed.is_some_and(|previous| {
            position.elapsed.saturating_sub(previous).as_secs_f64() > chunk_seconds + 0.08
        });
        if input_rate != self.input_rate
            || self.resumed_at != position.resumed_at
            || missed_audio
            || self.needs_align && self.last_elapsed.is_some()
        {
            let next = StreamResampler::new(input_rate)?;
            let tail = std::mem::replace(&mut self.resampler, next).finish()?;
            self.append_live(tail)?;
            self.input_rate = input_rate;
            self.resumed_at = position.resumed_at;
            self.needs_align = true;
        }
        self.last_elapsed = Some(position.elapsed);
        if self.needs_align {
            let start_seconds = (position.elapsed.as_secs_f64() - chunk_seconds).max(0.0);
            let expected = (start_seconds * f64::from(SAMPLE_RATE)).round() as u64;
            let pad = expected.saturating_sub(self.written);
            for _ in 0..pad / u64::from(SAMPLE_RATE) {
                self.append_live(vec![0.0; SAMPLE_RATE as usize])?;
            }
            self.append_live(vec![0.0; (pad % u64::from(SAMPLE_RATE)) as usize])?;
            self.needs_align = false;
        }
        Ok(())
    }

    pub fn write(&mut self, mono: &[f32]) -> Result<()> {
        if self.live.is_some() {
            let pcm = self.resampler.push(mono)?;
            return self.append_live(pcm);
        }
        let mut scratch = std::mem::take(&mut self.scratch);
        scratch.clear();
        let res = self
            .resampler
            .push_into(mono, &mut scratch)
            .map_err(Into::into)
            .and_then(|()| self.append(&scratch));
        self.scratch = scratch;
        res
    }

    fn append_live(&mut self, pcm: Vec<f32>) -> Result<()> {
        if pcm.is_empty() {
            return Ok(());
        }
        let start_frame = self.written;
        self.append(&pcm)?;
        if let Some(live) = &self.live {
            let _ = live.send(DraftAudio {
                start_frame,
                resumed_at: self.resumed_at,
                pcm,
            });
        }
        Ok(())
    }

    fn append(&mut self, pcm: &[f32]) -> Result<()> {
        for &s in pcm {
            let sample = to_i16(s);
            self.writer.write_sample(sample)?;
            if sample != 0 && !self.has_sound_local {
                self.has_sound_local = true;
                self.has_sound.store(true, Ordering::Relaxed);
            }
        }
        self.written += pcm.len() as u64;
        self.unflushed += pcm.len();
        if self.unflushed >= SAMPLE_RATE as usize {
            self.writer.flush()?;
            self.unflushed = 0;
        }
        Ok(())
    }

    pub fn finish(mut self) -> Result<f64> {
        let replacement = StreamResampler::new(SAMPLE_RATE)?;
        let tail = std::mem::replace(&mut self.resampler, replacement).finish()?;
        self.append(&tail)?;
        self.writer.finalize()?;
        Ok(self.written as f64 / f64::from(SAMPLE_RATE))
    }
}

fn to_i16(s: f32) -> i16 {
    (s.clamp(-1.0, 1.0) * 32767.0) as i16
}

pub fn has_sound(path: &Path) -> bool {
    hound::WavReader::open(path)
        .is_ok_and(|r| r.into_samples::<i16>().any(|s| s.is_ok_and(|s| s != 0)))
}

pub fn recover(path: &Path) -> Result<f64> {
    let mut file = OpenOptions::new().read(true).write(true).open(path)?;
    let mut head = vec![0u8; 4096];
    let n = file.read(&mut head)?;
    head.truncate(n);
    if n < 12 || &head[0..4] != b"RIFF" || &head[8..12] != b"WAVE" {
        bail!("{} is not a WAV file", path.display());
    }
    let mut pos = 12usize;
    let data_start = loop {
        if pos.saturating_add(8) > head.len() {
            bail!("{} has no audio data", path.display());
        }
        let size = u32::from_le_bytes(head[pos + 4..pos + 8].try_into()?) as usize;
        if &head[pos..pos + 4] == b"data" {
            break (pos + 8) as u64;
        }
        pos = pos
            .checked_add(8)
            .and_then(|pos| pos.checked_add(size))
            .and_then(|pos| pos.checked_add(size & 1))
            .context("WAV chunk size overflow")?;
    };
    let data_len = file
        .metadata()?
        .len()
        .checked_sub(data_start)
        .context("Invalid WAV data offset")?
        & !1;
    let length = data_start
        .checked_add(data_len)
        .context("WAV size overflow")?;
    let riff_len = u32::try_from(length - 8)?;
    let data_len = u32::try_from(data_len)?;
    file.set_len(length)?;
    file.seek(SeekFrom::Start(4))?;
    file.write_all(&riff_len.to_le_bytes())?;
    file.seek(SeekFrom::Start(data_start - 4))?;
    file.write_all(&data_len.to_le_bytes())?;
    file.sync_all()?;
    Ok(f64::from(data_len) / 2.0 / f64::from(SAMPLE_RATE))
}

pub fn downmix(interleaved: &[f32], channels: usize) -> Cow<'_, [f32]> {
    if channels <= 1 {
        return Cow::Borrowed(interleaved);
    }
    Cow::Owned(
        interleaved
            .chunks_exact(channels)
            .map(|frame| frame.iter().sum::<f32>() / channels as f32)
            .collect(),
    )
}

pub fn rms(pcm: &[f32]) -> f32 {
    if pcm.is_empty() {
        return 0.0;
    }
    let sum_sq: f32 = pcm
        .iter()
        .copied()
        .filter_map(|s| {
            let sq = s * s;
            (s.is_finite() && sq.is_finite()).then_some(sq)
        })
        .sum();
    (sum_sq / pcm.len() as f32).sqrt()
}

pub fn mix(a: &Path, b: &Path, out: &Path) -> Result<()> {
    let mut ra = hound::WavReader::open(a)?;
    let mut rb = hound::WavReader::open(b)?;
    anyhow::ensure!(
        ra.spec() == rb.spec(),
        "Audio tracks have different formats."
    );
    let (write, mut file) = crate::library::AtomicWrite::create(out)?;
    let mut writer = WavWriter::new(BufWriter::new(&mut file), ra.spec())?;
    let mut sa = ra.samples::<i16>();
    let mut sb = rb.samples::<i16>();
    loop {
        let x = sa.next().transpose()?;
        let y = sb.next().transpose()?;
        if x.is_none() && y.is_none() {
            break;
        }
        let (x, y) = (x.unwrap_or(0), y.unwrap_or(0));
        let sum = f32::from(x) + f32::from(y);
        let sample = if x == 0 || y == 0 {
            sum as i16
        } else {
            const KNEE: f32 = 29_000.0;
            const HEADROOM: f32 = 3_767.0;
            let excess = (sum.abs() - KNEE).max(0.0);
            let compressed = sum.abs().min(KNEE) + HEADROOM * (1.0 - (-excess / HEADROOM).exp());
            (sum.signum() * compressed).round() as i16
        };
        writer.write_sample(sample)?;
    }
    writer.finalize()?;
    file.sync_all()?;
    drop(file);
    write.commit()
}

const PERMISSION_DENIED: &str = "microphone-permission-denied";
pub(crate) const SYSTEM_PERMISSION_DENIED: &str = "system-audio-permission-denied";
const MIC_SILENT: &str = "microphone-silent";

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Problem {
    MicBlocked,
    SystemBlocked,
    /// The recording goes on.
    MicSilent,
    Other {
        message: String,
    },
}

impl Problem {
    pub fn from_message(message: &str) -> Self {
        match message {
            PERMISSION_DENIED => Self::MicBlocked,
            SYSTEM_PERMISSION_DENIED => Self::SystemBlocked,
            MIC_SILENT => Self::MicSilent,
            other => Self::Other {
                message: other.to_string(),
            },
        }
    }
}
const LEVEL_INTERVAL: Duration = Duration::from_millis(100);
const MIC_SILENCE_CHECK: Duration = Duration::from_secs(2);
const CAPTURE_QUEUE_CAPACITY: usize = 512;
const RECYCLE_POOL_CAPACITY: usize = 32;
const RECYCLE_BUFFER_CAPACITY: usize = 4_096;
const MAX_RECYCLED_CAPACITY: usize = 65_536;

struct BufferPool {
    tx: SyncSender<Vec<f32>>,
    rx: Mutex<mpsc::Receiver<Vec<f32>>>,
}

impl BufferPool {
    fn new() -> Arc<Self> {
        let (tx, rx) = mpsc::sync_channel(RECYCLE_POOL_CAPACITY);
        for _ in 0..RECYCLE_POOL_CAPACITY {
            let _ = tx.try_send(Vec::with_capacity(RECYCLE_BUFFER_CAPACITY));
        }
        Arc::new(Self {
            tx,
            rx: Mutex::new(rx),
        })
    }

    fn take(&self) -> Vec<f32> {
        self.rx
            .try_lock()
            .ok()
            .and_then(|rx| rx.try_recv().ok())
            .unwrap_or_default()
    }

    fn recycle(&self, mut buf: Vec<f32>) {
        if buf.capacity() > 0 && buf.capacity() <= MAX_RECYCLED_CAPACITY {
            buf.clear();
            let _ = self.tx.try_send(buf);
        }
    }
}

enum Msg {
    Audio {
        position: CapturePosition,
        sample_rate: u32,
        samples: Vec<f32>,
    },
    Error(String),
    Xrun,
}

pub(crate) struct AudioInput {
    tx: SyncSender<Msg>,
    clock: Arc<ActiveClock>,
    dropped: Arc<AtomicU64>,
    pool: Arc<BufferPool>,
}

impl AudioInput {
    pub fn send(&self, sample_rate: u32, fill: impl FnOnce(&mut Vec<f32>)) {
        self.send_at(sample_rate, Instant::now, fill);
    }

    fn send_at(
        &self,
        sample_rate: u32,
        now: impl FnOnce() -> Instant,
        fill: impl FnOnce(&mut Vec<f32>),
    ) {
        if let Some(mut position) = self.clock.position_at(now) {
            let mut samples = self.pool.take();
            samples.clear();
            fill(&mut samples);
            position.dropped = self.dropped.load(Ordering::Relaxed);
            if samples.is_empty() {
                self.pool.recycle(samples);
            } else if let Err(TrySendError::Full(Msg::Audio { samples, .. })) =
                self.tx.try_send(Msg::Audio {
                    position,
                    sample_rate,
                    samples,
                })
            {
                self.dropped.fetch_add(1, Ordering::Relaxed);
                self.pool.recycle(samples);
            }
        }
    }
}

#[derive(Debug, Serialize)]
pub struct AudioDeviceInfo {
    pub name: String,
    pub is_default: bool,
    pub supports_input: bool,
}

#[derive(Debug, Serialize)]
pub struct AudioDevices {
    pub inputs: Vec<AudioDeviceInfo>,
    pub outputs: Vec<AudioDeviceInfo>,
}

pub fn list_audio_devices() -> Result<AudioDevices> {
    let host = cpal::default_host();
    Ok(AudioDevices {
        inputs: describe_devices(host.input_devices()?, host.default_input_device()),
        outputs: describe_devices(host.output_devices()?, host.default_output_device()),
    })
}

fn describe_devices(
    devices: impl Iterator<Item = cpal::Device>,
    default: Option<cpal::Device>,
) -> Vec<AudioDeviceInfo> {
    let default_id = default.and_then(|device| device.id().ok());
    devices
        .filter_map(|device| {
            Some(AudioDeviceInfo {
                name: device.description().ok()?.name().into(),
                is_default: default_id
                    .as_ref()
                    .is_some_and(|id| device.id().is_ok_and(|device_id| device_id == *id)),
                supports_input: device.supports_input(),
            })
        })
        .collect()
}

fn preferred_or_default<T>(
    preferred: Option<&str>,
    find: impl FnOnce(&str) -> Option<T>,
    default: impl FnOnce() -> Option<T>,
    track: Track,
) -> Option<T> {
    if let Some(name) = preferred {
        if let Some(device) = find(name) {
            return Some(device);
        }
        crate::log::warn(&format!(
            "{} device unavailable; using the system default",
            track.name()
        ));
    }
    default()
}

pub struct RecordingTrack<'a> {
    pub kind: Track,
    pub path: &'a Path,
    pub preferred_device: Option<&'a str>,
}

enum InputStream {
    Cpal {
        _stream: cpal::Stream,
    },
    #[cfg(target_os = "macos")]
    Tap {
        _stream: crate::macos_tap::TapStream,
    },
}

pub struct Recorder {
    stream: InputStream,
    #[cfg(target_os = "macos")]
    _mic_unmute: Option<crate::macos_tap::InputUnmuteGuard>,
    writer: JoinHandle<Result<f64>>,
    has_sound: Arc<AtomicBool>,
    path: PathBuf,
    pub device: String,
}

impl Recorder {
    pub(crate) fn start(
        input: RecordingTrack<'_>,
        clock: Arc<ActiveClock>,
        live: Option<Sender<DraftAudio>>,
        system_sound: Option<Arc<AtomicBool>>,
        on_level: impl Fn(f32) + Send + 'static,
        on_error: impl Fn(String) + Send + 'static,
    ) -> Result<Self> {
        let RecordingTrack {
            kind: track,
            path,
            preferred_device,
        } = input;
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        if track == Track::System {
            bail!(
                "System audio recording is unavailable on this platform. Record with the microphone only."
            );
        }
        let host = cpal::default_host();
        let default = || match track {
            Track::Mic => host.default_input_device(),
            Track::System => host.default_output_device(),
        };
        let device = preferred_or_default(
            preferred_device,
            |name| {
                let matches = |device: &cpal::Device| {
                    device.description().is_ok_and(|desc| desc.name() == name)
                };
                default().filter(matches).or_else(|| match track {
                    Track::Mic => host.input_devices().ok()?.find(matches),
                    Track::System => host.output_devices().ok()?.find(matches),
                })
            },
            default,
            track,
        )
        .with_context(|| match track {
            Track::Mic => "No microphone found. Connect one and try again.",
            Track::System => "No sound output device found, so system audio can't be recorded.",
        })?;
        let name = device
            .description()
            .map(|d| d.name().to_string())
            .unwrap_or_else(|_| track.name().into());
        #[cfg(target_os = "macos")]
        let mic_uid = (track == Track::Mic)
            .then(|| device.id().ok().map(|id| id.id().to_owned()))
            .flatten();
        let (tx, rx) = mpsc::sync_channel(CAPTURE_QUEUE_CAPACITY);
        let dropped = Arc::new(AtomicU64::new(0));
        let pool = BufferPool::new();
        let audio = AudioInput {
            tx,
            clock,
            dropped: dropped.clone(),
            pool: Arc::clone(&pool),
        };
        #[cfg(target_os = "macos")]
        let native = if track == Track::System {
            let device_id = if preferred_device == Some(name.as_str()) {
                Some(device.id().map_err(|e| start_err(track, e))?)
            } else {
                None
            };
            Some(crate::macos_tap::Tap::open(
                device_id.as_ref().map(cpal::DeviceId::id),
            )?)
        } else {
            None
        };
        #[cfg(target_os = "macos")]
        let mut mic_unmute = (track == Track::Mic)
            .then(|| crate::macos_tap::InputUnmuteGuard::acquire(mic_uid.as_deref()))
            .flatten();
        #[cfg(target_os = "macos")]
        let (stream, rate, channels) = match native {
            Some(tap) => {
                let rate = tap.sample_rate;
                (
                    InputStream::Tap {
                        _stream: tap.start(audio)?,
                    },
                    rate,
                    1,
                )
            }
            None => {
                let started = start_cpal(&device, track, audio)?;
                if let Some(guard) = mic_unmute.as_mut() {
                    guard.ensure_unmuted();
                }
                started
            }
        };
        #[cfg(not(target_os = "macos"))]
        let (stream, rate, channels) = start_cpal(&device, track, audio)?;

        let mut sink = WavSink::create(path, rate)?;
        if let Some(live) = live {
            sink = sink.with_live(live);
        }
        let has_sound = sink.has_sound.clone();
        let writer = thread::spawn(move || {
            let mut warned = false;
            let messages = rx.into_iter().inspect(|_| {
                if !warned && dropped.load(Ordering::Relaxed) != 0 {
                    warned = true;
                    on_error(format!(
                        "{} capture dropped audio because its recording buffer filled.",
                        track.name()
                    ));
                }
            });
            let mic_muted = || {
                #[cfg(target_os = "macos")]
                {
                    crate::macos_tap::is_input_muted(mic_uid.as_deref())
                }
                #[cfg(not(target_os = "macos"))]
                {
                    false
                }
            };
            let callbacks = WriteCallbacks {
                on_level: &on_level,
                on_error: &on_error,
                mic_muted: &mic_muted,
            };
            let result = write_loop_with_callbacks(
                messages,
                sink,
                channels,
                track,
                system_sound.as_deref(),
                Some(&pool),
                callbacks,
            );
            let count = dropped.load(Ordering::Relaxed);
            if count > 0 {
                crate::log::warn(&format!(
                    "{} capture dropped {count} audio chunks",
                    track.name()
                ));
            }
            result
        });
        Ok(Self {
            stream,
            #[cfg(target_os = "macos")]
            _mic_unmute: mic_unmute,
            writer,
            has_sound,
            path: path.to_path_buf(),
            device: name,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn stop(self) -> Result<f64> {
        self.stop_with_sound().map(|(duration, _)| duration)
    }

    pub(crate) fn stop_with_sound(self) -> Result<(f64, bool)> {
        drop(self.stream);
        #[cfg(target_os = "macos")]
        drop(self._mic_unmute);
        match self.writer.join() {
            Ok(Ok(duration)) => Ok((duration, self.has_sound.load(Ordering::Relaxed))),
            _ => Ok((recover(&self.path)?, has_sound(&self.path))),
        }
    }
}

fn start_cpal(
    device: &cpal::Device,
    track: Track,
    audio: AudioInput,
) -> Result<(InputStream, u32, usize)> {
    let config = match track {
        Track::Mic => device.default_input_config(),
        Track::System => device.default_output_config(),
    }
    .map_err(|e| start_err(track, e))?;
    anyhow::ensure!(config.channels() > 0, "Audio input has no channels.");
    let sample_rate = config.sample_rate();
    let err_tx = audio.tx.clone();
    let on_stream_error = move |e: cpal::Error| {
        if e.kind() == cpal::ErrorKind::Xrun {
            let _ = err_tx.try_send(Msg::Xrun);
            return;
        }
        let _ = err_tx.try_send(Msg::Error(format!("{} error: {e}", track.name())));
    };
    // CPAL enables WASAPI loopback when building an input stream on a playback device.
    let stream = match config.sample_format() {
        cpal::SampleFormat::F32 => device.build_input_stream(
            config.config(),
            move |data: &[f32], _: &cpal::InputCallbackInfo| {
                audio.send(sample_rate, |buf| buf.extend_from_slice(data));
            },
            on_stream_error,
            None,
        ),
        cpal::SampleFormat::I16 => {
            build_converting_stream::<i16>(device, config.config(), audio, on_stream_error)
        }
        cpal::SampleFormat::U8 => {
            build_converting_stream::<u8>(device, config.config(), audio, on_stream_error)
        }
        cpal::SampleFormat::I24 => {
            build_converting_stream::<cpal::I24>(device, config.config(), audio, on_stream_error)
        }
        cpal::SampleFormat::I32 => {
            build_converting_stream::<i32>(device, config.config(), audio, on_stream_error)
        }
        cpal::SampleFormat::I64 => {
            build_converting_stream::<i64>(device, config.config(), audio, on_stream_error)
        }
        cpal::SampleFormat::F64 => {
            build_converting_stream::<f64>(device, config.config(), audio, on_stream_error)
        }
        other => bail!("Unsupported {} sample format {other:?}", track.name()),
    }
    .map_err(|e| start_err(track, e))?;
    stream.play().map_err(|e| start_err(track, e))?;
    Ok((
        InputStream::Cpal { _stream: stream },
        sample_rate,
        config.channels() as usize,
    ))
}

fn build_converting_stream<T: cpal::SizedSample>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    audio: AudioInput,
    on_error: impl FnMut(cpal::Error) + Send + 'static,
) -> Result<cpal::Stream, cpal::Error>
where
    f32: cpal::FromSample<T>,
{
    let sample_rate = config.sample_rate;
    device.build_input_stream(
        config,
        move |data: &[T], _| {
            audio.send(sample_rate, |buf| {
                buf.extend(data.iter().map(|sample| sample.to_sample::<f32>()));
            });
        },
        on_error,
        None,
    )
}

fn start_err(track: Track, e: cpal::Error) -> anyhow::Error {
    let denied = e.kind() == cpal::ErrorKind::PermissionDenied;
    match (track, denied) {
        (Track::Mic, true) => anyhow!(PERMISSION_DENIED),
        (Track::System, true) => anyhow!(SYSTEM_PERMISSION_DENIED),
        (Track::Mic, false) => anyhow!("Microphone error: {e}"),
        #[cfg(target_os = "macos")]
        (Track::System, false) => {
            anyhow!("System audio error: {e}")
        }
        #[cfg(target_os = "windows")]
        (Track::System, false) => anyhow!(
            "System audio error: {e}. WASAPI loopback could not start on the sound output device."
        ),
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        (Track::System, false) => anyhow!("System audio error: {e}"),
    }
}

struct WriteCallbacks<'a> {
    on_level: &'a dyn Fn(f32),
    on_error: &'a dyn Fn(String),
    mic_muted: &'a dyn Fn() -> bool,
}

#[cfg(test)]
fn write_loop(
    messages: impl IntoIterator<Item = Msg>,
    sink: WavSink,
    channels: usize,
    track: Track,
    system_sound: Option<&AtomicBool>,
    on_level: &dyn Fn(f32),
    on_error: &dyn Fn(String),
) -> Result<f64> {
    write_loop_with_callbacks(
        messages,
        sink,
        channels,
        track,
        system_sound,
        None,
        WriteCallbacks {
            on_level,
            on_error,
            mic_muted: &|| false,
        },
    )
}

fn write_loop_with_callbacks(
    messages: impl IntoIterator<Item = Msg>,
    mut sink: WavSink,
    channels: usize,
    track: Track,
    system_sound: Option<&AtomicBool>,
    pool: Option<&BufferPool>,
    callbacks: WriteCallbacks<'_>,
) -> Result<f64> {
    let WriteCallbacks {
        on_level,
        on_error,
        mic_muted,
    } = callbacks;
    anyhow::ensure!(channels > 0, "Audio input has no channels.");
    let mut last_level: Option<Instant> = None;
    let mut sum_sq = 0.0f32;
    let mut count = 0usize;
    let mut failed = false;
    let mic_silence_frames = sink.input_rate as u64 * MIC_SILENCE_CHECK.as_secs();
    let mut checking_mic = track == Track::Mic;
    let mut silent_frames = 0u64;
    let mut dropped = 0;
    for msg in messages {
        match msg {
            Msg::Audio {
                position,
                sample_rate,
                samples,
            } => {
                if !failed {
                    if dropped != position.dropped {
                        sink.needs_align = true;
                        dropped = position.dropped;
                    }
                    let mut data = samples.as_slice();
                    if sink.resumed_at != position.resumed_at {
                        let active_frames = (position.since_resume.as_secs_f64()
                            * f64::from(sample_rate))
                        .round() as usize;
                        let trim =
                            (data.len() / channels).saturating_sub(active_frames) * channels;
                        data = &data[trim..];
                        if !data.is_empty() {
                            last_level = None;
                            sum_sq = 0.0;
                            count = 0;
                        }
                    }
                    if !data.is_empty() {
                        let mono = downmix(data, channels);
                        if let (Track::System, Some(sound)) = (track, system_sound)
                            && !sound.load(Ordering::Relaxed)
                            && mono.iter().any(|&s| s != 0.0)
                        {
                            sound.store(true, Ordering::Relaxed);
                        }
                        if checking_mic {
                            if mono.iter().any(|&s| s != 0.0) {
                                checking_mic = false;
                            } else {
                                silent_frames += mono.len() as u64;
                                if silent_frames >= mic_silence_frames {
                                    if mic_muted() {
                                        on_error(MIC_SILENT.into());
                                        checking_mic = false;
                                    } else {
                                        match system_sound {
                                            None => {
                                                on_error(PERMISSION_DENIED.into());
                                                checking_mic = false;
                                            }
                                            Some(sound) if sound.load(Ordering::Relaxed) => {
                                                on_error(MIC_SILENT.into());
                                                checking_mic = false;
                                            }
                                            Some(_) => {}
                                        }
                                    }
                                }
                            }
                        }
                        for &s in mono.as_ref() {
                            if s.is_finite() {
                                let sq = s * s;
                                if sq.is_finite() {
                                    sum_sq += sq;
                                }
                            }
                        }
                        count += mono.len();
                        if last_level.is_none_or(|t| t.elapsed() >= LEVEL_INTERVAL) {
                            on_level((sum_sq / count.max(1) as f32).sqrt());
                            last_level = Some(Instant::now());
                            sum_sq = 0.0;
                            count = 0;
                        }
                        if let Err(e) = sink
                            .align(position, mono.len(), sample_rate)
                            .and_then(|()| sink.write(&mono))
                        {
                            failed = true;
                            on_error(format!("Recording stopped: could not write audio ({e})"));
                        }
                    }
                }
                if let Some(pool) = pool {
                    pool.recycle(samples);
                }
            }
            Msg::Error(e) => on_error(e),
            Msg::Xrun => sink.needs_align = true,
        }
    }
    if failed {
        bail!("audio write failed");
    }
    sink.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::Receiver;

    fn test_audio(sample_rate: u32, samples: Vec<f32>) -> Msg {
        Msg::Audio {
            position: CapturePosition {
                elapsed: Duration::ZERO,
                resumed_at: None,
                since_resume: Duration::ZERO,
                dropped: 0,
            },
            sample_rate,
            samples,
        }
    }

    fn test_input(clock: &Arc<ActiveClock>) -> (AudioInput, Receiver<Msg>) {
        let (tx, rx) = mpsc::sync_channel(CAPTURE_QUEUE_CAPACITY);
        (
            AudioInput {
                tx,
                clock: Arc::clone(clock),
                dropped: Arc::default(),
                pool: BufferPool::new(),
            },
            rx,
        )
    }

    fn sine(rate: u32, seconds: f64, channels: usize) -> Vec<f32> {
        let n = (rate as f64 * seconds) as usize;
        (0..n)
            .flat_map(|i| {
                let v = (0.5 * (2.0 * std::f64::consts::PI * 220.0 * i as f64 / rate as f64).sin())
                    as f32;
                std::iter::repeat_n(v, channels)
            })
            .collect()
    }

    fn samples(path: &Path) -> usize {
        hound::WavReader::open(path).unwrap().len() as usize
    }

    fn write_i16_wav(path: &Path, samples: &[i16]) {
        let spec = WavSpec {
            channels: 1,
            sample_rate: SAMPLE_RATE,
            bits_per_sample: 16,
            sample_format: SampleFormat::Int,
        };
        let mut writer = WavWriter::create(path, spec).unwrap();
        for &s in samples {
            writer.write_sample(s).unwrap();
        }
        writer.finalize().unwrap();
    }

    fn read_i16_wav(path: &Path) -> Vec<i16> {
        hound::WavReader::open(path)
            .unwrap()
            .samples::<i16>()
            .map(Result::unwrap)
            .collect()
    }

    #[test]
    fn mix_sums_samples_continuing_with_the_longer_file() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.wav");
        let b = dir.path().join("b.wav");
        let out = dir.path().join("playback.wav");
        write_i16_wav(&a, &[1000, 2000, 30000]);
        write_i16_wav(&b, &[500, 5000]);
        mix(&a, &b, &out).unwrap();
        assert_eq!(read_i16_wav(&out), vec![1500, 7000, 30000]);
        let spec = hound::WavReader::open(&out).unwrap().spec();
        assert_eq!(
            (spec.sample_rate, spec.channels, spec.bits_per_sample),
            (16_000, 1, 16)
        );
        assert!(!out.with_extension("wav.tmp").exists());
    }

    #[test]
    fn mix_compresses_double_talk_peaks() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.wav");
        let b = dir.path().join("b.wav");
        let out = dir.path().join("playback.wav");
        write_i16_wav(&a, &[30000, -30000]);
        write_i16_wav(&b, &[10000, -10000]);
        mix(&a, &b, &out).unwrap();
        let samples = read_i16_wav(&out);
        assert!((30_000..i16::MAX).contains(&samples[0]));
        assert_eq!(samples[1], -samples[0]);
    }

    #[test]
    fn downmix_averages_channels() {
        assert_eq!(downmix(&[1.0, 3.0, 2.0, 4.0], 2).as_ref(), &[2.0, 3.0]);
        assert!(matches!(
            downmix(&[0.5, 0.25], 1),
            Cow::Borrowed(&[0.5, 0.25])
        ));
    }

    #[test]
    fn rms_of_constant_signal() {
        assert!((rms(&[0.5, -0.5, 0.5, -0.5]) - 0.5).abs() < 1e-6);
        assert_eq!(rms(&[]), 0.0);
    }

    #[test]
    fn sink_writes_16k_mono_from_48k_stereo() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.wav");
        let mut sink = WavSink::create(&path, 48_000).unwrap();
        for chunk in sine(48_000, 1.0, 2).chunks(960) {
            sink.write(&downmix(chunk, 2)).unwrap();
        }
        let duration = sink.finish().unwrap();
        assert!((duration - 1.0).abs() < 1e-3, "{duration}");
        let spec = hound::WavReader::open(&path).unwrap().spec();
        assert_eq!(
            (spec.sample_rate, spec.channels, spec.bits_per_sample),
            (16_000, 1, 16)
        );
        assert_eq!(samples(&path), 16_000);
    }

    #[test]
    fn sink_flushes_about_every_second() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.wav");
        let mut sink = WavSink::create(&path, 16_000).unwrap();
        sink.write(&sine(16_000, 1.2, 1)).unwrap();
        assert!(
            samples(&path) >= 16_000,
            "readable before finish: {}",
            samples(&path)
        );
        sink.finish().unwrap();
    }

    #[test]
    fn create_leaves_a_valid_header_on_disk() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.wav");
        let sink = WavSink::create(&path, 16_000).unwrap();
        std::mem::forget(sink);
        assert_eq!(recover(&path).unwrap(), 0.0);
    }

    #[test]
    fn recover_rewrites_zeroed_sizes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.wav");
        let mut sink = WavSink::create(&path, 16_000).unwrap();
        sink.write(&sine(16_000, 0.5, 1)).unwrap();
        sink.finish().unwrap();
        let mut bytes = std::fs::read(&path).unwrap();
        bytes[4..8].fill(0);
        bytes[40..44].fill(0);
        std::fs::write(&path, bytes).unwrap();
        assert_eq!(samples(&path), 0);
        let duration = recover(&path).unwrap();
        assert!((duration - 0.5).abs() < 1e-6);
        assert_eq!(samples(&path), 8_000);
    }

    #[test]
    fn recover_includes_audio_after_the_last_flush_and_drops_a_torn_sample() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.wav");
        let mut sink = WavSink::create(&path, 16_000).unwrap();
        sink.write(&sine(16_000, 1.0, 1)).unwrap();
        sink.finish().unwrap();
        let mut f = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        f.write_all(&vec![0u8; 3_201]).unwrap();
        drop(f);
        let duration = recover(&path).unwrap();
        assert!((duration - 1.1).abs() < 1e-6, "{duration}");
        assert_eq!(samples(&path), 17_600);
    }

    #[test]
    fn recover_rejects_non_wav() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.wav");
        std::fs::write(&path, b"not audio").unwrap();
        assert!(recover(&path).is_err());
    }

    #[test]
    fn aligned_sink_pads_the_time_before_the_first_audio() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.wav");
        let t0 = Instant::now();
        let clock = ActiveClock::new(t0);
        let (tx, rx) = mpsc::channel();
        let mut sink = WavSink::create(&path, 16_000).unwrap().with_live(tx);
        let first = clock
            .position_at(|| t0 + Duration::from_millis(600))
            .unwrap();
        let later = clock
            .position_at(|| t0 + Duration::from_millis(760))
            .unwrap();
        sink.align(first, 1_600, SAMPLE_RATE).unwrap();
        sink.write(&sine(16_000, 0.1, 1)).unwrap();
        sink.align(later, 1_600, SAMPLE_RATE).unwrap();
        sink.write(&sine(16_000, 0.1, 1)).unwrap();
        let forwarded: Vec<f32> = rx.try_iter().flat_map(|packet| packet.pcm).collect();
        assert_eq!(forwarded.len(), 11_200);
        assert!(forwarded[..7_900].iter().all(|&s| s == 0.0));
        let duration = sink.finish().unwrap();
        assert_eq!(duration, 0.7);
        let lead: Vec<i16> = hound::WavReader::open(&path)
            .unwrap()
            .samples::<i16>()
            .take(7_900)
            .map(Result::unwrap)
            .collect();
        assert!(lead.iter().all(|&s| s == 0));
    }

    #[test]
    fn sink_forwards_16k_audio_to_the_live_channel() {
        let dir = tempfile::tempdir().unwrap();
        let (tx, rx) = mpsc::channel();
        let mut sink = WavSink::create(&dir.path().join("a.wav"), 48_000)
            .unwrap()
            .with_live(tx);
        for chunk in sine(48_000, 1.0, 1).chunks(4_800) {
            sink.write(chunk).unwrap();
        }
        sink.finish().unwrap();
        let forwarded: usize = rx.try_iter().map(|c| c.pcm.len()).sum();
        assert!((14_000..=16_000).contains(&forwarded), "{forwarded}");

        let (tx, rx) = mpsc::channel();
        drop(rx);
        let mut sink = WavSink::create(&dir.path().join("b.wav"), 16_000)
            .unwrap()
            .with_live(tx);
        sink.write(&sine(16_000, 0.1, 1)).unwrap();
    }

    #[test]
    fn capture_drops_from_a_full_queue_and_realigns_the_next_chunk() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("capture.wav");
        let t0 = Instant::now();
        let (tx, rx) = mpsc::sync_channel(1);
        let input = AudioInput {
            tx,
            clock: Arc::new(ActiveClock::new(t0)),
            dropped: Arc::default(),
            pool: BufferPool::new(),
        };
        let send = |ms| {
            input.send_at(
                SAMPLE_RATE,
                || t0 + Duration::from_millis(ms),
                |buf| buf.extend_from_slice(&[0.5; 160]),
            )
        };
        send(10);
        send(20);
        send(30);
        let first = rx.try_recv().unwrap();
        assert_eq!(input.dropped.load(Ordering::Relaxed), 2);
        send(40);
        let last = rx.try_recv().unwrap();
        let sink = WavSink::create(&path, SAMPLE_RATE).unwrap();
        write_loop(
            [first, last],
            sink,
            1,
            Track::System,
            None,
            &|_| {},
            &|error| panic!("{error}"),
        )
        .unwrap();
        let samples = read_i16_wav(&path);
        assert_eq!(samples.len(), 640);
        assert!(samples[..160].iter().all(|&s| s == to_i16(0.5)));
        assert!(samples[160..480].iter().all(|&s| s == 0));
        assert!(samples[480..].iter().all(|&s| s == to_i16(0.5)));
    }

    #[test]
    fn capture_rate_changes_keep_the_wav_aligned_to_the_active_clock() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rate-switch.wav");
        let t0 = Instant::now();
        let at = |ms| t0 + Duration::from_millis(ms);
        let clock = Arc::new(ActiveClock::new(t0));
        let (input, messages) = test_input(&clock);
        input.send_at(48_000, || at(20), |buf| buf.extend_from_slice(&[0.25; 960]));
        clock.pause_at(|| at(20));
        clock.resume_at(|| at(1_020));
        input.send_at(SAMPLE_RATE, || at(1_030), |buf| {
            buf.extend_from_slice(&[0.8; 160]);
            buf.extend_from_slice(&[-0.5; 160]);
        });
        input.send_at(SAMPLE_RATE, || at(1_050), |buf| {
            buf.extend_from_slice(&[-0.5; 320]);
        });
        input.send_at(48_000, || at(1_080), |buf| buf.extend_from_slice(&[0.75; 960]));
        drop(input);

        let (live, captured) = mpsc::channel();
        let sink = WavSink::create(&path, 48_000).unwrap().with_live(live);
        let duration = write_loop(messages, sink, 1, Track::System, None, &|_| {}, &|error| {
            panic!("{error}")
        })
        .unwrap();
        assert_eq!(duration, 0.08);

        let mut reader = hound::WavReader::open(&path).unwrap();
        let spec = reader.spec();
        assert_eq!(
            (spec.sample_rate, spec.channels, spec.bits_per_sample),
            (SAMPLE_RATE, 1, 16)
        );
        let pcm: Vec<_> = reader.samples::<i16>().map(Result::unwrap).collect();
        assert_eq!(pcm.len(), 1_280);
        assert!((pcm[160] - to_i16(0.25)).abs() <= 100);
        assert!(pcm[320..800].iter().all(|&s| s == to_i16(-0.5)));
        assert!(pcm[800..960].iter().all(|&s| s == 0));
        assert!((pcm[1_120] - to_i16(0.75)).abs() <= 100);
        let resumed = captured
            .try_iter()
            .find(|chunk| chunk.resumed_at == Some(at(1_020)))
            .unwrap();
        assert_eq!(resumed.start_frame, 320);
    }

    #[test]
    fn a_control_transition_never_blocks_the_capture_callback() {
        let now = Instant::now();
        let clock = ActiveClock::new(now);
        clock.pause_at(|| {
            assert!(
                clock
                    .position_at(|| panic!("transition must not read audio time"))
                    .is_none()
            );
            now
        });
        clock.resume_at(|| {
            assert!(
                clock
                    .position_at(|| panic!("transition must not read audio time"))
                    .is_none()
            );
            now
        });
        assert!(clock.position_at(|| now).is_some());
    }

    #[test]
    fn active_clock_excludes_every_pause_and_repeated_commands_are_idempotent() {
        let t0 = Instant::now();
        let at = |ms| t0 + Duration::from_millis(ms);
        let clock = ActiveClock::new(t0);
        assert!(!clock.is_paused());
        assert_eq!(clock.resume_at(|| at(200)), Duration::from_millis(200));
        assert_eq!(clock.pause_at(|| at(500)), Duration::from_millis(500));
        assert!(clock.is_paused());
        assert_eq!(clock.pause_at(|| at(1_000)), Duration::from_millis(500));
        assert_eq!(clock.active_elapsed(), Duration::from_millis(500));
        assert!(clock.position_at(|| at(1_100)).is_none());
        assert_eq!(clock.resume_at(|| at(2_500)), Duration::from_millis(500));
        assert_eq!(clock.resume_at(|| at(2_600)), Duration::from_millis(600));
        assert_eq!(clock.pause_at(|| at(3_000)), Duration::from_secs(1));
        assert_eq!(clock.resume_at(|| at(7_000)), Duration::from_secs(1));
        let position = clock.position_at(|| at(7_250)).unwrap();
        assert_eq!(position.elapsed, Duration::from_millis(1_250));
        assert_eq!(position.resumed_at, Some(at(7_000)));
    }

    #[test]
    fn staggered_resume_callbacks_put_the_same_sound_on_the_same_frame() {
        let dir = tempfile::tempdir().unwrap();
        let mic_path = dir.path().join("mic.wav");
        let system_path = dir.path().join("system.wav");
        let t0 = Instant::now();
        let at = |ms| t0 + Duration::from_millis(ms);
        let clock = Arc::new(ActiveClock::new(t0));
        let (mic, mic_rx) = test_input(&clock);
        let (system, system_rx) = test_input(&clock);
        mic.send_at(SAMPLE_RATE, || at(100), |buf| {
            buf.extend_from_slice(&[0.25; 1_600]);
        });
        system.send_at(48_000, || at(100), |buf| {
            buf.extend_from_slice(&[0.25; 4_800]);
        });
        clock.pause_at(|| at(100));
        for input in [&mic, &system] {
            input.send_at(
                SAMPLE_RATE,
                || at(3_100),
                |_| panic!("paused capture was read"),
            );
        }
        clock.resume_at(|| at(5_100));
        mic.send_at(SAMPLE_RATE, || at(5_120), |buf| {
            buf.extend_from_slice(&[-0.8; 1_280]);
            buf.extend_from_slice(&[0.25; 320]);
        });
        mic.send_at(SAMPLE_RATE, || at(5_250), |buf| {
            buf.extend_from_slice(&[0.25; 2_080]);
        });
        mic.send_at(SAMPLE_RATE, || at(5_270), |buf| {
            buf.extend_from_slice(&[0.8; 320]);
        });
        system.send_at(48_000, || at(5_270), |buf| {
            buf.extend_from_slice(&[0.8; 960]);
        });
        drop((mic, system));

        let (tx, rx) = mpsc::channel();
        let mic = WavSink::create(&mic_path, 16_000).unwrap();
        let system = WavSink::create(&system_path, 48_000).unwrap().with_live(tx);
        let no_error = |e| panic!("capture failed: {e}");
        write_loop(mic_rx, mic, 1, Track::Mic, None, &|_| {}, &no_error).unwrap();
        write_loop(
            system_rx,
            system,
            1,
            Track::System,
            None,
            &|_| {},
            &no_error,
        )
        .unwrap();
        let mic = read_i16_wav(&mic_path);
        let system = read_i16_wav(&system_path);
        let onset = |pcm: &[i16]| pcm.iter().position(|&s| s > to_i16(0.55)).unwrap();
        assert_eq!(onset(&mic), 4_000);
        assert!(onset(&mic).abs_diff(onset(&system)) <= 1);
        assert_eq!(mic.len(), system.len());
        assert!(mic.iter().all(|&s| s >= 0));
        assert!(system[1_600..4_000].iter().all(|&s| s == 0));

        let forwarded: Vec<_> = rx.try_iter().collect();
        let boundary = forwarded
            .iter()
            .find(|chunk| chunk.resumed_at.is_some())
            .unwrap();
        assert_eq!(boundary.start_frame, 1_600);
        for chunks in forwarded.windows(2) {
            assert_eq!(
                chunks[0].start_frame + chunks[0].pcm.len() as u64,
                chunks[1].start_frame
            );
        }
    }

    #[test]
    fn paused_callbacks_do_not_count_toward_mic_silence_or_set_system_sound() {
        let dir = tempfile::tempdir().unwrap();
        let t0 = Instant::now();
        let at = |ms| t0 + Duration::from_millis(ms);
        let clock = Arc::new(ActiveClock::new(t0));
        let (mic, mic_rx) = test_input(&clock);
        let (system, system_rx) = test_input(&clock);
        mic.send_at(SAMPLE_RATE, || at(750), |buf| {
            buf.resize(12_000, 0.0);
        });
        clock.pause_at(|| at(750));
        mic.send_at(SAMPLE_RATE, || at(4_750), |buf| {
            buf.resize(64_000, 0.0);
        });
        system.send_at(SAMPLE_RATE, || at(4_750), |buf| {
            buf.resize(64_000, 0.5);
        });
        clock.resume_at(|| at(4_750));
        mic.send_at(SAMPLE_RATE, || at(5_750), |buf| {
            buf.resize(16_000, 0.0);
        });
        mic.send_at(SAMPLE_RATE, || at(6_000), |buf| {
            buf.resize(4_000, 0.5);
        });
        drop((mic, system));

        let system_sound = AtomicBool::new(false);
        let no_error = |e| panic!("unexpected warning: {e}");
        let sink = WavSink::create(&dir.path().join("system.wav"), 16_000).unwrap();
        let duration = write_loop(
            system_rx,
            sink,
            1,
            Track::System,
            Some(&system_sound),
            &|_| {},
            &no_error,
        )
        .unwrap();
        assert_eq!(duration, 0.0);
        assert!(!system_sound.load(Ordering::Relaxed));
        system_sound.store(true, Ordering::Relaxed);
        let (tx, rx) = mpsc::channel();
        let sink = WavSink::create(&dir.path().join("mic.wav"), 16_000)
            .unwrap()
            .with_live(tx);
        let duration = write_loop(
            mic_rx,
            sink,
            1,
            Track::Mic,
            Some(&system_sound),
            &|_| {},
            &no_error,
        )
        .unwrap();
        assert_eq!(duration, 2.0);
        assert_eq!(
            rx.try_iter().map(|chunk| chunk.pcm.len()).sum::<usize>(),
            32_000
        );
    }

    #[test]
    fn an_undrained_draft_channel_preserves_chunks_and_recorded_audio() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.wav");
        let (tx, rx) = mpsc::channel();
        let (done, result) = mpsc::channel();
        let writer = thread::spawn(move || {
            let mut sink = WavSink::create(&path, 16_000).unwrap().with_live(tx);
            for _ in 0..2 {
                sink.write(&sine(16_000, 0.1, 1)).unwrap();
            }
            done.send(sink.finish().unwrap()).unwrap();
        });
        assert_eq!(result.recv_timeout(Duration::from_secs(2)).unwrap(), 0.2);
        assert_eq!(rx.try_iter().count(), 2);
        writer.join().unwrap();
    }

    #[test]
    fn a_capture_gap_preserves_the_elapsed_position_of_the_next_chunk() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("gap.wav");
        let mut sink = WavSink::create(&path, SAMPLE_RATE).unwrap();
        for elapsed in [100, 500] {
            sink.align(
                CapturePosition {
                    elapsed: Duration::from_millis(elapsed),
                    resumed_at: None,
                    since_resume: Duration::from_millis(elapsed),
                    dropped: 0,
                },
                1_600,
                SAMPLE_RATE,
            )
            .unwrap();
            sink.write(&[0.5; 1_600]).unwrap();
        }
        assert_eq!(sink.finish().unwrap(), 0.5);
        let pcm = read_i16_wav(&path);
        assert!(pcm[1_600..6_400].iter().all(|&sample| sample == 0));
        assert_ne!(pcm[6_400], 0);
    }

    #[test]
    fn online_mic_silence_before_remote_audio_never_reports_permission_denied() {
        let dir = tempfile::tempdir().unwrap();
        let sink = WavSink::create(&dir.path().join("silent.wav"), SAMPLE_RATE).unwrap();
        let system_sound = AtomicBool::new(false);
        let (tx, rx) = mpsc::channel();
        tx.send(test_audio(SAMPLE_RATE, vec![0.0; 48_000])).unwrap();
        drop(tx);
        write_loop(
            rx,
            sink,
            1,
            Track::Mic,
            Some(&system_sound),
            &|_| {},
            &|error| panic!("unexpected recording error: {error}"),
        )
        .unwrap();
    }

    #[test]
    fn has_sound_needs_a_non_zero_sample() {
        let dir = tempfile::tempdir().unwrap();
        let silent = dir.path().join("silent.wav");
        let sound = dir.path().join("sound.wav");
        write_i16_wav(&silent, &[0; 1_600]);
        write_i16_wav(&sound, &[0, 0, 3, 0]);
        assert!(!has_sound(&silent));
        assert!(has_sound(&sound));
        assert!(!has_sound(&dir.path().join("missing.wav")));
    }

    #[test]
    fn the_ui_receives_a_blocked_permission_and_a_silent_microphone_as_kinds() {
        let sent = |message: &str| serde_json::to_value(Problem::from_message(message)).unwrap();
        let denied = || cpal::Error::from(cpal::ErrorKind::PermissionDenied);
        assert_eq!(
            sent(&start_err(Track::Mic, denied()).to_string()),
            serde_json::json!({"kind": "mic_blocked"})
        );
        assert_eq!(
            sent(&start_err(Track::System, denied()).to_string()),
            serde_json::json!({"kind": "system_blocked"})
        );
        assert_eq!(sent(MIC_SILENT), serde_json::json!({"kind": "mic_silent"}));
        assert_eq!(
            sent("No microphone found."),
            serde_json::json!({"kind": "other", "message": "No microphone found."})
        );
    }

    #[test]
    fn start_errors_name_the_track() {
        let denied = || cpal::Error::from(cpal::ErrorKind::PermissionDenied);
        assert_eq!(
            start_err(Track::Mic, denied()).to_string(),
            PERMISSION_DENIED
        );
        assert_eq!(
            start_err(Track::System, denied()).to_string(),
            SYSTEM_PERMISSION_DENIED
        );
        let mic = start_err(Track::Mic, cpal::ErrorKind::DeviceNotAvailable.into()).to_string();
        assert!(mic.starts_with("Microphone error"), "{mic}");
        let system =
            start_err(Track::System, cpal::ErrorKind::DeviceNotAvailable.into()).to_string();
        assert!(system.starts_with("System audio error"), "{system}");
        #[cfg(target_os = "windows")]
        assert!(system.contains("WASAPI loopback"), "{system}");
    }

    #[test]
    fn a_preferred_device_is_used_when_found_and_falls_back_when_missing() {
        let find = |name: &str| (name == "USB").then_some("USB");
        let default = || Some("default");
        assert_eq!(
            preferred_or_default(
                Some("USB"),
                find,
                || panic!("default should not be needed"),
                Track::Mic
            ),
            Some("USB")
        );
        assert_eq!(
            preferred_or_default(Some("disconnected"), find, default, Track::System),
            Some("default")
        );
        assert_eq!(
            preferred_or_default(
                None,
                |_| panic!("no device was requested"),
                default,
                Track::Mic
            ),
            Some("default")
        );
        assert_eq!(
            preferred_or_default(Some("disconnected"), find, || None, Track::Mic),
            None
        );
    }

    #[test]
    fn write_loop_writes_audio_reports_level_and_errors() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.wav");
        let sink = WavSink::create(&path, 48_000).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        for chunk in sine(48_000, 1.0, 2).chunks(9_600) {
            tx.send(test_audio(48_000, chunk.to_vec())).unwrap();
        }
        tx.send(Msg::Error("Microphone error: unplugged".into()))
            .unwrap();
        drop(tx);
        let levels = std::sync::Mutex::new(Vec::new());
        let errors = std::sync::Mutex::new(Vec::new());
        let duration = write_loop(
            rx,
            sink,
            2,
            Track::Mic,
            None,
            &|l| levels.lock().unwrap().push(l),
            &|e| errors.lock().unwrap().push(e),
        )
        .unwrap();
        assert!((duration - 1.0).abs() < 1e-3);
        assert_eq!(samples(&path), 16_000);
        let levels = levels.into_inner().unwrap();
        assert!(!levels.is_empty() && levels[0] > 0.3, "{levels:?}");
        assert_eq!(
            errors.into_inner().unwrap(),
            vec!["Microphone error: unplugged".to_string()]
        );
    }

    #[test]
    fn write_loop_flags_mic_permission_denied_after_silence() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.wav");
        let sink = WavSink::create(&path, 16_000).unwrap();
        let (tx, rx) = mpsc::channel();
        let frames = (16_000.0 * 2.1) as usize;
        for chunk in vec![0.0f32; frames].chunks(1_600) {
            tx.send(test_audio(SAMPLE_RATE, chunk.to_vec())).unwrap();
        }
        drop(tx);
        let errors = std::sync::Mutex::new(Vec::new());
        write_loop(rx, sink, 1, Track::Mic, None, &|_| {}, &|e| {
            errors.lock().unwrap().push(e)
        })
        .unwrap();
        assert_eq!(
            errors.into_inner().unwrap(),
            vec![PERMISSION_DENIED.to_string()]
        );
    }

    #[test]
    fn write_loop_only_warns_about_a_silent_mic_while_system_audio_arrives() {
        let dir = tempfile::tempdir().unwrap();
        let system_sound = AtomicBool::new(false);
        let system = WavSink::create(&dir.path().join("s.wav"), 16_000).unwrap();
        let (tx, rx) = mpsc::channel();
        tx.send(test_audio(SAMPLE_RATE, vec![0.5f32; 100])).unwrap();
        drop(tx);
        write_loop(
            rx,
            system,
            1,
            Track::System,
            Some(&system_sound),
            &|_| {},
            &|_| {},
        )
        .unwrap();

        let mic = WavSink::create(&dir.path().join("a.wav"), 16_000).unwrap();
        let (tx, rx) = mpsc::channel();
        for chunk in vec![0.0f32; 33_600].chunks(1_600) {
            tx.send(test_audio(SAMPLE_RATE, chunk.to_vec())).unwrap();
        }
        drop(tx);
        let errors = std::sync::Mutex::new(Vec::new());
        write_loop(rx, mic, 1, Track::Mic, Some(&system_sound), &|_| {}, &|e| {
            errors.lock().unwrap().push(e)
        })
        .unwrap();
        assert_eq!(errors.into_inner().unwrap(), vec![MIC_SILENT.to_string()]);
    }

    #[test]
    fn write_loop_mic_ignores_silence_after_real_audio() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.wav");
        let sink = WavSink::create(&path, 16_000).unwrap();
        let (tx, rx) = mpsc::channel();
        tx.send(test_audio(SAMPLE_RATE, vec![0.5f32; 100])).unwrap();
        let frames = (16_000.0 * 3.0) as usize;
        for chunk in vec![0.0f32; frames].chunks(1_600) {
            tx.send(test_audio(SAMPLE_RATE, chunk.to_vec())).unwrap();
        }
        drop(tx);
        let errors = std::sync::Mutex::new(Vec::new());
        write_loop(rx, sink, 1, Track::Mic, None, &|_| {}, &|e| {
            errors.lock().unwrap().push(e)
        })
        .unwrap();
        assert!(errors.into_inner().unwrap().is_empty());
    }

    #[test]
    fn write_loop_does_not_flag_a_system_track_without_callbacks() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.wav");
        let sink = WavSink::create(&path, 16_000).unwrap();
        let (tx, rx) = mpsc::channel();
        let errors = std::sync::Mutex::new(Vec::new());
        thread::scope(|scope| {
            let handle = scope.spawn(|| {
                write_loop(rx, sink, 1, Track::System, None, &|_| {}, &|e| {
                    errors.lock().unwrap().push(e)
                })
            });
            thread::sleep(Duration::from_millis(300));
            drop(tx);
            handle.join().unwrap().unwrap();
        });
        assert!(errors.into_inner().unwrap().is_empty());
    }

    #[test]
    fn write_loop_warns_instead_of_blocking_when_the_mic_is_muted() {
        let dir = tempfile::tempdir().unwrap();
        let frames = (16_000.0 * 2.1) as usize;
        for system_sound in [None, Some(AtomicBool::new(false))] {
            let path = dir.path().join(if system_sound.is_some() {
                "online-muted.wav"
            } else {
                "in-person-muted.wav"
            });
            let sink = WavSink::create(&path, 16_000).unwrap();
            let (tx, rx) = mpsc::channel();
            for chunk in vec![0.0f32; frames].chunks(1_600) {
                tx.send(test_audio(SAMPLE_RATE, chunk.to_vec())).unwrap();
            }
            drop(tx);
            let errors = std::sync::Mutex::new(Vec::new());
            write_loop_with_callbacks(
                rx,
                sink,
                1,
                Track::Mic,
                system_sound.as_ref(),
                None,
                WriteCallbacks {
                    on_level: &|_| {},
                    on_error: &|e| errors.lock().unwrap().push(e),
                    mic_muted: &|| true,
                },
            )
            .unwrap();
            assert_eq!(errors.into_inner().unwrap(), vec![MIC_SILENT.to_string()]);
        }
    }

    #[test]
    fn buffer_pool_recycles_allocations_across_write_loop() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("recycled.wav");
        let t0 = Instant::now();
        let clock = Arc::new(ActiveClock::new(t0));
        let (tx, rx) = mpsc::sync_channel(CAPTURE_QUEUE_CAPACITY);
        let pool = BufferPool::new();
        let input = AudioInput {
            tx,
            clock,
            dropped: Arc::default(),
            pool: Arc::clone(&pool),
        };
        let mut seen_ptrs = std::collections::HashSet::new();
        for i in 0..RECYCLE_POOL_CAPACITY {
            input.send_at(
                SAMPLE_RATE,
                || t0 + Duration::from_millis((i as u64 + 1) * 10),
                |buf| {
                    seen_ptrs.insert(buf.as_ptr() as usize);
                    buf.extend_from_slice(&[0.25; 160]);
                },
            );
        }
        drop(input);
        let sink = WavSink::create(&path, SAMPLE_RATE).unwrap();
        write_loop_with_callbacks(
            rx,
            sink,
            1,
            Track::Mic,
            None,
            Some(&pool),
            WriteCallbacks {
                on_level: &|_| {},
                on_error: &|e| panic!("unexpected error: {e}"),
                mic_muted: &|| false,
            },
        )
        .unwrap();
        let recycled = pool.take();
        assert!(recycled.capacity() >= RECYCLE_BUFFER_CAPACITY);
        assert!(seen_ptrs.contains(&(recycled.as_ptr() as usize)));
    }

    #[test]
    fn rms_and_write_loop_ignore_non_finite_samples() {
        assert!(rms(&[f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0.5]).is_finite());
        assert!((rms(&[f32::NAN, 1.0, f32::INFINITY, 1.0]) - (0.5f32).sqrt()).abs() < 1e-6);

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("non_finite.wav");
        let sink = WavSink::create(&path, 16_000).unwrap();
        let (tx, rx) = mpsc::channel();
        tx.send(test_audio(
            16_000,
            vec![f32::NAN, 0.5, f32::INFINITY, -0.5, f32::NEG_INFINITY],
        ))
        .unwrap();
        drop(tx);
        let levels = Mutex::new(Vec::new());
        write_loop_with_callbacks(
            rx,
            sink,
            1,
            Track::Mic,
            None,
            None,
            WriteCallbacks {
                on_level: &|level| levels.lock().unwrap().push(level),
                on_error: &|_| {},
                mic_muted: &|| false,
            },
        )
        .unwrap();
        let levels = levels.into_inner().unwrap();
        assert_eq!(levels.len(), 1);
        assert!(levels[0].is_finite() && levels[0] > 0.0);
    }

    #[cfg(target_os = "macos")]
    #[test]
    #[ignore]
    fn macos_live_microphone_unmutes_captures_audio_and_restores_mute() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mic.wav");
        let was_muted = crate::macos_tap::is_input_muted(None);
        let clock = Arc::new(ActiveClock::new(Instant::now()));
        let (draft_tx, draft_rx) = mpsc::channel();
        let max_level = Arc::new(Mutex::new(0.0f32));
        let max_level_cb = Arc::clone(&max_level);
        let errors = Arc::new(Mutex::new(Vec::new()));
        let errors_cb = Arc::clone(&errors);

        let recorder = Recorder::start(
            RecordingTrack {
                kind: Track::Mic,
                path: &path,
                preferred_device: None,
            },
            clock,
            Some(draft_tx),
            None,
            move |rms| {
                let mut peak = max_level_cb.lock().unwrap();
                if rms > *peak {
                    *peak = rms;
                }
            },
            move |err| errors_cb.lock().unwrap().push(err),
        )
        .unwrap();

        thread::sleep(Duration::from_millis(1_500));
        let (duration, sound) = recorder.stop_with_sound().unwrap();

        let draft_nonzero = draft_rx
            .into_iter()
            .flat_map(|chunk| chunk.pcm)
            .filter(|&sample| sample != 0.0)
            .count();
        let peak = *max_level.lock().unwrap();
        let recorded_errors = errors.lock().unwrap().clone();

        assert!(
            recorded_errors.is_empty(),
            "unexpected errors: {recorded_errors:?}"
        );
        assert!(duration >= 1.0, "expected >= 1s duration, got {duration}");
        assert!(sound, "expected recorded mic audio to have sound");
        assert!(peak > 0.0, "expected non-zero mic RMS level, got {peak}");
        assert!(
            draft_nonzero > 0,
            "expected non-zero DraftAudio PCM samples"
        );
        assert!(has_sound(&path), "expected WAV on disk to have sound");
        assert_eq!(crate::macos_tap::is_input_muted(None), was_muted);
    }
}
