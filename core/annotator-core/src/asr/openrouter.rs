use std::thread::sleep;
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};

use super::{AsrEngine, AsrOptions, Lang};
use crate::audio::wav_bytes_16k;
use crate::{Error, Result};

pub const DEFAULT_BASE_URL: &str = "https://openrouter.ai/api/v1";
/// Open-weight, audio-capable models on OpenRouter (checked 2026-09-26). Changing this list is a code change.
pub const ALLOWED_MODELS: &[&str] = &[
    "nvidia/nemotron-3-nano-omni-30b-a3b-reasoning",
    "mistralai/voxtral-small-24b-2507",
    "xiaomi/mimo-v2.5",
];
pub const MAX_ATTEMPTS: u32 = 4;

pub struct OpenRouterEngine {
    client: reqwest::blocking::Client,
    base_url: String,
    api_key: String,
    model: String,
    backoff: Duration,
}

impl OpenRouterEngine {
    pub fn new(model: &str, api_key: &str) -> Result<Self> {
        if !ALLOWED_MODELS.contains(&model) {
            return Err(Error::OpenRouter(format!(
                "model '{model}' is not on the open-weight allowlist: {}",
                ALLOWED_MODELS.join(", ")
            )));
        }
        if api_key.trim().is_empty() {
            return Err(Error::OpenRouter("OPENROUTER_API_KEY is not set (see .env.example)".into()));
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
        })
    }

    pub fn with_base_url(mut self, url: &str) -> Self {
        self.base_url = url.trim_end_matches('/').into();
        self
    }

    pub fn with_backoff(mut self, backoff: Duration) -> Self {
        self.backoff = backoff;
        self
    }

    fn attempt(&self, body: &Value) -> Result<Attempt> {
        let sent = self
            .client
            .post(format!("{}/chat/completions", self.base_url))
            .bearer_auth(&self.api_key)
            .header("X-Title", "meeting-annotator")
            .json(body)
            .send();
        let response = match sent {
            Ok(r) => r,
            Err(e) if e.is_timeout() || e.is_connect() || e.is_request() => return Ok(Attempt::Retry(e.to_string())),
            Err(e) => return Err(Error::OpenRouter(e.to_string())),
        };
        let status = response.status();
        let v: Value = response.json().unwrap_or(Value::Null);
        if status.is_success() {
            return v["choices"][0]["message"]["content"]
                .as_str()
                .map(|s| Attempt::Done(clean_output(s)))
                .ok_or_else(|| Error::OpenRouter(format!("response without text: {v}")));
        }
        let message = format!("HTTP {status}: {}", v["error"]["message"].as_str().unwrap_or(""));
        if status.as_u16() == 429 || status.is_server_error() {
            Ok(Attempt::Retry(message))
        } else {
            Err(Error::OpenRouter(message)) // 400/401/402/403: retrying cannot help
        }
    }
}

enum Attempt {
    Done(String),
    Retry(String),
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
        text.push_str(&format!(" Names and terms that may occur: {}.", opts.glossary.join(", ")));
    }
    text
}

pub fn request_body(model: &str, prompt: &str, wav: &[u8]) -> Value {
    json!({
        "model": model,
        "temperature": 0,
        "messages": [{
            "role": "user",
            "content": [
                {"type": "text", "text": prompt},
                {"type": "input_audio", "input_audio": {"data": STANDARD.encode(wav), "format": "wav"}}
            ]
        }]
    })
}

/// Strip wrapping quotes and a leading "Transcript:" label that chat models sometimes add.
pub fn clean_output(text: &str) -> String {
    let mut t = text.trim();
    for label in ["Transcript:", "Transcription:", "Transkrip:"] {
        if let Some(rest) = t.strip_prefix(label) {
            t = rest.trim_start();
        }
    }
    t.trim_matches(|c| c == '"' || c == '“' || c == '”').trim().to_owned()
}

impl AsrEngine for OpenRouterEngine {
    fn transcribe(&self, clip: &[f32], opts: &AsrOptions) -> Result<String> {
        let body = request_body(&self.model, &instruction(opts), &wav_bytes_16k(clip));
        let mut last = String::new();
        for attempt in 0..MAX_ATTEMPTS {
            if attempt > 0 {
                sleep(self.backoff * 2u32.pow(attempt - 1));
            }
            match self.attempt(&body)? {
                Attempt::Done(text) => return Ok(text),
                Attempt::Retry(message) => last = message,
            }
        }
        Err(Error::OpenRouter(format!("gave up after {MAX_ATTEMPTS} attempts: {last}")))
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
        OpenRouterEngine::new(MODEL, "test-key").unwrap().with_base_url(&server.base_url()).with_backoff(Duration::ZERO)
    }

    #[test]
    fn only_allowlisted_models_and_a_key_are_accepted() {
        assert!(matches!(OpenRouterEngine::new("google/gemini-2.5-flash", "k"), Err(Error::OpenRouter(_))));
        assert!(matches!(OpenRouterEngine::new(MODEL, "  "), Err(Error::OpenRouter(_))));
        assert!(OpenRouterEngine::new(MODEL, "k").is_ok());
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
        let text = engine(&server).transcribe(&[0.0; 1600], &AsrOptions::default()).unwrap();
        assert_eq!(text, "halo semua");
        m.assert();
    }

    #[test]
    fn retries_rate_limits_then_gives_up() {
        let server = MockServer::start();
        let m = server.mock(|when, then| {
            when.method(POST).path("/chat/completions");
            then.status(429).json_body(serde_json::json!({"error": {"code": 429, "message": "slow down"}}));
        });
        let err = engine(&server).transcribe(&[0.0; 1600], &AsrOptions::default()).unwrap_err();
        assert!(err.to_string().contains("gave up"), "{err}");
        m.assert_calls(MAX_ATTEMPTS as usize);
    }

    #[test]
    fn auth_errors_are_not_retried() {
        let server = MockServer::start();
        let m = server.mock(|when, then| {
            when.method(POST).path("/chat/completions");
            then.status(401).json_body(serde_json::json!({"error": {"code": 401, "message": "No auth credentials found"}}));
        });
        let err = engine(&server).transcribe(&[0.0; 1600], &AsrOptions::default()).unwrap_err();
        assert!(err.to_string().contains("401"), "{err}");
        m.assert();
    }

    #[test]
    fn request_body_has_wav_audio_and_instruction() {
        let body = request_body(MODEL, "Transcribe", b"abc");
        assert_eq!(body["messages"][0]["content"][1]["input_audio"]["data"], "YWJj");
        assert_eq!(body["messages"][0]["content"][1]["input_audio"]["format"], "wav");
        let opts = AsrOptions { glossary: vec!["Tauri".into()], ..AsrOptions::default() };
        assert!(instruction(&opts).contains("Tauri"));
        assert!(instruction(&opts).contains("Do not translate"));
    }
}
