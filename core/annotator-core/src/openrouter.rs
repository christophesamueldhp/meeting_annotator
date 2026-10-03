//! HTTP client shared by the OpenRouter engines (speech and notes): API key, retries, usage.

use std::sync::atomic::{AtomicU64, Ordering};
use std::thread::sleep;
use std::time::Duration;

use serde_json::Value;

use crate::{Error, Result};

pub const DEFAULT_BASE_URL: &str = "https://openrouter.ai/api/v1";
pub const MAX_ATTEMPTS: u32 = 4;
const MAX_RETRY_AFTER: Duration = Duration::from_secs(30);

pub(crate) struct Client {
    http: reqwest::blocking::Client,
    base_url: String,
    api_key: String,
    backoff: Duration,
    prompt_tokens: AtomicU64,
    completion_tokens: AtomicU64,
}

impl Client {
    pub(crate) fn new(api_key: &str, timeout: Duration) -> Result<Self> {
        if api_key.trim().is_empty() {
            return Err(Error::OpenRouter(
                "OPENROUTER_API_KEY is not set (see .env.example)".into(),
            ));
        }
        let http = reqwest::blocking::Client::builder()
            .timeout(timeout)
            .build()
            .map_err(|e| Error::OpenRouter(e.to_string()))?;
        Ok(Self {
            http,
            base_url: DEFAULT_BASE_URL.into(),
            api_key: api_key.trim().into(),
            backoff: Duration::from_secs(2),
            prompt_tokens: AtomicU64::new(0),
            completion_tokens: AtomicU64::new(0),
        })
    }

    /// Overrides the API base URL; only meant for pointing tests at a mock server.
    pub(crate) fn with_base_url(mut self, url: &str) -> Self {
        self.base_url = url.trim_end_matches('/').into();
        self
    }

    pub(crate) fn with_backoff(mut self, backoff: Duration) -> Self {
        self.backoff = backoff;
        self
    }

    /// Prompt and completion tokens over all successful calls.
    pub(crate) fn tokens(&self) -> (u64, u64) {
        (
            self.prompt_tokens.load(Ordering::Relaxed),
            self.completion_tokens.load(Ordering::Relaxed),
        )
    }

    /// POSTs `body` to `path` and returns the string at JSON pointer `text_at`, retrying rate
    /// limits, timeouts and server errors up to `MAX_ATTEMPTS` times.
    pub(crate) fn call(&self, path: &str, text_at: &str, body: &Value) -> Result<String> {
        let mut last = String::new();
        let mut wait = None;
        for attempt in 0..MAX_ATTEMPTS {
            if attempt > 0 {
                sleep(wait.take().unwrap_or(self.backoff * 2u32.pow(attempt - 1)));
            }
            match self.attempt(path, text_at, body)? {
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

    fn attempt(&self, path: &str, text_at: &str, body: &Value) -> Result<Attempt> {
        let sent = self
            .http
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
                    text: s.to_owned(),
                    prompt_tokens,
                    completion_tokens,
                })
                .ok_or_else(|| {
                    // Only the start of the body: a toast must not carry a whole response.
                    let body: String = v.to_string().chars().take(200).collect();
                    Error::OpenRouter(format!("response without text: {body}"))
                });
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
