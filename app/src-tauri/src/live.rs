//! Live draft: transcribes each finished utterance of one track while recording.

use std::path::PathBuf;
use std::sync::mpsc::Receiver;
use std::thread;
use std::time::Duration;

use annotator_core::asr::AsrOptions;
use annotator_core::asr::openrouter::{LIVE_MODEL, OpenRouterEngine};
use annotator_core::live::LiveSession;
use annotator_core::vad::SileroStream;
use serde::Serialize;

use crate::recorder::Track;

/// Same endpointing as the CLI's `live` command.
const MIN_SILENCE_S: f32 = 0.5;
const MAX_SPEECH_S: f32 = 10.0;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DraftLine {
    pub track: Track,
    pub start: f64,
    pub end: f64,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum LiveMsg {
    Line(DraftLine),
    /// Sent once when transcription starts failing; a later line means it recovered.
    Error(String),
}

/// Runs until the recorder closes the channel.
pub fn run(
    mut session: LiveSession,
    track: Track,
    audio: Receiver<Vec<f32>>,
    emit: &dyn Fn(LiveMsg),
) {
    let mut failing = false;
    for chunk in audio {
        for result in session.push(&chunk) {
            match result {
                Ok(e) => {
                    failing = false;
                    emit(LiveMsg::Line(DraftLine {
                        track,
                        start: e.start,
                        end: e.end,
                        text: e.text,
                    }));
                }
                Err(e) => {
                    if !failing {
                        emit(LiveMsg::Error(e.to_string()));
                    }
                    failing = true;
                }
            }
        }
    }
}

/// Starts the live draft for one track on its own thread. The unfinished last utterance is
/// dropped at Stop, because the draft is discarded anyway.
pub fn spawn(
    track: Track,
    api_key: String,
    vad_model: PathBuf,
    audio: Receiver<Vec<f32>>,
    emit: impl Fn(LiveMsg) + Send + 'static,
) {
    thread::spawn(move || {
        // The final pass's retry backoff would delay "Live draft unavailable" and recovery
        // far too long for a live draft; fail and retry immediately instead.
        let engines = OpenRouterEngine::new(LIVE_MODEL, &api_key)
            .map(|e| e.with_backoff(Duration::ZERO))
            .and_then(|asr| {
                Ok((
                    asr,
                    SileroStream::new(&vad_model, MIN_SILENCE_S, MAX_SPEECH_S)?,
                ))
            });
        match engines {
            Ok((asr, vad)) => run(
                LiveSession::new(&asr, Box::new(vad), AsrOptions::default()),
                track,
                audio,
                &emit,
            ),
            Err(e) => {
                // Errors are dropped until the recording is registered; the first chunk means
                // the recorder is running, so emitting after it reaches the subscribed UI.
                let _ = audio.recv();
                emit(LiveMsg::Error(e.to_string()));
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::sync::mpsc;

    use annotator_core::asr::AsrEngine;
    use annotator_core::vad::{StreamingVad, Utterance};

    use super::*;

    /// One utterance per pushed chunk, one second apart.
    struct PerChunk(f64);
    impl StreamingVad for PerChunk {
        fn push(&mut self, pcm: &[f32]) -> Vec<Utterance> {
            let start = self.0;
            self.0 += 1.0;
            vec![(start, pcm.to_vec())]
        }
        fn flush(&mut self) -> Vec<Utterance> {
            Vec::new()
        }
    }

    /// Replies with the scripted results in order; `None` is an error.
    struct Script(Mutex<Vec<Option<&'static str>>>);
    impl AsrEngine for Script {
        fn transcribe(
            &self,
            _clip: &[f32],
            _o: &AsrOptions,
            _cancel: &annotator_core::pipeline::CancelToken,
        ) -> annotator_core::Result<String> {
            match self.0.lock().unwrap().remove(0) {
                Some(text) => Ok(text.into()),
                None => Err(annotator_core::Error::Asr("offline".into())),
            }
        }
        fn name(&self) -> String {
            "script".into()
        }
    }

    #[test]
    fn emits_labelled_lines_and_one_error_per_failure_streak() {
        let asr = Script(Mutex::new(vec![
            Some("rapat dimulai"),
            None,
            None,
            Some("lanjut ke agenda"),
            None,
        ]));
        let session = LiveSession::new(&asr, Box::new(PerChunk(0.0)), AsrOptions::default());
        let (tx, rx) = mpsc::channel();
        for _ in 0..5 {
            tx.send(vec![0.0f32; 16_000]).unwrap();
        }
        drop(tx);
        let got = Mutex::new(Vec::new());
        run(session, Track::System, rx, &|m| got.lock().unwrap().push(m));
        let got = got.into_inner().unwrap();
        let summary: Vec<String> = got
            .iter()
            .map(|m| match m {
                LiveMsg::Line(l) => format!("{:?} {}-{} {}", l.track, l.start, l.end, l.text),
                LiveMsg::Error(_) => "error".into(),
            })
            .collect();
        assert_eq!(
            summary,
            vec![
                "System 0-1 rapat dimulai",
                "error",
                "System 3-4 lanjut ke agenda",
                "error",
            ]
        );
    }
}
