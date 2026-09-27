//! Microphone recording to a crash-safe 16 kHz mono WAV.

use std::fs::{File, OpenOptions};
use std::io::{BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use annotator_core::audio::{SAMPLE_RATE, StreamResampler};
use anyhow::{Context, Result, anyhow, bail};
use cpal::Sample;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use hound::{SampleFormat, WavSpec, WavWriter};

pub struct WavSink {
    writer: WavWriter<BufWriter<File>>,
    resampler: StreamResampler,
    unflushed: usize,
    written: u64,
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
            unflushed: 0,
            written: 0,
        })
    }

    /// Mono samples at the input rate.
    pub fn write(&mut self, mono: &[f32]) -> Result<()> {
        let pcm = self.resampler.push(mono)?;
        for &s in &pcm {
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

/// Error text the UI recognizes to offer opening the macOS privacy settings.
pub const PERMISSION_DENIED: &str = "microphone-permission-denied";
const LEVEL_INTERVAL: Duration = Duration::from_millis(100);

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
    /// Starts recording the default input device into `path`.
    pub fn start(
        path: &Path,
        on_level: impl Fn(f32) + Send + 'static,
        on_error: impl Fn(String) + Send + 'static,
    ) -> Result<Self> {
        let device = cpal::default_host()
            .default_input_device()
            .context("No microphone found. Connect one and try again.")?;
        let name = device
            .description()
            .map(|d| d.name().to_string())
            .unwrap_or_else(|_| "Microphone".into());
        let config = device.default_input_config().map_err(mic_err)?;
        let channels = config.channels() as usize;
        let sink = WavSink::create(path, config.sample_rate())?;
        let (tx, rx) = mpsc::channel();
        let err_tx = tx.clone();
        let on_stream_error = move |e: cpal::Error| {
            if e.kind() == cpal::ErrorKind::Xrun {
                return; // CPU overload glitch; the recording should keep running
            }
            let _ = err_tx.send(Msg::Error(format!("Microphone error: {e}")));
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
            other => bail!("Unsupported microphone sample format {other:?}"),
        }
        .map_err(mic_err)?;
        stream.play().map_err(mic_err)?;
        // Spawned only after play() succeeds, so a failed play() doesn't leave an orphaned writer thread.
        let writer = thread::spawn(move || write_loop(rx, sink, channels, &on_level, &on_error));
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

fn mic_err(e: cpal::Error) -> anyhow::Error {
    if e.kind() == cpal::ErrorKind::PermissionDenied {
        anyhow!(PERMISSION_DENIED)
    } else {
        anyhow!("Microphone error: {e}")
    }
}

fn write_loop(
    rx: Receiver<Msg>,
    mut sink: WavSink,
    channels: usize,
    on_level: &dyn Fn(f32),
    on_error: &dyn Fn(String),
) -> Result<f64> {
    let mut last_level: Option<Instant> = None;
    let mut sum_sq = 0.0f32;
    let mut count = 0usize;
    let mut failed = false;
    for msg in rx {
        match msg {
            Msg::Audio(data) => {
                if failed {
                    continue; // drain the channel but stop touching the sink and the level meter
                }
                let mono = downmix(&data, channels);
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
        let duration = write_loop(rx, sink, 2, &|l| levels.lock().unwrap().push(l), &|e| {
            errors.lock().unwrap().push(e)
        })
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
}
