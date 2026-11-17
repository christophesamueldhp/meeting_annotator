use std::path::Path;
use std::sync::Mutex;

use whisper_rs::{
    FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters, WhisperState,
};

use super::{AsrEngine, AsrOptions};
use crate::pipeline::CancelToken;
use crate::{Error, Result};

/// Route whisper.cpp/ggml logs away from stderr (they are very verbose).
pub fn silence_native_logs() {
    whisper_rs::install_logging_hooks();
}

/// Local Whisper (whisper.cpp; Metal on macOS). One state is reused, so clips run one at a time.
pub struct WhisperEngine {
    name: String,
    state: Mutex<WhisperState>,
    threads: i32,
}

impl WhisperEngine {
    pub fn load(model: &Path, model_name: &str, threads: usize) -> Result<Self> {
        let path = model
            .to_str()
            .ok_or_else(|| Error::Asr("model path is not UTF-8".into()))?;
        let ctx = WhisperContext::new_with_params(path, WhisperContextParameters::default())
            .map_err(|e| Error::Asr(format!("load {path}: {e}")))?;
        let state = ctx.create_state().map_err(|e| Error::Asr(e.to_string()))?; // keeps the context alive
        Ok(Self {
            name: format!("local:{model_name}"),
            state: Mutex::new(state),
            threads: threads.max(1) as i32,
        })
    }
}

impl AsrEngine for WhisperEngine {
    fn transcribe(&self, clip: &[f32], opts: &AsrOptions, _cancel: &CancelToken) -> Result<String> {
        // Matches the benchmarked whisper-cli defaults (beam search 5) that measured this model's WER/RTF.
        let mut params = FullParams::new(SamplingStrategy::BeamSearch {
            beam_size: 5,
            patience: -1.0,
        });
        params.set_language(Some(opts.lang.code()));
        params.set_no_context(true); // no carry-over between windows (avoids repetition loops)
        params.set_suppress_nst(true); // suppress non-speech tokens such as [MUSIC]
        params.set_n_threads(self.threads);
        params.set_print_special(false);
        params.set_print_progress(false);
        params.set_print_realtime(false);
        params.set_print_timestamps(false);
        // Clips are at most ~30 s (one Whisper window), so the initial prompt covers the whole clip.
        let prompt = opts.glossary.join(", ");
        if !prompt.is_empty() {
            params.set_initial_prompt(&prompt);
        }
        let mut state = self
            .state
            .lock()
            .map_err(|_| Error::Asr("whisper state lock poisoned".into()))?;
        state
            .full(params, clip)
            .map_err(|e| Error::Asr(e.to_string()))?;
        let mut parts = Vec::new();
        for segment in state.as_iter() {
            parts.push(
                segment
                    .to_str_lossy()
                    .map_err(|e| Error::Asr(e.to_string()))?
                    .trim()
                    .to_owned(),
            );
        }
        Ok(parts.join(" ").trim().to_owned())
    }

    fn name(&self) -> String {
        self.name.clone()
    }
}
