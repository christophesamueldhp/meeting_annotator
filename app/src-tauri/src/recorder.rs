use std::fs::{self, File, OpenOptions};
use std::io::{BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender};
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

pub struct ActiveClock(Mutex<ClockState>);

struct ClockState {
    started_at: Instant,
    paused_at: Option<Instant>,
    paused_total: Duration,
    resumed_at: Option<Instant>,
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
        Self(Mutex::new(ClockState {
            started_at,
            paused_at: None,
            paused_total: Duration::ZERO,
            resumed_at: None,
        }))
    }

    pub fn is_paused(&self) -> bool {
        lock(&self.0).paused_at.is_some()
    }

    pub fn pause(&self) -> f64 {
        self.pause_at(Instant::now).as_secs_f64()
    }

    fn pause_at(&self, now: impl FnOnce() -> Instant) -> Duration {
        let mut state = lock(&self.0);
        let now = *state.paused_at.get_or_insert_with(now);
        state.elapsed_at(now)
    }

    pub fn resume(&self) -> f64 {
        self.resume_at(Instant::now).as_secs_f64()
    }

    fn resume_at(&self, now: impl FnOnce() -> Instant) -> Duration {
        let mut state = lock(&self.0);
        let now = now();
        if let Some(paused_at) = state.paused_at.take() {
            state.paused_total += now.saturating_duration_since(paused_at);
            state.resumed_at = Some(now);
        }
        state.elapsed_at(now)
    }

    pub fn active_elapsed(&self) -> Duration {
        lock(&self.0).elapsed_at(Instant::now())
    }

    fn position_at(&self, now: impl FnOnce() -> Instant) -> Option<CapturePosition> {
        let state = lock(&self.0);
        if state.paused_at.is_some() {
            return None;
        }
        let now = now();
        Some(CapturePosition {
            elapsed: state.elapsed_at(now),
            resumed_at: state.resumed_at,
            since_resume: now
                .saturating_duration_since(state.resumed_at.unwrap_or(state.started_at)),
        })
    }
}

#[derive(Clone, Copy)]
struct CapturePosition {
    elapsed: Duration,
    resumed_at: Option<Instant>,
    since_resume: Duration,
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
    resumed_at: Option<Instant>,
    live: Option<SyncSender<DraftAudio>>,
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
            resumed_at: None,
            live: None,
        })
    }

    pub fn with_live(mut self, live: SyncSender<DraftAudio>) -> Self {
        self.live = Some(live);
        self
    }

    fn align(&mut self, position: CapturePosition, frames: usize) -> Result<()> {
        if self.resumed_at != position.resumed_at {
            let next = StreamResampler::new(self.input_rate)?;
            let tail = std::mem::replace(&mut self.resampler, next).finish()?;
            self.append_live(tail)?;
            self.resumed_at = position.resumed_at;
            self.needs_align = true;
        }
        if self.needs_align {
            let chunk_seconds = frames as f64 / self.input_rate as f64;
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
        let pcm = self.resampler.push(mono)?;
        self.append_live(pcm)
    }

    fn append_live(&mut self, pcm: Vec<f32>) -> Result<()> {
        if pcm.is_empty() {
            return Ok(());
        }
        let start_frame = self.written;
        self.append(&pcm)?;
        if let Some(live) = &self.live {
            let _ = live.try_send(DraftAudio {
                start_frame,
                resumed_at: self.resumed_at,
                pcm,
            });
        }
        Ok(())
    }

    fn append(&mut self, pcm: &[f32]) -> Result<()> {
        for &s in pcm {
            self.writer.write_sample(to_i16(s))?;
        }
        self.written += pcm.len() as u64;
        self.unflushed += pcm.len();
        if self.unflushed >= SAMPLE_RATE as usize {
            self.writer.flush()?;
            self.unflushed = 0;
        }
        Ok(())
    }

    pub fn finish(self) -> Result<f64> {
        let Self {
            mut writer,
            resampler,
            mut written,
            ..
        } = self;
        let tail = resampler.finish()?;
        for &s in &tail {
            writer.write_sample(to_i16(s))?;
        }
        written += tail.len() as u64;
        writer.finalize()?;
        Ok(written as f64 / SAMPLE_RATE as f64)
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
    let mut pos = 12;
    let data_start = loop {
        if pos + 8 > head.len() {
            bail!("{} has no audio data", path.display());
        }
        let size = u32::from_le_bytes(head[pos + 4..pos + 8].try_into()?) as usize;
        if &head[pos..pos + 4] == b"data" {
            break (pos + 8) as u64;
        }
        pos += 8 + size + (size & 1);
    };
    let data_len = (file.metadata()?.len() - data_start) & !1;
    file.set_len(data_start + data_len)?;
    file.seek(SeekFrom::Start(4))?;
    file.write_all(&((data_start + data_len - 8) as u32).to_le_bytes())?;
    file.seek(SeekFrom::Start(data_start - 4))?;
    file.write_all(&(data_len as u32).to_le_bytes())?;
    file.sync_all()?;
    Ok(data_len as f64 / 2.0 / SAMPLE_RATE as f64)
}

pub fn downmix(interleaved: &[f32], channels: usize) -> Vec<f32> {
    if channels <= 1 {
        return interleaved.to_vec();
    }
    interleaved
        .chunks_exact(channels)
        .map(|frame| frame.iter().sum::<f32>() / channels as f32)
        .collect()
}

pub fn rms(pcm: &[f32]) -> f32 {
    if pcm.is_empty() {
        return 0.0;
    }
    (pcm.iter().map(|s| s * s).sum::<f32>() / pcm.len() as f32).sqrt()
}

pub fn mix(a: &Path, b: &Path, out: &Path) -> Result<()> {
    let mut ra = hound::WavReader::open(a)?;
    let mut rb = hound::WavReader::open(b)?;
    let tmp = out.with_extension("wav.tmp");
    let mut writer = WavWriter::create(&tmp, ra.spec())?;
    let mut sa = ra.samples::<i16>();
    let mut sb = rb.samples::<i16>();
    loop {
        let x = sa.next().transpose()?;
        let y = sb.next().transpose()?;
        if x.is_none() && y.is_none() {
            break;
        }
        let sum = x.unwrap_or(0) as i32 + y.unwrap_or(0) as i32;
        writer.write_sample(sum.clamp(i16::MIN as i32, i16::MAX as i32) as i16)?;
    }
    writer.finalize()?;
    fs::rename(&tmp, out)?;
    Ok(())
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

enum Msg {
    Audio(CapturePosition, Vec<f32>),
    Error(String),
}

pub(crate) struct AudioInput {
    tx: mpsc::Sender<Msg>,
    clock: Arc<ActiveClock>,
}

impl AudioInput {
    pub fn send(&self, read: impl FnOnce() -> Vec<f32>) {
        self.send_at(Instant::now, read);
    }

    fn send_at(&self, now: impl FnOnce() -> Instant, read: impl FnOnce() -> Vec<f32>) {
        if let Some(position) = self.clock.position_at(now) {
            let samples = read();
            if !samples.is_empty() {
                let _ = self.tx.send(Msg::Audio(position, samples));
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
    writer: JoinHandle<Result<f64>>,
    path: PathBuf,
    pub device: String,
}

impl Recorder {
    pub(crate) fn start(
        input: RecordingTrack<'_>,
        clock: Arc<ActiveClock>,
        live: Option<SyncSender<DraftAudio>>,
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
        let (tx, rx) = mpsc::channel();
        let audio = AudioInput { tx, clock };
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
            None => start_cpal(&device, track, audio)?,
        };
        #[cfg(not(target_os = "macos"))]
        let (stream, rate, channels) = start_cpal(&device, track, audio)?;

        let mut sink = WavSink::create(path, rate)?;
        if let Some(live) = live {
            sink = sink.with_live(live);
        }
        let writer = thread::spawn(move || {
            write_loop(
                rx,
                sink,
                channels,
                track,
                system_sound.as_deref(),
                &on_level,
                &on_error,
            )
        });
        Ok(Self {
            stream,
            writer,
            path: path.to_path_buf(),
            device: name,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn stop(self) -> Result<f64> {
        drop(self.stream);
        match self.writer.join() {
            Ok(Ok(duration)) => Ok(duration),
            _ => recover(&self.path),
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
    let err_tx = audio.tx.clone();
    let on_stream_error = move |e: cpal::Error| {
        if e.kind() == cpal::ErrorKind::Xrun {
            return;
        }
        let _ = err_tx.send(Msg::Error(format!("{} error: {e}", track.name())));
    };
    // CPAL enables WASAPI loopback when building an input stream on a playback device.
    let stream = match config.sample_format() {
        cpal::SampleFormat::F32 => device.build_input_stream(
            config.config(),
            move |data: &[f32], _: &cpal::InputCallbackInfo| {
                audio.send(|| data.to_vec());
            },
            on_stream_error,
            None,
        ),
        cpal::SampleFormat::I16 => {
            build_converting_stream::<i16>(device, config.config(), audio, on_stream_error)
        }
        #[cfg(target_os = "windows")]
        cpal::SampleFormat::U8 => {
            build_converting_stream::<u8>(device, config.config(), audio, on_stream_error)
        }
        #[cfg(target_os = "windows")]
        cpal::SampleFormat::I24 => {
            build_converting_stream::<cpal::I24>(device, config.config(), audio, on_stream_error)
        }
        #[cfg(target_os = "windows")]
        cpal::SampleFormat::I32 => {
            build_converting_stream::<i32>(device, config.config(), audio, on_stream_error)
        }
        #[cfg(target_os = "windows")]
        cpal::SampleFormat::I64 => {
            build_converting_stream::<i64>(device, config.config(), audio, on_stream_error)
        }
        #[cfg(target_os = "windows")]
        cpal::SampleFormat::F64 => {
            build_converting_stream::<f64>(device, config.config(), audio, on_stream_error)
        }
        other => bail!("Unsupported {} sample format {other:?}", track.name()),
    }
    .map_err(|e| start_err(track, e))?;
    stream.play().map_err(|e| start_err(track, e))?;
    Ok((
        InputStream::Cpal { _stream: stream },
        config.sample_rate(),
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
    device.build_input_stream(
        config,
        move |data: &[T], _| {
            audio.send(|| data.iter().map(|sample| sample.to_sample()).collect());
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

fn write_loop(
    rx: Receiver<Msg>,
    mut sink: WavSink,
    channels: usize,
    track: Track,
    system_sound: Option<&AtomicBool>,
    on_level: &dyn Fn(f32),
    on_error: &dyn Fn(String),
) -> Result<f64> {
    let mut last_level: Option<Instant> = None;
    let mut sum_sq = 0.0f32;
    let mut count = 0usize;
    let mut failed = false;
    let mic_silence_frames = sink.input_rate as u64 * MIC_SILENCE_CHECK.as_secs();
    let mut checking_mic = track == Track::Mic;
    let mut silent_frames = 0u64;
    while let Ok(msg) = rx.recv() {
        match msg {
            Msg::Audio(position, data) => {
                if failed {
                    continue;
                }
                let mut data = data.as_slice();
                if sink.resumed_at != position.resumed_at {
                    let active_frames = (position.since_resume.as_secs_f64()
                        * f64::from(sink.input_rate))
                    .round() as usize;
                    let trim = (data.len() / channels).saturating_sub(active_frames) * channels;
                    data = &data[trim..];
                    if data.is_empty() {
                        continue;
                    }
                    last_level = None;
                    sum_sq = 0.0;
                    count = 0;
                }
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
                            let online = system_sound.is_some_and(|s| s.load(Ordering::Relaxed));
                            on_error(
                                if online {
                                    MIC_SILENT
                                } else {
                                    PERMISSION_DENIED
                                }
                                .to_string(),
                            );
                            checking_mic = false;
                        }
                    }
                }
                sum_sq += mono.iter().map(|s| s * s).sum::<f32>();
                count += mono.len();
                if last_level.is_none_or(|t| t.elapsed() >= LEVEL_INTERVAL) {
                    on_level((sum_sq / count.max(1) as f32).sqrt());
                    last_level = Some(Instant::now());
                    sum_sq = 0.0;
                    count = 0;
                }
                if let Err(e) = sink
                    .align(position, mono.len())
                    .and_then(|()| sink.write(&mono))
                {
                    failed = true;
                    on_error(format!("Recording stopped: could not write audio ({e})"));
                }
            }
            Msg::Error(e) => on_error(e),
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

    fn test_audio(samples: Vec<f32>) -> Msg {
        Msg::Audio(
            CapturePosition {
                elapsed: Duration::ZERO,
                resumed_at: None,
                since_resume: Duration::ZERO,
            },
            samples,
        )
    }

    fn test_input(clock: &Arc<ActiveClock>) -> (AudioInput, Receiver<Msg>) {
        let (tx, rx) = mpsc::channel();
        (
            AudioInput {
                tx,
                clock: Arc::clone(clock),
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
    fn mix_clamps_to_i16_range() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.wav");
        let b = dir.path().join("b.wav");
        let out = dir.path().join("playback.wav");
        write_i16_wav(&a, &[30000, -30000]);
        write_i16_wav(&b, &[10000, -10000]);
        mix(&a, &b, &out).unwrap();
        assert_eq!(read_i16_wav(&out), vec![32767, -32768]);
    }

    #[test]
    fn downmix_averages_channels() {
        assert_eq!(downmix(&[1.0, 3.0, 2.0, 4.0], 2), vec![2.0, 3.0]);
        assert_eq!(downmix(&[0.5, 0.25], 1), vec![0.5, 0.25]);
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
        let (tx, rx) = mpsc::sync_channel(32);
        let mut sink = WavSink::create(&path, 16_000).unwrap().with_live(tx);
        let first = clock
            .position_at(|| t0 + Duration::from_millis(600))
            .unwrap();
        let later = clock
            .position_at(|| t0 + Duration::from_millis(760))
            .unwrap();
        sink.align(first, 1_600).unwrap();
        sink.write(&sine(16_000, 0.1, 1)).unwrap();
        sink.align(later, 1_600).unwrap();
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
        let (tx, rx) = mpsc::sync_channel(32);
        let mut sink = WavSink::create(&dir.path().join("a.wav"), 48_000)
            .unwrap()
            .with_live(tx);
        for chunk in sine(48_000, 1.0, 1).chunks(4_800) {
            sink.write(chunk).unwrap();
        }
        sink.finish().unwrap();
        let forwarded: usize = rx.try_iter().map(|c| c.pcm.len()).sum();
        assert!((14_000..=16_000).contains(&forwarded), "{forwarded}");

        let (tx, rx) = mpsc::sync_channel(32);
        drop(rx);
        let mut sink = WavSink::create(&dir.path().join("b.wav"), 16_000)
            .unwrap()
            .with_live(tx);
        sink.write(&sine(16_000, 0.1, 1)).unwrap();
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
        mic.send_at(|| at(100), || vec![0.25; 1_600]);
        system.send_at(|| at(100), || vec![0.25; 4_800]);
        clock.pause_at(|| at(100));
        for input in [&mic, &system] {
            input.send_at(|| at(3_100), || panic!("paused capture was read"));
        }
        clock.resume_at(|| at(5_100));
        mic.send_at(
            || at(5_120),
            || [&[-0.8; 1_280][..], &[0.25; 320][..]].concat(),
        );
        mic.send_at(|| at(5_250), || vec![0.25; 2_080]);
        mic.send_at(|| at(5_270), || vec![0.8; 320]);
        system.send_at(|| at(5_270), || vec![0.8; 960]);
        drop((mic, system));

        let (tx, rx) = mpsc::sync_channel(32);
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
        mic.send_at(|| at(750), || vec![0.0; 12_000]);
        clock.pause_at(|| at(750));
        mic.send_at(|| at(4_750), || vec![0.0; 64_000]);
        system.send_at(|| at(4_750), || vec![0.5; 64_000]);
        clock.resume_at(|| at(4_750));
        mic.send_at(|| at(5_750), || vec![0.0; 16_000]);
        mic.send_at(|| at(6_000), || vec![0.5; 4_000]);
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
        let (tx, rx) = mpsc::sync_channel(4);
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
    fn a_full_draft_channel_does_not_block_or_lose_recorded_audio() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.wav");
        let (tx, rx) = mpsc::sync_channel(1);
        let (done, result) = mpsc::sync_channel(1);
        let writer = thread::spawn(move || {
            let mut sink = WavSink::create(&path, 16_000).unwrap().with_live(tx);
            for _ in 0..2 {
                sink.write(&sine(16_000, 0.1, 1)).unwrap();
            }
            done.send(sink.finish().unwrap()).unwrap();
        });
        assert_eq!(result.recv_timeout(Duration::from_secs(2)).unwrap(), 0.2);
        assert_eq!(rx.try_iter().count(), 1);
        writer.join().unwrap();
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
            tx.send(test_audio(chunk.to_vec())).unwrap();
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
            tx.send(test_audio(chunk.to_vec())).unwrap();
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
        tx.send(test_audio(vec![0.5f32; 100])).unwrap();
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
            tx.send(test_audio(chunk.to_vec())).unwrap();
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
        tx.send(test_audio(vec![0.5f32; 100])).unwrap();
        let frames = (16_000.0 * 3.0) as usize;
        for chunk in vec![0.0f32; frames].chunks(1_600) {
            tx.send(test_audio(chunk.to_vec())).unwrap();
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
}
