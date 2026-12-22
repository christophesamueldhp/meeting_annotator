use std::collections::hash_map::RandomState;
use std::hash::BuildHasher;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};

use super::{AsrEngine, AsrOptions, Lang};
use crate::audio::{SAMPLE_RATE, WAV_HEADER_BYTES, flac_bytes_16k, wav_bytes_16k};
use crate::openrouter::{ApiBaseUrl, Client};
pub use crate::openrouter::{DEFAULT_BASE_URL, MAX_ATTEMPTS};
use crate::pipeline::CancelToken;
use crate::{Error, Result};

/// Audio-capable chat models on OpenRouter that take `input_audio` on `/chat/completions`.
pub const ALLOWED_MODELS: &[&str] = &[
    "xiaomi/mimo-v2.5",
    "mistralai/voxtral-small-24b-2507",
    "nvidia/nemotron-3-nano-omni-30b-a3b-reasoning",
];
/// Whisper / audio transcription models on OpenAI and OpenRouter's `/audio/transcriptions` endpoint.
pub const TRANSCRIPTION_MODELS: &[&str] = &[
    "whisper-1",
    "gpt-4o-transcribe",
    "gpt-4o-mini-transcribe",
    "gpt-transcribe",
    "openai/whisper-large-v3",
    "openai/whisper-large-v3-turbo",
];
pub const OPENAI_FINAL_MODEL: &str = "whisper-1";
pub const OPENAI_LIVE_MODEL: &str = "whisper-1";
pub const FINAL_MODEL: &str = "openai/whisper-large-v3";
pub const LIVE_MODEL: &str = "openai/whisper-large-v3-turbo";

pub fn default_final_model(base_url: &ApiBaseUrl) -> &'static str {
    if base_url.is_openai() {
        OPENAI_FINAL_MODEL
    } else {
        FINAL_MODEL
    }
}

pub fn default_live_model(base_url: &ApiBaseUrl) -> &'static str {
    if base_url.is_openai() {
        OPENAI_LIVE_MODEL
    } else {
        LIVE_MODEL
    }
}

pub struct OpenRouterEngine {
    client: Client,
    model: String,
    audio_samples_sent: AtomicUsize,
}

/// Accumulated usage of an `OpenRouterEngine`, for reporting.
#[derive(Debug, Clone, Copy, Default)]
pub struct Usage {
    pub audio_seconds: f64,
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
}

impl OpenRouterEngine {
    pub fn new(model: &str, api_key: &str) -> Result<Self> {
        Self::for_endpoint(model, &ApiBaseUrl::default(), api_key)
    }

    pub fn for_endpoint(model: &str, base_url: &ApiBaseUrl, api_key: &str) -> Result<Self> {
        let model = model.trim();
        if model.is_empty() {
            return Err(Error::OpenRouter("Choose an ASR model.".into()));
        }
        Ok(Self {
            client: Client::new(base_url, api_key, Duration::from_secs(60))?,
            model: model.into(),
            audio_samples_sent: AtomicUsize::new(0),
        })
    }

    #[cfg(test)]
    fn with_base_url(mut self, url: &str) -> Self {
        self.client = self.client.with_base_url(url);
        self
    }

    pub fn with_backoff(mut self, backoff: Duration) -> Self {
        self.client = self.client.with_backoff(backoff);
        self
    }

    pub fn usage(&self) -> Usage {
        let (prompt_tokens, completion_tokens) = self.client.tokens();
        Usage {
            audio_seconds: self.audio_samples_sent.load(Ordering::Relaxed) as f64
                / SAMPLE_RATE as f64,
            prompt_tokens,
            completion_tokens,
        }
    }

    fn is_transcription(&self) -> bool {
        if TRANSCRIPTION_MODELS.contains(&self.model.as_str()) {
            return true;
        }
        if ALLOWED_MODELS.contains(&self.model.as_str()) {
            return false;
        }
        let lower = self.model.to_ascii_lowercase();
        lower.contains("whisper") || lower.contains("transcribe") || !self.client.is_openrouter()
    }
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

fn audio_format(audio: &[u8]) -> &'static str {
    if audio.starts_with(b"fLaC") {
        "flac"
    } else {
        "wav"
    }
}

/// Build the chat request from encoded FLAC or WAV bytes.
pub fn request_body(model: &str, prompt: &str, audio: &[u8]) -> Value {
    json!({
        "model": model,
        "temperature": 0,
        // Reasoning models (e.g. MiMo) otherwise return the transcript in `reasoning` with null `content`.
        "reasoning": {"enabled": false},
        "messages": [{
            "role": "user",
            "content": [
                {"type": "text", "text": prompt},
                {"type": "input_audio", "input_audio": {"data": STANDARD.encode(audio), "format": audio_format(audio)}}
            ]
        }]
    })
}

/// Build the OpenRouter transcription request from encoded FLAC or WAV bytes.
pub fn transcription_body(model: &str, opts: &AsrOptions, audio: &[u8]) -> Value {
    let mut body = json!({
        "model": model,
        "temperature": 0,
        "input_audio": {"data": STANDARD.encode(audio), "format": audio_format(audio)}
    });
    if opts.lang != Lang::Auto {
        body["language"] = opts.lang.code().into();
    }
    body
}

fn unique_boundary(prompt: &str) -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    loop {
        let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
        let hi = RandomState::new().hash_one(seq);
        let lo = RandomState::new().hash_one(seq.wrapping_add(1));
        let candidate = format!("----meeting-annotator-{hi:016x}{lo:016x}");
        if !prompt.contains(&candidate) {
            return candidate;
        }
    }
}

fn multipart_transcription(model: &str, opts: &AsrOptions, audio: &[u8]) -> (String, Vec<u8>) {
    let format = audio_format(audio);
    let prompt = opts.glossary.join(", ");
    let boundary = unique_boundary(&prompt);
    let mut fields = vec![("model", model), ("temperature", "0")];
    if opts.lang != Lang::Auto {
        fields.push(("language", opts.lang.code()));
    }
    if !prompt.is_empty() {
        fields.push(("prompt", &prompt));
    }
    let mut body = Vec::with_capacity(audio.len() + 512);
    for (name, value) in fields {
        body.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n"
            )
            .as_bytes(),
        );
    }
    body.extend_from_slice(
        format!("--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"audio.{format}\"\r\nContent-Type: audio/{format}\r\n\r\n").as_bytes(),
    );
    body.extend_from_slice(audio);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    (format!("multipart/form-data; boundary={boundary}"), body)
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
    fn transcribe(&self, clip: &[f32], opts: &AsrOptions, cancel: &CancelToken) -> Result<String> {
        cancel.check()?;
        let audio = flac_bytes_16k(clip)
            .filter(|flac| flac.len() < WAV_HEADER_BYTES + clip.len() * size_of::<i16>())
            .unwrap_or_else(|| wav_bytes_16k(clip));
        let text = if self.is_transcription() {
            let text = if self.client.is_openrouter() {
                let body = transcription_body(&self.model, opts, &audio);
                self.client
                    .call("audio/transcriptions", "/text", &body, cancel)?
            } else {
                let (content_type, body) = multipart_transcription(&self.model, opts, &audio);
                self.client
                    .call_with("audio/transcriptions", "/text", cancel, |request| {
                        request.header("Content-Type", &content_type).body(body)
                    })?
            };
            text.trim().to_owned()
        } else {
            let mut body = request_body(&self.model, &instruction(opts), &audio);
            if !self.client.is_openrouter()
                && let Some(fields) = body.as_object_mut()
            {
                fields.remove("reasoning");
            }
            clean_output(&self.client.call(
                "chat/completions",
                "/choices/0/message/content",
                &body,
                cancel,
            )?)
        };
        self.audio_samples_sent
            .fetch_add(clip.len(), Ordering::Relaxed);
        Ok(text)
    }

    fn name(&self) -> String {
        self.client.model_name(&self.model)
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
    fn any_nonempty_model_is_accepted_and_empty_model_or_missing_key_is_rejected() {
        assert!(matches!(
            OpenRouterEngine::new("  ", "k"),
            Err(Error::OpenRouter(_))
        ));
        assert!(matches!(
            OpenRouterEngine::new(MODEL, "  "),
            Err(Error::OpenRouter(_))
        ));
        assert!(OpenRouterEngine::new("google/gemini-2.5-flash", "k").is_ok());
        assert!(OpenRouterEngine::new(MODEL, "k").is_ok());
        assert!(OpenRouterEngine::new(FINAL_MODEL, "k").is_ok());
        assert!(OpenRouterEngine::new(LIVE_MODEL, "k").is_ok());
    }

    #[test]
    fn endpoint_routing_matches_model_and_provider() {
        let openai_custom =
            OpenRouterEngine::for_endpoint("custom-stt-v2", &ApiBaseUrl::openai(), "sk-key")
                .unwrap();
        assert!(openai_custom.is_transcription());

        let openrouter_whisper =
            OpenRouterEngine::new("distil-whisper/distil-large-v3", "or-key").unwrap();
        assert!(openrouter_whisper.is_transcription());

        let openrouter_transcribe =
            OpenRouterEngine::new("vendor/fast-transcribe-v1", "or-key").unwrap();
        assert!(openrouter_transcribe.is_transcription());

        let openrouter_chat = OpenRouterEngine::new("google/gemini-2.5-flash", "or-key").unwrap();
        assert!(!openrouter_chat.is_transcription());

        let openrouter_known_chat = OpenRouterEngine::new(MODEL, "or-key").unwrap();
        assert!(!openrouter_known_chat.is_transcription());

        let custom_base = ApiBaseUrl::parse("http://127.0.0.1:8000/v1").unwrap();
        let custom_server =
            OpenRouterEngine::for_endpoint("faster-whisper-large-v3", &custom_base, "").unwrap();
        assert!(custom_server.is_transcription());
        let custom_unlisted =
            OpenRouterEngine::for_endpoint("my-local-stt", &custom_base, "").unwrap();
        assert!(custom_unlisted.is_transcription());
    }

    #[test]
    fn provider_errors_do_not_echo_the_bearer_key() {
        let server = MockServer::start();
        let rejected = server.mock(|when, then| {
            when.method(POST).header("authorization", "Bearer test-key");
            then.status(401).json_body(serde_json::json!({
                "error": {"message": "Rejected bearer credential test-key"}
            }));
        });
        let error = engine(&server)
            .transcribe(
                &[0.0; 1600],
                &AsrOptions::default(),
                &CancelToken::default(),
            )
            .unwrap_err();
        rejected.assert();
        assert!(error.to_string().contains("401"));
        assert!(!error.to_string().contains("test-key"));
    }

    #[test]
    fn whisper_models_use_the_transcription_endpoint() {
        let server = MockServer::start();
        let m = server.mock(|when, then| {
            when.method(POST)
                .path("/audio/transcriptions")
                .header("authorization", "Bearer test-key")
                .json_body_includes(r#"{"model":"openai/whisper-large-v3","language":"id"}"#)
                .json_body_includes(r#"{"input_audio":{"format":"flac"}}"#);
            then.status(200).json_body(serde_json::json!({
                "text": " \"Halo,\" katanya. ",
                "usage": {"seconds": 0.1, "input_tokens": 12, "output_tokens": 3}
            }));
        });
        let engine = OpenRouterEngine::new(FINAL_MODEL, "test-key")
            .unwrap()
            .with_base_url(&server.base_url());
        let text = engine
            .transcribe(
                &[0.0; 1600],
                &AsrOptions::default(),
                &CancelToken::default(),
            )
            .unwrap();
        assert_eq!(text, "\"Halo,\" katanya.");
        assert_eq!(engine.usage().prompt_tokens, 12);
        assert_eq!(engine.usage().completion_tokens, 3);
        m.assert();
    }

    #[test]
    fn self_hosted_whisper_uses_multipart_without_a_key_when_none_is_set() {
        let server = MockServer::start();
        let request = server.mock(|when, then| {
            when.method(POST)
                .path("/v1/audio/transcriptions")
                .header_missing("authorization")
                .header_includes("content-type", "multipart/form-data; boundary=")
                .body_includes("name=\"model\"\r\n\r\nopenai/whisper-large-v3")
                .body_includes("name=\"prompt\"\r\n\r\nDina, OKR")
                .body_includes(
                    "name=\"file\"; filename=\"audio.flac\"\r\nContent-Type: audio/flac\r\n\r\nfLaC",
                );
            then.status(200).json_body(json!({"text": "Hello"}));
        });
        let base = ApiBaseUrl::parse(&format!("{}/v1/", server.base_url())).unwrap();
        let engine = OpenRouterEngine::for_endpoint(FINAL_MODEL, &base, " ").unwrap();
        assert_eq!(
            engine
                .transcribe(
                    &[0.0; 1600],
                    &AsrOptions {
                        glossary: vec!["Dina".into(), "OKR".into()],
                        ..Default::default()
                    },
                    &CancelToken::default()
                )
                .unwrap(),
            "Hello"
        );
        assert_eq!(engine.name(), format!("self-hosted:{FINAL_MODEL}"));
        assert!(OpenRouterEngine::for_endpoint("unlisted-model", &base, "").is_ok());
        assert!(OpenRouterEngine::for_endpoint(" ", &base, "").is_err());
        assert!(OpenRouterEngine::for_endpoint(FINAL_MODEL, &ApiBaseUrl::default(), "").is_err());
        request.assert();
    }

    #[test]
    fn tiny_and_empty_uploads_use_wav() {
        let server = MockServer::start();
        let request = server.mock(|when, then| {
            when.method(POST)
                .path("/audio/transcriptions")
                .body_includes("filename=\"audio.wav\"\r\nContent-Type: audio/wav\r\n\r\nRIFF");
            then.status(200).json_body(json!({"text": "Hello"}));
        });
        let base = ApiBaseUrl::parse(&server.base_url()).unwrap();
        let engine = OpenRouterEngine::for_endpoint(FINAL_MODEL, &base, "").unwrap();
        for clip in [&[][..], &[0.25][..]] {
            assert_eq!(
                engine
                    .transcribe(clip, &AsrOptions::default(), &CancelToken::default())
                    .unwrap(),
                "Hello"
            );
        }
        request.assert_calls(2);
    }

    #[test]
    fn chat_and_transcription_json_contain_flac_bytes() {
        let audio = flac_bytes_16k(&[0.25; 1_600]).unwrap();
        let chat = request_body(MODEL, "Transcribe", &audio);
        let transcription = transcription_body(FINAL_MODEL, &AsrOptions::default(), &audio);
        for input in [
            &chat["messages"][0]["content"][1]["input_audio"],
            &transcription["input_audio"],
        ] {
            assert_eq!(input["format"], "flac");
            assert!(
                STANDARD
                    .decode(input["data"].as_str().unwrap())
                    .unwrap()
                    .starts_with(b"fLaC")
            );
        }
    }

    #[test]
    fn transcription_body_omits_auto_language_and_the_glossary() {
        let opts = AsrOptions {
            greedy: false,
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
            .transcribe(
                &[0.0; 1600],
                &AsrOptions::default(),
                &CancelToken::default(),
            )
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
            .transcribe(
                &[0.0; 1600],
                &AsrOptions::default(),
                &CancelToken::default(),
            )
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
            .transcribe(
                &[0.0; 1600],
                &AsrOptions::default(),
                &CancelToken::default(),
            )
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
            .transcribe(
                &[0.0; 1600],
                &AsrOptions::default(),
                &CancelToken::default(),
            )
            .unwrap_err();
        assert!(err.to_string().contains("401"), "{err}");
        assert!(err.ends_run(), "{err:?}");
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
            .transcribe(
                &[0.0; 1600],
                &AsrOptions::default(),
                &CancelToken::default(),
            )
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
            .transcribe(
                &[0.0; 1600],
                &AsrOptions::default(),
                &CancelToken::default(),
            )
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
        let eng = OpenRouterEngine::new(MODEL, "test-key")
            .unwrap()
            .with_base_url(&server.base_url())
            .with_backoff(Duration::from_secs(2));
        let start = std::time::Instant::now();
        let text = eng
            .transcribe(
                &[0.0; 1600],
                &AsrOptions::default(),
                &CancelToken::default(),
            )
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

    fn cancel_mid_call(eng: &OpenRouterEngine) -> (Error, Duration) {
        let cancel = CancelToken::default();
        let start = std::time::Instant::now();
        let err = std::thread::scope(|s| {
            s.spawn(|| {
                std::thread::sleep(Duration::from_millis(300));
                cancel.cancel();
            });
            eng.transcribe(&[0.0; 1600], &AsrOptions::default(), &cancel)
                .unwrap_err()
        });
        (err, start.elapsed())
    }

    #[test]
    fn cancel_stops_a_slow_request() {
        let server = MockServer::start();
        server.mock(|when, then| {
            when.method(POST).path("/chat/completions");
            then.status(200)
                .delay(Duration::from_secs(10))
                .json_body(serde_json::json!({
                    "choices": [{"message": {"role": "assistant", "content": "late"}}]
                }));
        });
        let (err, elapsed) = cancel_mid_call(&engine(&server));
        assert!(matches!(err, Error::Cancelled), "{err}");
        assert!(elapsed < Duration::from_secs(2), "elapsed {elapsed:?}");
    }

    #[test]
    fn cancel_stops_a_retry_wait() {
        let server = MockServer::start();
        let m = server.mock(|when, then| {
            when.method(POST).path("/chat/completions");
            then.status(429)
                .json_body(serde_json::json!({"error": {"message": "slow down"}}));
        });
        let eng = OpenRouterEngine::new(MODEL, "test-key")
            .unwrap()
            .with_base_url(&server.base_url())
            .with_backoff(Duration::from_secs(60));
        let (err, elapsed) = cancel_mid_call(&eng);
        assert!(matches!(err, Error::Cancelled), "{err}");
        assert!(elapsed < Duration::from_secs(2), "elapsed {elapsed:?}");
        m.assert_calls(1);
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
        eng.transcribe(
            &[0.0; 1600],
            &AsrOptions::default(),
            &CancelToken::default(),
        )
        .unwrap();
        eng.transcribe(
            &[0.0; 3200],
            &AsrOptions::default(),
            &CancelToken::default(),
        )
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
            greedy: false,
            glossary: vec!["Tauri".into()],
            ..AsrOptions::default()
        };
        assert!(instruction(&opts).contains("Tauri"));
        assert!(instruction(&opts).contains("Do not translate"));
    }

    #[test]
    fn trims_model_id_and_counts_audio_only_after_success() {
        let trimmed = OpenRouterEngine::new(&format!("  {FINAL_MODEL}  "), "k").unwrap();
        assert_eq!(trimmed.name(), format!("openrouter:{FINAL_MODEL}"));

        let server = MockServer::start();
        server.mock(|when, then| {
            when.method(POST).path("/chat/completions");
            then.status(401);
        });
        let eng = engine(&server);
        assert!(
            eng.transcribe(
                &[0.0; 1600],
                &AsrOptions::default(),
                &CancelToken::default(),
            )
            .is_err()
        );
        assert_eq!(eng.usage().audio_seconds, 0.0);
    }
}
