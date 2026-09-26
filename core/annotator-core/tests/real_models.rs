//! Integration tests with small real models. Run with:
//! `cargo test --release -p annotator-core --test real_models -- --ignored`
//! Models download into `ModelStore::default_dir()` on first use (about 70 MB).

use std::path::PathBuf;

use annotator_core::audio;
use annotator_core::models::ModelStore;
use annotator_core::vad::{SileroVad, VoiceDetector};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name)
}

fn store() -> ModelStore {
    ModelStore::new(ModelStore::default_dir()).unwrap()
}

#[test]
#[ignore]
fn vad_finds_both_utterances() {
    let pcm = audio::load_16k(&fixture("two_speakers.wav")).unwrap();
    let vad = SileroVad::new(&store().path("silero-vad").unwrap()).unwrap();
    let regions = vad.regions(&pcm).unwrap();
    let speech: f64 = regions.iter().map(|r| r.end - r.start).sum();
    assert!(speech > 8.0, "only {speech:.1} s of speech in {regions:?}");
    assert!(regions[0].start > 0.5 && regions[0].start < 2.0, "{regions:?}");
}

use annotator_core::diarize::{Diarizer, SherpaDiarizer};

fn diarizer() -> SherpaDiarizer {
    let s = store();
    SherpaDiarizer::new(&s.path("pyannote-seg-3.0").unwrap(), &s.path("campplus-zh-en").unwrap(), 4, 0.9, 5.0)
}

#[test]
#[ignore]
fn diarizer_separates_two_speakers_when_count_is_given() {
    let pcm = audio::load_16k(&fixture("two_speakers.wav")).unwrap();
    let turns = diarizer().diarize(&pcm, Some(2)).unwrap();
    let speakers: std::collections::HashSet<usize> = turns.iter().map(|t| t.speaker).collect();
    assert_eq!(speakers.len(), 2, "{turns:?}");
    assert_eq!(turns[0].speaker, 0);
}

use annotator_core::asr::whisper::WhisperEngine;
use annotator_core::asr::{AsrEngine, AsrOptions};

fn tiny_whisper() -> WhisperEngine {
    WhisperEngine::load(&store().path("whisper-tiny-q5_1").unwrap(), "whisper-tiny-q5_1", 4).unwrap()
}

#[test]
#[ignore]
fn whisper_transcribes_a_clip() {
    let pcm = audio::load_16k(&fixture("two_speakers.wav")).unwrap();
    let text = tiny_whisper().transcribe(audio::slice(&pcm, 0.8, 9.0), &AsrOptions::default()).unwrap();
    assert!(!text.trim().is_empty());
}

use annotator_core::live::LiveSession;
use annotator_core::vad::SileroStream;

#[test]
#[ignore]
fn live_session_emits_both_utterances() {
    let pcm = audio::load_16k(&fixture("two_speakers.wav")).unwrap();
    let asr = tiny_whisper();
    let vad = SileroStream::new(&store().path("silero-vad").unwrap(), 0.5, 10.0).unwrap();
    let mut session = LiveSession::new(&asr, Box::new(vad), AsrOptions::default());
    let mut events = Vec::new();
    for chunk in pcm.chunks(1_600) {
        events.extend(session.push(chunk).into_iter().map(Result::unwrap));
    }
    events.extend(session.finish().into_iter().map(Result::unwrap));
    assert!(events.len() >= 2, "{events:?}");
    assert!(events.windows(2).all(|w| w[0].start <= w[1].start));
    assert!((0.5..2.5).contains(&events[0].start), "{events:?}");
    assert!(events.iter().any(|e| (8.5..11.0).contains(&e.start)), "{events:?}");
}
