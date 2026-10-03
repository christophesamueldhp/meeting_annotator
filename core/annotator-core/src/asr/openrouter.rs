use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::thread::sleep;
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};

use super::{AsrEngine, AsrOptions, Lang};
use crate::audio::{SAMPLE_RATE, wav_bytes_16k};
use crate::{Error, Result};

pub const DEFAULT_BASE_URL: &str = "https://openrouter.ai/api/v1";
/// Open-weight, audio-capable models on OpenRouter (checked 2026-09-26). Changing this list is a code change.
pub const ALLOWED_MODELS: &[&str] = &[
    "xiaomi/mimo-v2.5",
    "mistralai/voxtral-small-24b-2507",
    // No paid endpoint as of 2026-09-26 (HTTP 404); kept on the allowlist but not the default.
    "nvidia/nemotron-3-nano-omni-30b-a3b-reasoning",
];
/// Open-weight Whisper models on OpenRouter's `/audio/transcriptions` endpoint (checked 2026-10-03).
pub const TRANSCRIPTION_MODELS: &[&str] =
    &["openai/whisper-large-v3", "openai/whisper-large-v3-turbo"];
pub const FINAL_MODEL: &str = "openai/whisper-large-v3";
pub const LIVE_MODEL: &str = "openai/whisper-large-v3-turbo";
pub const MAX_ATTEMPTS: u32 = 4;
const MAX_RETRY_AFTER: Duration = Duration::from_secs(30);

pub struct OpenRouterEngine {
    client: reqwest::blocking::Client,
    base_url: String,
    api_key: String,
    model: String,
    backoff: Duration,
    audio_samples_sent: AtomicUsize,
    prompt_tokens: AtomicU64,
    completion_tokens: AtomicU64,
}

/// Accumulated usage of an `OpenRouterEngine`, for reporting (see spec §4.3).
#[derive(Debug, Clone, Copy, Default)]
pub struct Usage {
    pub audio_seconds: f64,
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
}

impl OpenRouterEngine {
    pub fn new(model: &str, api_key: &str) -> Result<Self> {
        if !ALLOWED_MODELS.contains(&model) && !TRANSCRIPTION_MODELS.contains(&model) {
            return Err(Error::OpenRouter(format!(
                "model '{model}' is not on the open-weight allowlist: {}, {}",
                TRANSCRIPTION_MODELS.join(", "),
                ALLOWED_MODELS.join(", ")
            )));
        }
        if api_key.trim().is_empty() {
            return Err(Error::OpenRouter(
                "OPENROUTER_API_KEY is not set (see .env.example)".into(),
            ));
        }
        let client = reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(60))
            .build()
            .map_err(|e| Error::OpenRouter(e.to_string()))?;
        Ok(Self {
            client,
            base_url: DEFAULT_BASE_URL.into(),
            api_key: api_key.trim().into(),
            model: model.into(),
            backoff: Duration::from_secs(2),
            audio_samples_sent: AtomicUsize::new(0),
            prompt_tokens: AtomicU64::new(0),
            completion_tokens: AtomicU64::new(0),
        })
    }

    /// Overrides the API base URL; only meant for pointing tests at a mock server.
    pub fn with_base_url(mut self, url: &str) -> Self {
        self.base_url = url.trim_end_matches('/').into();
        self
    }

    pub fn with_backoff(mut self, backoff: Duration) -> Self {
        self.backoff = backoff;
        self
    }

    pub fn usage(&self) -> Usage {
        Usage {
            audio_seconds: self.audio_samples_sent.load(Ordering::Relaxed) as f64
                / SAMPLE_RATE as f64,
            prompt_tokens: self.prompt_tokens.load(Ordering::Relaxed),
            completion_tokens: self.completion_tokens.load(Ordering::Relaxed),
        }
    }

    fn is_transcription(&self) -> bool {
        TRANSCRIPTION_MODELS.contains(&self.model.as_str())
    }

    fn attempt(&self, body: &Value) -> Result<Attempt> {
        let (path, text_at) = if self.is_transcription() {
            ("audio/transcriptions", "/text")
        } else {
            ("chat/completions", "/choices/0/message/content")
        };
        let sent = self
            .client
            .post(format!("{}/{path}", self.base_url))
            .bearer_auth(&self.api_key)
            .header("X-Title", "meeting-annotator")
            .json(body)
            .send();
        let response = match sent {
            Ok(r) => r,
            Err(e) if e.is_timeout() || e.is_connect() || e.is_request() => {
                return Ok(Attempt::Retry {
                    message: e.to_string(),
                    retry_after: None,
                });
            }
            Err(e) => return Err(Error::OpenRouter(e.to_string())),
        };
        let status = response.status();
        let retry_after = retry_after_header(&response, status);
        let parsed: reqwest::Result<Value> = response.json();
        if status.is_success() {
            let v = match parsed {
                Ok(v) => v,
                Err(e) => {
                    return Ok(Attempt::Retry {
                        message: format!("undecodable response: {e}"),
                        retry_after,
                    });
                }
            };
            // OpenRouter can return HTTP 200 with only an `error` object when a provider fails
            // after it already sent response headers.
            if let Some(err) = v.get("error").filter(|e| !e.is_null()) {
                let message = err["message"].as_str().unwrap_or("unknown error");
                return Ok(Attempt::Retry {
                    message: format!("200 with error body: {message}"),
                    retry_after,
                });
            }
            // Chat replies report prompt/completion tokens, transcriptions input/output tokens.
            let tokens = |chat: &str, stt: &str| {
                v["usage"][chat]
                    .as_u64()
                    .or_else(|| v["usage"][stt].as_u64())
                    .unwrap_or(0)
            };
            let prompt_tokens = tokens("prompt_tokens", "input_tokens");
            let completion_tokens = tokens("completion_tokens", "output_tokens");
            return v
                .pointer(text_at)
                .and_then(Value::as_str)
                .map(|s| Attempt::Done {
                    text: if self.is_transcription() {
                        s.trim().to_owned()
                    } else {
                        clean_output(s)
                    },
                    prompt_tokens,
                    completion_tokens,
                })
                .ok_or_else(|| Error::OpenRouter(format!("response without text: {v}")));
        }
        let v = parsed.unwrap_or(Value::Null);
        let message = format!(
            "HTTP {status}: {}",
            v["error"]["message"].as_str().unwrap_or("")
        );
        if status.as_u16() == 429 || status.as_u16() == 408 || status.is_server_error() {
            Ok(Attempt::Retry {
                message,
                retry_after,
            })
        } else {
            Err(Error::OpenRouter(message)) // 400/401/402/403: retrying cannot help
        }
    }
}

/// `Retry-After` (integer seconds) on 429/503, capped so a bad header can't stall us for long.
fn retry_after_header(
    response: &reqwest::blocking::Response,
    status: reqwest::StatusCode,
) -> Option<Duration> {
    if status.as_u16() != 429 && status.as_u16() != 503 {
        return None;
    }
    let secs: u64 = response
        .headers()
        .get(reqwest::header::RETRY_AFTER)?
        .to_str()
        .ok()?
        .parse()
        .ok()?;
    Some(Duration::from_secs(secs).min(MAX_RETRY_AFTER))
}

enum Attempt {
    Done {
        text: String,
        prompt_tokens: u64,
        completion_tokens: u64,
    },
    Retry {
        message: String,
        retry_after: Option<Duration>,
    },
}

pub fn instruction(opts: &AsrOptions) -> String {
    let language = match opts.lang {
        Lang::Id | Lang::Auto => "mostly Indonesian, sometimes English",
        Lang::En => "English",
    };
    let mut text = format!(
        "Transcribe this audio verbatim in the language spoken ({language}). \
         Do not translate or summarize. Output only the transcript."
    );
    if !opts.glossary.is_empty() {
        text.push_str(&format!(
            " Names and terms that may occur: {}.",
            opts.glossary.join(", ")
        ));
    }
    text
}

pub fn request_body(model: &str, prompt: &str, wav: &[u8]) -> Value {
    json!({
        "model": model,
        "temperature": 0,
        // Reasoning models (e.g. MiMo) otherwise return the transcript in `reasoning` with null `content`.
        "reasoning": {"enabled": false},
        "messages": [{
            "role": "user",
            "content": [
                {"type": "text", "text": prompt},
                {"type": "input_audio", "input_audio": {"data": STANDARD.encode(wav), "format": "wav"}}
            ]
        }]
    })
}

/// Body for `/audio/transcriptions`. There is no glossary: OpenRouter ignores a `prompt` here
/// (checked 2026-10-03), and `provider.options` would tie it to one provider.
pub fn transcription_body(model: &str, opts: &AsrOptions, wav: &[u8]) -> Value {
    let mut body = json!({
        "model": model,
        "temperature": 0,
        "input_audio": {"data": STANDARD.encode(wav), "format": "wav"}
    });
    if opts.lang != Lang::Auto {
        body["language"] = opts.lang.code().into();
    }
    body
}

/// Strip a leading `<think>...</think>` block (reasoning models), then wrapping quotes and a
/// leading "Transcript:" label that chat models sometimes add.
pub fn clean_output(text: &str) -> String {
    let mut t = text.trim();
    if let Some(rest) = t.strip_prefix("<think>")
        && let Some(end) = rest.find("</think>")
    {
        t = rest[end + "</think>".len()..].trim_start();
    }
    for label in ["Transcript:", "Transcription:", "Transkrip:"] {
        if let Some(rest) = t.strip_prefix(label) {
            t = rest.trim_start();
        }
    }
    t.trim_matches(|c| c == '"' || c == '“' || c == '”')
        .trim()
        .to_owned()
}

impl AsrEngine for OpenRouterEngine {
    fn transcribe(&self, clip: &[f32], opts: &AsrOptions) -> Result<String> {
        // Counted once per call, not per HTTP attempt: retries resend the same audio.
        self.audio_samples_sent
            .fetch_add(clip.len(), Ordering::Relaxed);
        let wav = wav_bytes_16k(clip);
        let body = if self.is_transcription() {
            transcription_body(&self.model, opts, &wav)
        } else {
            request_body(&self.model, &instruction(opts), &wav)
        };
        let mut last = String::new();
        let mut wait = None;
        for attempt in 0..MAX_ATTEMPTS {
            if attempt > 0 {
                sleep(wait.take().unwrap_or(self.backoff * 2u32.pow(attempt - 1)));
            }
            match self.attempt(&body)? {
                Attempt::Done {
                    text,
                    prompt_tokens,
                    completion_tokens,
                } => {
                    self.prompt_tokens
                        .fetch_add(prompt_tokens, Ordering::Relaxed);
                    self.completion_tokens
                        .fetch_add(completion_tokens, Ordering::Relaxed);
                    return Ok(text);
                }
                Attempt::Retry {
                    message,
                    retry_after,
                } => {
                    last = message;
                    wait = retry_after;
                }
            }
        }
        Err(Error::OpenRouter(format!(
            "gave up after {MAX_ATTEMPTS} attempts: {last}"
        )))
    }

    fn name(&self) -> String {
        format!("openrouter:{}", self.model)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use httpmock::prelude::*;

    const MODEL: &str = "mistralai/voxtral-small-24b-2507";

    fn engine(server: &MockServer) -> OpenRouterEngine {
        OpenRouterEngine::new(MODEL, "test-key")
            .unwrap()
            .with_base_url(&server.base_url())
            .with_backoff(Duration::ZERO)
    }

    #[test]
    fn only_allowlisted_models_and_a_key_are_accepted() {
        assert!(matches!(
            OpenRouterEngine::new("google/gemini-2.5-flash", "k"),
            Err(Error::OpenRouter(_))
        ));
        assert!(matches!(
            OpenRouterEngine::new(MODEL, "  "),
            Err(Error::OpenRouter(_))
        ));
        assert!(OpenRouterEngine::new(MODEL, "k").is_ok());
        assert!(OpenRouterEngine::new(FINAL_MODEL, "k").is_ok());
        assert!(OpenRouterEngine::new(LIVE_MODEL, "k").is_ok());
    }

    #[test]
    fn whisper_models_use_the_transcription_endpoint() {
        let server = MockServer::start();
        let m = server.mock(|when, then| {
            when.method(POST)
                .path("/audio/transcriptions")
                .header("authorization", "Bearer test-key")
                .json_body_includes(r#"{"model":"openai/whisper-large-v3","language":"id"}"#)
                .json_body_includes(r#"{"input_audio":{"format":"wav"}}"#);
            then.status(200).json_body(serde_json::json!({
                "text": " \"Halo,\" katanya. ",
                "usage": {"seconds": 0.1, "input_tokens": 12, "output_tokens": 3}
            }));
        });
        let engine = OpenRouterEngine::new(FINAL_MODEL, "test-key")
            .unwrap()
            .with_base_url(&server.base_url());
        let text = engine
            .transcribe(&[0.0; 1600], &AsrOptions::default())
            .unwrap();
        // Whisper output is plain text: only trimmed, unlike chat replies.
        assert_eq!(text, "\"Halo,\" katanya.");
        assert_eq!(engine.usage().prompt_tokens, 12);
        assert_eq!(engine.usage().completion_tokens, 3);
        m.assert();
    }

    #[test]
    fn transcription_body_omits_auto_language_and_the_glossary() {
        let opts = AsrOptions {
            lang: Lang::Auto,
            glossary: vec!["Rizky".into(), "OKR".into()],
        };
        let body = transcription_body(FINAL_MODEL, &opts, b"RIFF");
        assert!(body.get("language").is_none());
        assert!(body.get("prompt").is_none());
        let body = transcription_body(FINAL_MODEL, &AsrOptions::default(), b"RIFF");
        assert_eq!(body["language"], "id");
    }

    #[test]
    fn sends_audio_and_cleans_the_reply() {
        let server = MockServer::start();
        let m = server.mock(|when, then| {
            when.method(POST)
                .path("/chat/completions")
                .header("authorization", "Bearer test-key")
                .json_body_includes(r#"{"model":"mistralai/voxtral-small-24b-2507"}"#);
            then.status(200).json_body(serde_json::json!({
                "choices": [{"message": {"role": "assistant", "content": "Transcript: \"halo semua\""}}]
            }));
        });
        let text = engine(&server)
            .transcribe(&[0.0; 1600], &AsrOptions::default())
            .unwrap();
        assert_eq!(text, "halo semua");
        m.assert();
    }

    #[test]
    fn retries_rate_limits_then_gives_up() {
        let server = MockServer::start();
        let m = server.mock(|when, then| {
            when.method(POST).path("/chat/completions");
            then.status(429)
                .json_body(serde_json::json!({"error": {"code": 429, "message": "slow down"}}));
        });
        let err = engine(&server)
            .transcribe(&[0.0; 1600], &AsrOptions::default())
            .unwrap_err();
        assert!(err.to_string().contains("gave up"), "{err}");
        m.assert_calls(MAX_ATTEMPTS as usize);
    }

    #[test]
    fn retries_408_then_gives_up() {
        let server = MockServer::start();
        let m = server.mock(|when, then| {
            when.method(POST).path("/chat/completions");
            then.status(408).json_body(
                serde_json::json!({"error": {"code": 408, "message": "request timed out"}}),
            );
        });
        let err = engine(&server)
            .transcribe(&[0.0; 1600], &AsrOptions::default())
            .unwrap_err();
        assert!(err.to_string().contains("gave up"), "{err}");
        m.assert_calls(MAX_ATTEMPTS as usize);
    }

    #[test]
    fn auth_errors_are_not_retried() {
        let server = MockServer::start();
        let m = server.mock(|when, then| {
            when.method(POST).path("/chat/completions");
            then.status(401).json_body(
                serde_json::json!({"error": {"code": 401, "message": "No auth credentials found"}}),
            );
        });
        let err = engine(&server)
            .transcribe(&[0.0; 1600], &AsrOptions::default())
            .unwrap_err();
        assert!(err.to_string().contains("401"), "{err}");
        m.assert();
    }

    #[test]
    fn retries_in_body_error_on_200_then_succeeds() {
        let server = MockServer::start();
        let calls = AtomicUsize::new(0);
        let m1 = server.mock(|when, then| {
            when.method(POST)
                .path("/chat/completions")
                .is_true(move |_req| calls.fetch_add(1, Ordering::SeqCst) == 0);
            then.status(200).json_body(
                serde_json::json!({"error": {"code": 500, "message": "provider failed"}}),
            );
        });
        let m2 = server.mock(|when, then| {
            when.method(POST).path("/chat/completions");
            then.status(200).json_body(serde_json::json!({
                "choices": [{"message": {"role": "assistant", "content": "halo"}}]
            }));
        });
        let text = engine(&server)
            .transcribe(&[0.0; 1600], &AsrOptions::default())
            .unwrap();
        assert_eq!(text, "halo");
        m1.assert();
        m2.assert();
    }

    #[test]
    fn a_null_error_field_on_200_is_treated_as_absent() {
        let server = MockServer::start();
        let m = server.mock(|when, then| {
            when.method(POST).path("/chat/completions");
            then.status(200).json_body(serde_json::json!({
                "error": null,
                "choices": [{"message": {"role": "assistant", "content": "halo"}}]
            }));
        });
        let text = engine(&server)
            .transcribe(&[0.0; 1600], &AsrOptions::default())
            .unwrap();
        assert_eq!(text, "halo");
        m.assert();
    }

    #[test]
    fn retry_after_header_is_honoured_over_the_default_backoff() {
        let server = MockServer::start();
        let calls = AtomicUsize::new(0);
        let m1 = server.mock(|when, then| {
            when.method(POST)
                .path("/chat/completions")
                .is_true(move |_req| calls.fetch_add(1, Ordering::SeqCst) == 0);
            then.status(429)
                .header("retry-after", "0")
                .json_body(serde_json::json!({"error": {"message": "slow down"}}));
        });
        let m2 = server.mock(|when, then| {
            when.method(POST).path("/chat/completions");
            then.status(200).json_body(serde_json::json!({
                "choices": [{"message": {"role": "assistant", "content": "ok"}}]
            }));
        });
        // A large default backoff would make this test slow if Retry-After weren't honoured.
        let eng = OpenRouterEngine::new(MODEL, "test-key")
            .unwrap()
            .with_base_url(&server.base_url())
            .with_backoff(Duration::from_secs(2));
        let start = std::time::Instant::now();
        let text = eng
            .transcribe(&[0.0; 1600], &AsrOptions::default())
            .unwrap();
        assert_eq!(text, "ok");
        assert!(
            start.elapsed() < Duration::from_secs(1),
            "elapsed {:?}",
            start.elapsed()
        );
        m1.assert();
        m2.assert();
    }

    #[test]
    fn clean_output_strips_a_leading_think_block() {
        assert_eq!(
            clean_output("<think>reasoning\nmore</think>Transcript: \"halo semua\""),
            "halo semua"
        );
    }

    #[test]
    fn usage_accumulates_across_calls() {
        let server = MockServer::start();
        let m = server.mock(|when, then| {
            when.method(POST).path("/chat/completions");
            then.status(200).json_body(serde_json::json!({
                "choices": [{"message": {"role": "assistant", "content": "hi"}}],
                "usage": {"prompt_tokens": 10, "completion_tokens": 3}
            }));
        });
        let eng = engine(&server);
        eng.transcribe(&[0.0; 1600], &AsrOptions::default())
            .unwrap();
        eng.transcribe(&[0.0; 3200], &AsrOptions::default())
            .unwrap();
        let usage = eng.usage();
        assert_eq!(usage.prompt_tokens, 20);
        assert_eq!(usage.completion_tokens, 6);
        assert!(
            (usage.audio_seconds - 0.3).abs() < 1e-9,
            "{}",
            usage.audio_seconds
        );
        m.assert_calls(2);
    }

    #[test]
    fn request_body_has_wav_audio_and_instruction() {
        let body = request_body(MODEL, "Transcribe", b"abc");
        assert_eq!(
            body["messages"][0]["content"][1]["input_audio"]["data"],
            "YWJj"
        );
        assert_eq!(
            body["messages"][0]["content"][1]["input_audio"]["format"],
            "wav"
        );
        assert_eq!(body["reasoning"]["enabled"], false);
        let opts = AsrOptions {
            glossary: vec!["Tauri".into()],
            ..AsrOptions::default()
        };
        assert!(instruction(&opts).contains("Tauri"));
        assert!(instruction(&opts).contains("Do not translate"));
    }
}
