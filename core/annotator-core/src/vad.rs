use std::path::{Path, PathBuf};

use sherpa_onnx::{SileroVadModelConfig, VadModelConfig, VoiceActivityDetector};

use crate::audio::SAMPLE_RATE;
use crate::config;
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
}

/// Utterance endpointing for live audio.
pub trait StreamingVad: Send {
    fn push(&mut self, pcm: &[f32]) -> Vec<Utterance>;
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
            // sherpa drops a waveform shorter than one window, so pad the tail to WINDOW.
            let mut rest = std::mem::take(&mut self.pending);
            rest.resize(WINDOW, 0.0);
            self.vad.accept_waveform(&rest);
        }
        self.vad.flush();
        self.drain()
    }
}

/// Offline speech detection for a whole recording.
pub struct SileroVad {
    model: PathBuf,
}

impl SileroVad {
    pub fn new(model: &Path) -> Result<Self> {
        if !model.exists() {
            return Err(Error::Vad(format!("model not found: {}", model.display())));
        }
        Ok(Self {
            model: model.to_path_buf(),
        })
    }
}

impl VoiceDetector for SileroVad {
    fn regions(&self, pcm: &[f32]) -> Result<Vec<Speech>> {
        let mut stream = SileroStream::new(&self.model, 0.25, 30.0)?;
        // Only the times are kept: holding every utterance's samples would copy all the speech.
        let mut regions = Vec::new();
        let mut keep = |utterances: Vec<Utterance>| {
            regions.extend(utterances.into_iter().map(|(start, s)| Speech {
                start,
                end: start + s.len() as f64 / SAMPLE_RATE as f64,
            }))
        };
        for chunk in pcm.chunks(SAMPLE_RATE as usize * 10) {
            keep(stream.push(chunk));
        }
        keep(stream.flush());
        Ok(regions)
    }
}
