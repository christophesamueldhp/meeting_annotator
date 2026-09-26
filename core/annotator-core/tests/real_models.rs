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
