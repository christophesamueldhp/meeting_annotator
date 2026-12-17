use std::path::{Path, PathBuf};
use std::sync::Mutex;

use sherpa_onnx::{SileroVadModelConfig, VadModelConfig, VoiceActivityDetector};

use crate::aec::{self, EchoCancel};
use crate::audio::SAMPLE_RATE;
use crate::config;
use crate::pipeline::CancelToken;
use crate::{Error, Result};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Speech {
    pub start: f64,
    pub end: f64,
}

/// A finished utterance from a streaming VAD: start time (s) and its samples.
pub type Utterance = (f64, Vec<f32>);

/// Speech regions of a whole recording.
pub trait VoiceDetector: Send + Sync {
    fn regions(&self, pcm: &[f32]) -> Result<Vec<Speech>>;

    fn regions_with_echo(
        &self,
        mic: &[f32],
        reference: &[f32],
        mode: EchoCancel,
        cancel: &CancelToken,
    ) -> Result<Vec<Speech>> {
        self.regions(&aec::cancel_echo(mic, reference, mode, cancel)?)
    }
}

/// Utterance endpointing for live audio.
pub trait StreamingVad: Send {
    fn push(&mut self, pcm: &[f32]) -> Vec<Utterance>;
    /// Finish the pending utterance and reset the sample timeline for the next push.
    fn flush(&mut self) -> Vec<Utterance>;
}

const WINDOW: usize = 512;

pub struct SileroStream {
    vad: VoiceActivityDetector,
    pending: Vec<f32>,
}

impl SileroStream {
    /// With the live draft's endpointing.
    pub fn for_live_draft(model: &Path) -> Result<Self> {
        Self::new(model, config::LIVE_MIN_SILENCE_S, config::LIVE_MAX_SPEECH_S)
    }

    pub fn new(model: &Path, min_silence_s: f32, max_speech_s: f32) -> Result<Self> {
        let cfg = VadModelConfig {
            // SileroVadModelConfig::default() is all zeros, so every field is set explicitly.
            silero_vad: SileroVadModelConfig {
                model: Some(model.to_string_lossy().into_owned()),
                threshold: 0.5,
                min_silence_duration: min_silence_s,
                min_speech_duration: 0.25,
                window_size: WINDOW as _,
                max_speech_duration: max_speech_s,
            },
            sample_rate: SAMPLE_RATE as _,
            num_threads: 1,
            provider: Some("cpu".into()),
            debug: false,
            ..Default::default()
        };
        let vad = VoiceActivityDetector::create(&cfg, max_speech_s + 30.0)
            .ok_or_else(|| Error::Vad(format!("cannot load {}", model.display())))?;
        Ok(Self {
            vad,
            pending: Vec::new(),
        })
    }

    fn drain(&mut self) -> Vec<Utterance> {
        let mut out = Vec::new();
        while let Some(seg) = self.vad.front() {
            out.push((
                seg.start() as f64 / SAMPLE_RATE as f64,
                seg.samples().to_vec(),
            ));
            self.vad.pop();
        }
        out
    }
}

impl StreamingVad for SileroStream {
    fn push(&mut self, pcm: &[f32]) -> Vec<Utterance> {
        self.pending.extend_from_slice(pcm);
        let full = self.pending.len() / WINDOW * WINDOW;
        for window in self.pending[..full].chunks(WINDOW) {
            self.vad.accept_waveform(window);
        }
        self.pending.drain(..full);
        self.drain()
    }

    fn flush(&mut self) -> Vec<Utterance> {
        if !self.pending.is_empty() {
            let mut rest = std::mem::take(&mut self.pending);
            rest.resize(WINDOW, 0.0);
            self.vad.accept_waveform(&rest);
        }
        self.vad.flush();
        let result = self.drain();
        self.vad.reset();
        result
    }
}

/// Offline speech detection for a whole recording.
pub struct SileroVad {
    model: PathBuf,
    stream: Mutex<Option<SileroStream>>,
}

impl SileroVad {
    pub fn new(model: &Path) -> Result<Self> {
        if !model.exists() {
            return Err(Error::Vad(format!("model not found: {}", model.display())));
        }
        Ok(Self {
            model: model.to_path_buf(),
            stream: Mutex::new(None),
        })
    }
    fn detect(
        &self,
        feed: impl FnOnce(&mut dyn FnMut(&[f32])) -> Result<()>,
    ) -> Result<Vec<Speech>> {
        let mut cached = self
            .stream
            .lock()
            .map_err(|_| Error::Vad("detector lock poisoned".into()))?;
        let stream = match cached.as_mut() {
            Some(stream) => stream,
            None => cached.insert(SileroStream::new(&self.model, 0.25, 30.0)?),
        };
        stream.vad.reset();
        stream.pending.clear();
        let mut regions = Vec::new();
        let mut drain = |vad: &VoiceActivityDetector| {
            while let Some(seg) = vad.front() {
                let start = f64::from(seg.start()) / f64::from(SAMPLE_RATE);
                regions.push(Speech {
                    start,
                    end: start + f64::from(seg.n()) / f64::from(SAMPLE_RATE),
                });
                vad.pop();
            }
        };
        let mut tail = [0.0; WINDOW];
        let mut pending = 0;
        feed(&mut |mut pcm| {
            if pending != 0 {
                let take = (WINDOW - pending).min(pcm.len());
                tail[pending..pending + take].copy_from_slice(&pcm[..take]);
                pending += take;
                pcm = &pcm[take..];
                if pending < WINDOW {
                    return;
                }
                stream.vad.accept_waveform(&tail);
                drain(&stream.vad);
            }
            let (windows, rest) = pcm.as_chunks::<WINDOW>();
            for window in windows {
                stream.vad.accept_waveform(window);
                drain(&stream.vad);
            }
            pending = rest.len();
            tail[..pending].copy_from_slice(rest);
        })?;
        if pending > 0 {
            tail[pending..].fill(0.0);
            stream.vad.accept_waveform(&tail);
        }
        stream.vad.flush();
        drain(&stream.vad);
        Ok(regions)
    }
}

impl VoiceDetector for SileroVad {
    fn regions(&self, pcm: &[f32]) -> Result<Vec<Speech>> {
        self.detect(|emit| {
            emit(pcm);
            Ok(())
        })
    }

    fn regions_with_echo(
        &self,
        mic: &[f32],
        reference: &[f32],
        mode: EchoCancel,
        cancel: &CancelToken,
    ) -> Result<Vec<Speech>> {
        self.detect(|emit| aec::process_chunks(mic, reference, mode, cancel, emit))
    }
}
