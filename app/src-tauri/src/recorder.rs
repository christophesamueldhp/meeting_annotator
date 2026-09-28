//! Microphone and system-audio recording to crash-safe 16 kHz mono WAVs.

use std::fs::{self, File, OpenOptions};
use std::io::{BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use annotator_core::audio::{SAMPLE_RATE, StreamResampler};
use anyhow::{Context, Result, anyhow, bail};
use cpal::Sample;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use hound::{SampleFormat, WavSpec, WavWriter};
use serde::Serialize;

/// The source a recorder captures.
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

pub struct WavSink {
    writer: WavWriter<BufWriter<File>>,
    resampler: StreamResampler,
    input_rate: u32,
    unflushed: usize,
    written: u64,
    /// Start of the recording; taken when the first audio arrives.
    t0: Option<Instant>,
    live: Option<Sender<Vec<f32>>>,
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
            t0: None,
            live: None,
        })
    }

    /// Pads the file with silence from `t0` to the first audio, so tracks started together line up.
    pub fn aligned_to(mut self, t0: Instant) -> Self {
        self.t0 = Some(t0);
        self
    }

    /// Also sends the 16 kHz audio to `live`; a receiver that has gone away is ignored.
    pub fn with_live(mut self, live: Sender<Vec<f32>>) -> Self {
        self.live = Some(live);
        self
    }

    /// Mono samples at the input rate.
    pub fn write(&mut self, mono: &[f32]) -> Result<()> {
        if let Some(t0) = self.t0.take() {
            // The chunk has just arrived, so its capture began one chunk length ago.
            let lead = t0.elapsed().as_secs_f64() - mono.len() as f64 / self.input_rate as f64;
            let pad = vec![0.0; (lead.max(0.0) * SAMPLE_RATE as f64) as usize];
            self.append(&pad)?;
            // Live-draft times must be relative to t0 too, so the lead silence counts as audio.
            if let Some(live) = &self.live {
                let _ = live.send(pad);
            }
        }
        let pcm = self.resampler.push(mono)?;
        self.append(&pcm)?;
        if let Some(live) = &self.live {
            let _ = live.send(pcm);
        }
        Ok(())
    }

    fn append(&mut self, pcm: &[f32]) -> Result<()> {
        for &s in pcm {
            self.writer.write_sample(to_i16(s))?;
        }
        self.written += pcm.len() as u64;
        self.unflushed += pcm.len();
        // flush rewrites the header sizes so the file stays readable; recover() restores
        // anything written after the last flush
        if self.unflushed >= SAMPLE_RATE as usize {
            self.writer.flush()?;
            self.unflushed = 0;
        }
        Ok(())
    }

    /// Flushes the resampler, finalizes the file and returns its duration in seconds.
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

/// Repairs a recording written by `WavSink` after a crash: the RIFF and data sizes are
/// rewritten from the file length. Returns the duration in seconds.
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
    let data_len = (file.metadata()?.len() - data_start) & !1; // whole 16-bit samples only
    file.set_len(data_start + data_len)?;
    file.seek(SeekFrom::Start(4))?;
    file.write_all(&((data_start + data_len - 8) as u32).to_le_bytes())?;
    file.seek(SeekFrom::Start(data_start - 4))?;
    file.write_all(&(data_len as u32).to_le_bytes())?;
    file.sync_all()?;
    Ok(data_len as f64 / 2.0 / SAMPLE_RATE as f64)
}

/// Interleaved frames to mono by averaging the channels.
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

/// Sums `a` and `b` sample-by-sample into `out`, clamped to i16 range, continuing with
/// whichever file is longer. Streams both files, so memory use stays constant. Writes to a
/// temporary file next to `out` and renames it over `out`, so a crash never leaves a
/// half-written file.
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

/// Error texts the UI recognizes to offer opening the macOS privacy settings.
pub const PERMISSION_DENIED: &str = "microphone-permission-denied";
pub const SYSTEM_PERMISSION_DENIED: &str = "system-audio-permission-denied";
const LEVEL_INTERVAL: Duration = Duration::from_millis(100);
/// How long the microphone must be exactly silent (real mics always carry some noise) before
/// we suspect macOS denied access without reporting an error.
const MIC_SILENCE_CHECK: Duration = Duration::from_secs(2);
/// How long system audio may go without a single callback before we suspect a denied Core
/// Audio tap; an allowed tap delivers buffers (zeros during silence) continuously.
const SYSTEM_PERMISSION_TIMEOUT: Duration = Duration::from_secs(3);

enum Msg {
    Audio(Vec<f32>),
    Error(String),
}

pub struct Recorder {
    stream: cpal::Stream,
    writer: JoinHandle<Result<f64>>,
    path: PathBuf,
    pub device: String,
}

impl Recorder {
    /// Starts capturing `track` into `path`. The file is padded to begin at `t0`, and `live`
    /// receives the 16 kHz audio as it is written.
    pub fn start(
        track: Track,
        path: &Path,
        t0: Instant,
        live: Option<Sender<Vec<f32>>>,
        on_level: impl Fn(f32) + Send + 'static,
        on_error: impl Fn(String) + Send + 'static,
    ) -> Result<Self> {
        let host = cpal::default_host();
        let device = match track {
            Track::Mic => host
                .default_input_device()
                .context("No microphone found. Connect one and try again.")?,
            // An input stream on an output device records it through a Core Audio process tap.
            Track::System => host
                .default_output_device()
                .context("No sound output device found, so system audio can't be recorded.")?,
        };
        let name = device
            .description()
            .map(|d| d.name().to_string())
            .unwrap_or_else(|_| track.name().into());
        // cpal taps only output-only devices; on one that also has a microphone (USB headsets,
        // AirPods) it would record that microphone instead of the system audio.
        if track == Track::System && device.supports_input() {
            bail!(
                "System audio can't be recorded from {name} because it also has a microphone. \
                 Switch the sound output to other speakers or headphones, or record in person."
            );
        }
        let config = match track {
            Track::Mic => device.default_input_config(),
            Track::System => device.default_output_config(),
        }
        .map_err(|e| start_err(track, e))?;
        let channels = config.channels() as usize;
        let mut sink = WavSink::create(path, config.sample_rate())?.aligned_to(t0);
        if let Some(live) = live {
            sink = sink.with_live(live);
        }
        let (tx, rx) = mpsc::channel();
        let err_tx = tx.clone();
        let on_stream_error = move |e: cpal::Error| {
            if e.kind() == cpal::ErrorKind::Xrun {
                return; // CPU overload glitch; the recording should keep running
            }
            let _ = err_tx.send(Msg::Error(format!("{} error: {e}", track.name())));
        };
        let stream = match config.sample_format() {
            cpal::SampleFormat::F32 => device.build_input_stream(
                config.config(),
                move |data: &[f32], _: &cpal::InputCallbackInfo| {
                    let _ = tx.send(Msg::Audio(data.to_vec()));
                },
                on_stream_error,
                None,
            ),
            cpal::SampleFormat::I16 => device.build_input_stream(
                config.config(),
                move |data: &[i16], _: &cpal::InputCallbackInfo| {
                    let _ = tx.send(Msg::Audio(
                        data.iter().map(|s| s.to_sample::<f32>()).collect(),
                    ));
                },
                on_stream_error,
                None,
            ),
            other => bail!("Unsupported {} sample format {other:?}", track.name()),
        }
        .map_err(|e| start_err(track, e))?;
        stream.play().map_err(|e| start_err(track, e))?;
        // Spawned only after play() succeeds, so a failed play() doesn't leave an orphaned writer thread.
        let writer = thread::spawn(move || {
            write_loop(
                rx,
                sink,
                channels,
                track,
                SYSTEM_PERMISSION_TIMEOUT,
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

    /// Stops capture and returns the duration; falls back to header recovery if the
    /// writer failed, so the audio already on disk is kept.
    pub fn stop(self) -> Result<f64> {
        drop(self.stream); // ends the callbacks, which closes the channel
        match self.writer.join() {
            Ok(Ok(duration)) => Ok(duration),
            _ => recover(&self.path),
        }
    }
}

fn start_err(track: Track, e: cpal::Error) -> anyhow::Error {
    let denied = e.kind() == cpal::ErrorKind::PermissionDenied;
    match (track, denied) {
        (Track::Mic, true) => anyhow!(PERMISSION_DENIED),
        (Track::System, true) => anyhow!(SYSTEM_PERMISSION_DENIED),
        (Track::Mic, false) => anyhow!("Microphone error: {e}"),
        (Track::System, false) => {
            anyhow!("System audio error: {e}. Online meetings need macOS 14.6 or later.")
        }
    }
}

fn write_loop(
    rx: Receiver<Msg>,
    mut sink: WavSink,
    channels: usize,
    track: Track,
    system_timeout: Duration,
    on_level: &dyn Fn(f32),
    on_error: &dyn Fn(String),
) -> Result<f64> {
    let mut last_level: Option<Instant> = None;
    let mut sum_sq = 0.0f32;
    let mut count = 0usize;
    let mut failed = false;
    // Mic: watch for exact silence until either real audio arrives or the check fires.
    let mic_silence_frames = sink.input_rate as u64 * MIC_SILENCE_CHECK.as_secs();
    let mut checking_mic = track == Track::Mic;
    let mut silent_frames = 0u64;
    // System: watch for the first callback until either it arrives or the check fires.
    let mut system_deadline = (track == Track::System).then(|| Instant::now() + system_timeout);
    loop {
        let msg = match system_deadline {
            Some(deadline) => {
                match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                    Ok(msg) => msg,
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        on_error(SYSTEM_PERMISSION_DENIED.to_string());
                        system_deadline = None;
                        continue;
                    }
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                }
            }
            None => match rx.recv() {
                Ok(msg) => msg,
                Err(_) => break,
            },
        };
        match msg {
            Msg::Audio(data) => {
                system_deadline = None; // a callback arrived, so the tap isn't denied
                if failed {
                    continue; // drain the channel but stop touching the sink and the level meter
                }
                let mono = downmix(&data, channels);
                if checking_mic {
                    if mono.iter().any(|&s| s != 0.0) {
                        checking_mic = false;
                    } else {
                        silent_frames += mono.len() as u64;
                        if silent_frames >= mic_silence_frames {
                            on_error(PERMISSION_DENIED.to_string());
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
                if let Err(e) = sink.write(&mono) {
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
        std::mem::forget(sink); // simulates a crash right after create, before any write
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
        f.write_all(&vec![0u8; 3_201]).unwrap(); // 1600 samples + half a sample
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
        let t0 = Instant::now() - Duration::from_millis(600);
        let (tx, rx) = mpsc::channel();
        let mut sink = WavSink::create(&path, 16_000)
            .unwrap()
            .aligned_to(t0)
            .with_live(tx);
        // A 0.1 s chunk arriving 0.6 s after t0 started 0.5 s after it.
        sink.write(&sine(16_000, 0.1, 1)).unwrap();
        sink.write(&sine(16_000, 0.1, 1)).unwrap();
        // Collected before finish: the live draft must see the lead silence too, so its
        // timestamps stay relative to t0.
        let forwarded: Vec<f32> = rx.try_iter().flatten().collect();
        assert!(forwarded.len() >= 8_000 + 3_000, "{}", forwarded.len());
        assert!(forwarded[..7_900].iter().all(|&s| s == 0.0));
        let duration = sink.finish().unwrap();
        // 0.5 s lead + 0.2 s audio, with slack for the test's own run time
        assert!((0.7..0.9).contains(&duration), "{duration}");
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
        let forwarded: usize = rx.try_iter().map(|c| c.len()).sum();
        // the resampler holds back a short tail that only `finish` writes
        assert!((14_000..=16_000).contains(&forwarded), "{forwarded}");

        // A live thread that has gone away must not stop the recording.
        let (tx, rx) = mpsc::channel();
        drop(rx);
        let mut sink = WavSink::create(&dir.path().join("b.wav"), 16_000)
            .unwrap()
            .with_live(tx);
        sink.write(&sine(16_000, 0.1, 1)).unwrap();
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
        assert!(
            system.starts_with("System audio error") && system.contains("14.6"),
            "{system}"
        );
    }

    #[test]
    fn write_loop_writes_audio_reports_level_and_errors() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.wav");
        let sink = WavSink::create(&path, 48_000).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        for chunk in sine(48_000, 1.0, 2).chunks(9_600) {
            tx.send(Msg::Audio(chunk.to_vec())).unwrap();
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
            SYSTEM_PERMISSION_TIMEOUT,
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
            tx.send(Msg::Audio(chunk.to_vec())).unwrap();
        }
        drop(tx);
        let errors = std::sync::Mutex::new(Vec::new());
        write_loop(
            rx,
            sink,
            1,
            Track::Mic,
            SYSTEM_PERMISSION_TIMEOUT,
            &|_| {},
            &|e| errors.lock().unwrap().push(e),
        )
        .unwrap();
        assert_eq!(
            errors.into_inner().unwrap(),
            vec![PERMISSION_DENIED.to_string()]
        );
    }

    #[test]
    fn write_loop_mic_ignores_silence_after_real_audio() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.wav");
        let sink = WavSink::create(&path, 16_000).unwrap();
        let (tx, rx) = mpsc::channel();
        tx.send(Msg::Audio(vec![0.5f32; 100])).unwrap(); // one non-zero chunk ends the check
        let frames = (16_000.0 * 3.0) as usize;
        for chunk in vec![0.0f32; frames].chunks(1_600) {
            tx.send(Msg::Audio(chunk.to_vec())).unwrap();
        }
        drop(tx);
        let errors = std::sync::Mutex::new(Vec::new());
        write_loop(
            rx,
            sink,
            1,
            Track::Mic,
            SYSTEM_PERMISSION_TIMEOUT,
            &|_| {},
            &|e| errors.lock().unwrap().push(e),
        )
        .unwrap();
        assert!(errors.into_inner().unwrap().is_empty());
    }

    #[test]
    fn write_loop_flags_system_permission_denied_after_timeout() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.wav");
        let sink = WavSink::create(&path, 16_000).unwrap();
        let (tx, rx) = mpsc::channel();
        let errors = std::sync::Mutex::new(Vec::new());
        thread::scope(|scope| {
            let handle = scope.spawn(|| {
                write_loop(
                    rx,
                    sink,
                    1,
                    Track::System,
                    Duration::from_millis(100),
                    &|_| {},
                    &|e| errors.lock().unwrap().push(e),
                )
            });
            let deadline = Instant::now() + Duration::from_secs(2);
            while errors.lock().unwrap().is_empty() {
                assert!(
                    Instant::now() < deadline,
                    "timed out waiting for the permission error"
                );
                thread::sleep(Duration::from_millis(10));
            }
            drop(tx); // the loop keeps draining normally once the check has fired
            handle.join().unwrap().unwrap();
        });
        assert_eq!(
            errors.into_inner().unwrap(),
            vec![SYSTEM_PERMISSION_DENIED.to_string()]
        );
    }

    #[test]
    fn write_loop_system_audio_arriving_promptly_has_no_permission_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.wav");
        let sink = WavSink::create(&path, 16_000).unwrap();
        let (tx, rx) = mpsc::channel();
        tx.send(Msg::Audio(vec![0.0f32; 1_600])).unwrap(); // silence is fine; an allowed tap still calls back
        drop(tx);
        let errors = std::sync::Mutex::new(Vec::new());
        write_loop(
            rx,
            sink,
            1,
            Track::System,
            Duration::from_millis(100),
            &|_| {},
            &|e| errors.lock().unwrap().push(e),
        )
        .unwrap();
        assert!(errors.into_inner().unwrap().is_empty());
    }
}
