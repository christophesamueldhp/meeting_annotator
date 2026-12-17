use std::path::PathBuf;

use annotator_core::audio;
use annotator_core::models::ModelStore;
use annotator_core::vad::{SileroVad, VoiceDetector};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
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
    assert!(
        regions[0].start > 0.5 && regions[0].start < 2.0,
        "{regions:?}"
    );
}

#[test]
#[ignore]
fn streaming_aec_preserves_the_offline_vad_results() {
    use annotator_core::aec::{EchoCancel, cancel_echo};

    let mic = audio::load_16k(&fixture("dual_mic.wav")).unwrap();
    let system = audio::load_16k(&fixture("dual_system.wav")).unwrap();
    let vad = SileroVad::new(&store().ready_path("silero-vad").unwrap().unwrap()).unwrap();
    let cancel = CancelToken::default();
    let full = cancel_echo(&mic, &system, EchoCancel::Full, &cancel).unwrap();
    let reference = vad.regions(&full).unwrap();
    assert!(!reference.is_empty());
    assert_eq!(
        vad.regions_with_echo(&mic, &system, EchoCancel::Full, &cancel)
            .unwrap(),
        reference
    );
}

use annotator_core::diarize::{Diarizer, SherpaDiarizer};

fn diarizer() -> SherpaDiarizer {
    let s = store();
    SherpaDiarizer::new(
        &s.path("pyannote-seg-3.0").unwrap(),
        &s.path("campplus-zh-en").unwrap(),
        4,
        0.9,
        5.0,
    )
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

#[test]
#[ignore]
fn diarizer_separates_two_speakers_in_auto_mode() {
    let pcm = audio::load_16k(&fixture("two_speakers.wav")).unwrap();
    let turns = diarizer().diarize(&pcm, None).unwrap();
    let speakers: std::collections::HashSet<usize> = turns.iter().map(|t| t.speaker).collect();
    assert_eq!(speakers.len(), 2, "{turns:?}");
}

#[test]
#[ignore]
fn repeated_onnx_runs_reuse_models_and_reset_vad_timestamps() {
    let pcm = audio::load_16k(&fixture("two_speakers.wav")).unwrap();
    let store = store();
    let dir = tempfile::tempdir().unwrap();
    let model_copy = |key: &str| {
        let model = store
            .ready_path(key)
            .unwrap()
            .expect("verified local model");
        let path = dir.path().join(format!("{key}.onnx"));
        std::fs::copy(model, &path).unwrap();
        path
    };
    let vad_path = model_copy("silero-vad");
    let vad = SileroVad::new(&vad_path).unwrap();
    let expected = vad.regions(&pcm).unwrap();
    assert!(!expected.is_empty());
    std::fs::rename(vad_path, dir.path().join("used-vad.onnx")).unwrap();
    assert!(vad.regions(&vec![0.0; 17_001]).unwrap().is_empty());
    assert_eq!(vad.regions(&pcm).unwrap(), expected);

    let segmentation = model_copy("pyannote-seg-3.0");
    let embedding = model_copy("campplus-zh-en");
    let diarizer = SherpaDiarizer::new(&segmentation, &embedding, 2, 0.9, 5.0);
    let expected = diarizer.diarize(&pcm, Some(2)).unwrap();
    assert!(!expected.is_empty());
    let moved = dir.path().join("used-segmentation.onnx");
    std::fs::rename(&segmentation, &moved).unwrap();
    assert_eq!(diarizer.diarize(&pcm, Some(2)).unwrap(), expected);
    let single_speaker = diarizer.diarize(&pcm, Some(1)).unwrap();
    assert!(!single_speaker.is_empty());
    assert!(single_speaker.iter().all(|turn| turn.speaker == 0));
    assert_eq!(diarizer.diarize(&pcm, Some(2)).unwrap(), expected);
}

use annotator_core::asr::whisper::WhisperEngine;
use annotator_core::asr::{AsrEngine, AsrOptions};

fn tiny_whisper() -> WhisperEngine {
    WhisperEngine::load(
        &store().path("whisper-tiny-q5_1").unwrap(),
        "whisper-tiny-q5_1",
        4,
    )
    .unwrap()
}

#[test]
#[ignore]
fn whisper_transcribes_a_clip() {
    let pcm = audio::load_16k(&fixture("two_speakers.wav")).unwrap();
    let text = tiny_whisper()
        .transcribe(
            audio::slice(&pcm, 0.8, 9.0),
            &AsrOptions::default(),
            &CancelToken::default(),
        )
        .unwrap();
    assert!(!text.trim().is_empty());
}

use annotator_core::live::LiveSession;
use annotator_core::vad::{SileroStream, StreamingVad};

#[test]
#[ignore]
fn live_vad_flushes_pending_speech_and_restarts_its_sample_timeline() {
    let pcm = audio::load_16k(&fixture("two_speakers.wav")).unwrap();
    let model = store().path("silero-vad").unwrap();
    let mut vad = SileroStream::for_live_draft(&model).unwrap();
    let mut speech_through_pause = || {
        assert!(vad.push(&pcm[..40_123]).is_empty());
        vad.flush()
    };
    let before_pause = speech_through_pause();
    assert_eq!(before_pause.len(), 1);
    let after_resume = speech_through_pause();
    assert_eq!(before_pause, after_resume);
}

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
    assert!(
        events.iter().any(|e| (8.5..11.0).contains(&e.start)),
        "{events:?}"
    );
}

use annotator_core::pipeline::{self, CancelToken, Engines, Inputs, Options};

fn run_fixture(
    main: &str,
    system: Option<&str>,
    speakers: Option<usize>,
) -> annotator_core::transcript::Transcript {
    let s = store();
    let asr = tiny_whisper();
    let vad = SileroVad::new(&s.path("silero-vad").unwrap()).unwrap();
    let diarizer = diarizer();
    let engines = Engines {
        asr: &asr,
        diarizer: &diarizer,
        vad: &vad,
    };
    let inputs = Inputs {
        main: fixture(main),
        system: system.map(fixture),
    };
    let opts = Options {
        num_speakers: speakers,
        ..Options::default()
    };
    pipeline::run(&inputs, &engines, &opts, &CancelToken::default(), &|_| {}).unwrap()
}

#[test]
#[ignore]
fn pipeline_separates_two_speakers() {
    let t = run_fixture("two_speakers.wav", None, Some(2));
    let speakers: std::collections::HashSet<&str> =
        t.segments.iter().map(|s| s.speaker.as_str()).collect();
    assert_eq!(speakers.len(), 2, "{:?}", t.segments);
    assert!(t.segments[0].start < 2.5);
}

#[test]
#[ignore]
fn pipeline_labels_owner_in_dual_track() {
    let t = run_fixture("dual_mic.wav", Some("dual_system.wav"), None);
    let owner: Vec<_> = t.segments.iter().filter(|s| s.speaker == "Saya").collect();
    let others: Vec<_> = t
        .segments
        .iter()
        .filter(|s| s.speaker.starts_with("spk"))
        .collect();
    assert!(!owner.is_empty() && !others.is_empty(), "{:?}", t.segments);
    let first_other = others.iter().map(|s| s.start).fold(f64::INFINITY, f64::min);
    assert!(
        owner.iter().all(|s| s.end <= first_other + 1.0),
        "owner speaks first in the fixture"
    );
}
