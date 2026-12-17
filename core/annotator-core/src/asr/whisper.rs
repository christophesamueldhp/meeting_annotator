use std::ffi::c_void;
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use whisper_rs::{
    FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters, WhisperState,
};

use super::{AsrEngine, AsrOptions, Lang};
use crate::audio::SAMPLE_RATE;
use crate::filters::is_hallucination;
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
        let mut context = WhisperContextParameters::default();
        context.flash_attn(cfg!(all(target_os = "macos", target_arch = "aarch64")));
        let ctx = WhisperContext::new_with_params(path, context)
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
    fn transcribe(&self, clip: &[f32], opts: &AsrOptions, cancel: &CancelToken) -> Result<String> {
        if clip.is_empty() {
            return Ok(String::new());
        }
        cancel.check()?;
        let mut params = FullParams::new(if opts.greedy {
            SamplingStrategy::Greedy { best_of: 1 }
        } else {
            SamplingStrategy::BeamSearch {
                beam_size: 5,
                patience: -1.0,
            }
        });
        params.set_language((opts.lang != Lang::Auto).then(|| opts.lang.code()));
        params.set_no_context(true);
        params.set_no_timestamps(clip.len() <= 30 * SAMPLE_RATE as usize);
        params.set_suppress_nst(true);
        params.set_n_threads(self.threads);
        params.set_print_special(false);
        params.set_print_progress(false);
        params.set_print_realtime(false);
        params.set_print_timestamps(false);
        let mut prompt = opts.glossary.join(", ");
        prompt.retain(|c| c != '\0');
        if !prompt.is_empty() {
            params.set_initial_prompt(&prompt);
        }
        let mut state = self
            .state
            .lock()
            .map_err(|_| Error::Asr("whisper state lock poisoned".into()))?;
        cancel.check()?;
        // whisper.cpp only uses the callback during full(), while cancel is borrowed.
        unsafe {
            params.set_abort_callback(Some(abort));
            params
                .set_abort_callback_user_data(std::ptr::from_ref(cancel.flag()).cast_mut().cast());
        }
        let decoded = state.full(params, clip);
        cancel.check()?;
        decoded.map_err(|e| Error::Asr(e.to_string()))?;
        let mut parts = Vec::new();
        for segment in state.as_iter() {
            let text = segment
                .to_str_lossy()
                .map_err(|e| Error::Asr(e.to_string()))?;
            let text = text.trim();
            if !text.is_empty() && !reject_no_speech(segment.no_speech_probability(), text) {
                parts.push(text.to_owned());
            }
        }
        Ok(parts.join(" "))
    }

    fn name(&self) -> String {
        self.name.clone()
    }
}

fn reject_no_speech(probability: f32, text: &str) -> bool {
    probability >= 0.90 || (probability >= 0.80 && is_hallucination(text))
}

unsafe extern "C" fn abort(data: *mut c_void) -> bool {
    unsafe { (*data.cast::<AtomicBool>()).load(Ordering::SeqCst) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn silence_filter_requires_high_confidence_or_a_stock_hallucination() {
        assert!(!reject_no_speech(0.89, "Ya, terima kasih."));
        assert!(!reject_no_speech(
            0.80,
            "Thanks for watching the demo today."
        ));
        assert!(!reject_no_speech(0.79, "Terima kasih telah menonton."));
        assert!(reject_no_speech(0.80, "Terima kasih telah menonton."));
        assert!(reject_no_speech(0.90, "Unlikely decoded text"));
    }

    #[test]
    fn abort_callback_reads_the_live_cancellation_flag() {
        let cancel = CancelToken::default();
        let data = std::ptr::from_ref(cancel.flag()).cast_mut().cast();
        assert!(!unsafe { abort(data) });
        cancel.cancel();
        assert!(unsafe { abort(data) });
    }
}
