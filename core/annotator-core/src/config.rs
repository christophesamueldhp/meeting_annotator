pub const FINAL_MODEL_APPLE_SILICON: &str = "whisper-large-v3-q5_0";
pub const FINAL_MODEL_OTHER: &str = "whisper-large-v3-turbo-q5_0";
pub const LIVE_MODEL: &str = "whisper-large-v3-turbo-q8_0";
/// sherpa-onnx FastClustering threshold used when the speaker count is unknown (higher = fewer speakers).
pub const DIAR_THRESHOLD: f32 = 0.9;
/// Speakers with less total speech than this are merged into a neighbouring speaker.
pub const MIN_CLUSTER_SECONDS: f64 = 5.0;
/// Model store keys of the voice detector and of the diarizer's two models.
pub const VAD_MODEL: &str = "silero-vad";
pub const SEGMENTATION_MODEL: &str = "pyannote-seg-3.0";
pub const EMBEDDING_MODEL: &str = "campplus-zh-en";
/// Parallel requests of a final pass through OpenRouter.
pub const OPENROUTER_CONCURRENCY: usize = 4;
/// Live draft endpointing: an utterance ends after this much silence, or at this length.
pub const LIVE_MIN_SILENCE_S: f32 = 0.5;
pub const LIVE_MAX_SPEECH_S: f32 = 10.0;

pub fn is_apple_silicon() -> bool {
    cfg!(all(target_os = "macos", target_arch = "aarch64"))
}

pub fn default_final_model() -> &'static str {
    if is_apple_silicon() {
        FINAL_MODEL_APPLE_SILICON
    } else {
        FINAL_MODEL_OTHER
    }
}

/// Performance cores on Apple Silicon (efficiency cores slow inference down), else half the logical cores.
pub fn default_threads() -> usize {
    static THREADS: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *THREADS.get_or_init(detect_threads)
}

fn detect_threads() -> usize {
    if is_apple_silicon()
        && let Ok(out) = std::process::Command::new("/usr/sbin/sysctl")
            .args(["-n", "hw.perflevel0.physicalcpu"])
            .output()
        && let Ok(n) = String::from_utf8_lossy(&out.stdout).trim().parse::<usize>()
        && n > 0
    {
        return n;
    }
    let logical = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(2);
    (logical / 2).max(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_models_are_registered() {
        for key in [VAD_MODEL, SEGMENTATION_MODEL, EMBEDDING_MODEL] {
            assert!(crate::models::ModelStore::find(key).is_ok(), "{key}");
        }
    }

    #[test]
    fn threads_are_positive_and_final_model_matches_platform() {
        assert!(default_threads() >= 1);
        let expected = if is_apple_silicon() {
            FINAL_MODEL_APPLE_SILICON
        } else {
            FINAL_MODEL_OTHER
        };
        assert_eq!(default_final_model(), expected);
    }
}
