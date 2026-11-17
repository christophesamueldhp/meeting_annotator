//! HTTP client shared by the OpenRouter engines (speech and notes): API key, retries, usage.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::Duration;

use serde_json::Value;

use crate::pipeline::{CANCEL_POLL, CancelToken};
use crate::{Error, Result};

pub const DEFAULT_BASE_URL: &str = "https://openrouter.ai/api/v1";
pub const MAX_ATTEMPTS: u32 = 4;
const MAX_RETRY_AFTER: Duration = Duration::from_secs(30);

pub(crate) struct Client {
    http: reqwest::blocking::Client,
    base_url: String,
    api_key: String,
    backoff: Duration,
    retry_timeouts: bool,
    prompt_tokens: AtomicU64,
    completion_tokens: AtomicU64,
}

/// Status, `Retry-After` and body of one HTTP exchange.
type Reply = (
    reqwest::StatusCode,
    Option<Duration>,
    reqwest::Result<Vec<u8>>,
);

impl Client {
    pub(crate) fn new(api_key: &str, timeout: Duration) -> Result<Self> {
        if api_key.trim().is_empty() {
            return Err(Error::OpenRouter(
                "OPENROUTER_API_KEY is not set (see .env.example)".into(),
            ));
        }
        Ok(Self {
            http: http_client(timeout)?,
            base_url: DEFAULT_BASE_URL.into(),
            api_key: api_key.trim().into(),
            backoff: Duration::from_secs(2),
            retry_timeouts: true,
            prompt_tokens: AtomicU64::new(0),
            completion_tokens: AtomicU64::new(0),
        })
    }

    #[cfg(test)]
    pub(crate) fn with_timeout(mut self, timeout: Duration) -> Self {
        self.http = http_client(timeout).unwrap();
        self
    }

    /// A request that times out is reported instead of sent again.
    pub(crate) fn without_timeout_retries(mut self) -> Self {
        self.retry_timeouts = false;
        self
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
    /// limits, timeouts and server errors up to `MAX_ATTEMPTS` times. Returns `Error::Cancelled`
    /// soon after `cancel` fires, also mid-request or while waiting to retry.
    pub(crate) fn call(
        &self,
        path: &str,
        text_at: &str,
        body: &Value,
        cancel: &CancelToken,
    ) -> Result<String> {
        let mut last = String::new();
        let mut wait = None;
        for attempt in 0..MAX_ATTEMPTS {
            if attempt > 0 {
                cancel.sleep(wait.take().unwrap_or(self.backoff * 2u32.pow(attempt - 1)))?;
            }
            match self.attempt(path, text_at, body, cancel)? {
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

    fn attempt(
        &self,
        path: &str,
        text_at: &str,
        body: &Value,
        cancel: &CancelToken,
    ) -> Result<Attempt> {
        let request = self
            .http
            .post(format!("{}/{path}", self.base_url))
            .bearer_auth(&self.api_key)
            .header("X-Title", "meeting-annotator")
            .json(body);
        let (status, retry_after, read) = match send(request, cancel)? {
            Ok(reply) => reply,
            Err(e) => return self.transport_error(e),
        };
        let parsed = match read {
            Ok(bytes) => serde_json::from_slice::<Value>(&bytes).map_err(|e| e.to_string()),
            Err(e) if e.is_timeout() => return self.transport_error(e),
            Err(e) => Err(e.to_string()),
        };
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
        } else if matches!(status.as_u16(), 401..=403) {
            Err(Error::Refused(message))
        } else {
            Err(Error::OpenRouter(message)) // e.g. 400: retrying cannot help
        }
    }

    fn transport_error(&self, e: reqwest::Error) -> Result<Attempt> {
        if e.is_timeout() && !self.retry_timeouts {
            return Err(Error::OpenRouter(format!("request timed out: {e}")));
        }
        if e.is_timeout() || e.is_connect() || e.is_request() {
            return Ok(Attempt::Retry {
                message: e.to_string(),
                retry_after: None,
            });
        }
        Err(Error::OpenRouter(e.to_string()))
    }
}

fn http_client(timeout: Duration) -> Result<reqwest::blocking::Client> {
    reqwest::blocking::Client::builder()
        .timeout(timeout)
        .build()
        .map_err(|e| Error::OpenRouter(e.to_string()))
}

/// Sends `request` and reads the body on a helper thread, so a cancel takes effect while the
/// request is in flight. A cancelled request's thread finishes or times out on its own.
fn send(
    request: reqwest::blocking::RequestBuilder,
    cancel: &CancelToken,
) -> Result<reqwest::Result<Reply>> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let reply = request.send().map(|response| {
            let status = response.status();
            let retry_after = retry_after_header(&response, status);
            (status, retry_after, response.bytes().map(|b| b.to_vec()))
        });
        let _ = tx.send(reply);
    });
    loop {
        match rx.recv_timeout(CANCEL_POLL) {
            Ok(reply) => return Ok(reply),
            Err(RecvTimeoutError::Timeout) => cancel.check()?,
            Err(RecvTimeoutError::Disconnected) => {
                return Err(Error::OpenRouter(
                    "the request ended without a reply".into(),
                ));
            }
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
