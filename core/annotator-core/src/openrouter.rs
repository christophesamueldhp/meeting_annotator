use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::Duration;

use reqwest::Url;
use reqwest::blocking::RequestBuilder;
use serde_json::Value;

use crate::pipeline::{CANCEL_POLL, CancelToken};
use crate::{Error, Result};

pub const DEFAULT_BASE_URL: &str = "https://openrouter.ai/api/v1";
pub const API_BASE_URL_ENV: &str = "ANNOTATOR_API_BASE_URL";
pub const MAX_ATTEMPTS: u32 = 4;
const MAX_RETRY_AFTER: Duration = Duration::from_secs(30);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApiBaseUrl(Url);

impl Default for ApiBaseUrl {
    fn default() -> Self {
        Self(Url::parse(DEFAULT_BASE_URL).expect("valid default API base URL"))
    }
}

impl ApiBaseUrl {
    pub fn parse(value: &str) -> Result<Self> {
        let value = value.trim();
        let invalid = || {
            Error::OpenRouter(
                "API base URL must be an HTTP or HTTPS URL without credentials, a query, or a fragment".into(),
            )
        };
        let mut url = Url::parse(value).map_err(|_| invalid())?;
        if !matches!(url.scheme(), "http" | "https")
            || !value
                .split_once("://")
                .is_some_and(|(_, rest)| !rest.is_empty() && !rest.starts_with(['/', '\\']))
            || url.host().is_none()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
        {
            return Err(invalid());
        }
        let path = url.path().trim_end_matches('/').to_owned();
        url.set_path(&path);
        let base = Self(url);
        if base
            .0
            .host_str()
            .is_some_and(|host| host.trim_end_matches('.') == "openrouter.ai")
            && !base.is_openrouter()
        {
            return Err(Error::OpenRouter(format!(
                "use {DEFAULT_BASE_URL} for OpenRouter"
            )));
        }
        Ok(base)
    }

    pub fn is_openrouter(&self) -> bool {
        self.as_str() == DEFAULT_BASE_URL
    }

    pub fn is_loopback(&self) -> bool {
        matches!(
            self.0.host_str(),
            Some("localhost" | "127.0.0.1" | "::1" | "[::1]")
        )
    }

    pub fn as_str(&self) -> &str {
        self.0.as_str().trim_end_matches('/')
    }

    pub fn host(&self) -> String {
        let host = self.0.host_str().expect("validated API host");
        match self.0.port() {
            Some(port) => format!("{host}:{port}"),
            None => host.into(),
        }
    }

    pub fn key_env(&self) -> &'static str {
        if self.is_openrouter() {
            "OPENROUTER_API_KEY"
        } else {
            "ANNOTATOR_API_KEY"
        }
    }
}

pub(crate) struct Client {
    http: reqwest::blocking::Client,
    base_url: String,
    is_openrouter: bool,
    #[cfg(test)]
    is_loopback: bool,
    api_key: String,
    backoff: Duration,
    retry_timeouts: bool,
    prompt_tokens: AtomicU64,
    completion_tokens: AtomicU64,
}

type Reply = (
    reqwest::StatusCode,
    Option<Duration>,
    reqwest::Result<Vec<u8>>,
);

impl Client {
    pub(crate) fn new(base_url: &ApiBaseUrl, api_key: &str, timeout: Duration) -> Result<Self> {
        let is_openrouter = base_url.is_openrouter();
        let is_loopback = base_url.is_loopback();
        if is_openrouter && api_key.trim().is_empty() {
            return Err(Error::OpenRouter(
                "OPENROUTER_API_KEY is not set (see .env.example)".into(),
            ));
        }
        Ok(Self {
            http: http_client(timeout, is_openrouter, is_loopback)?,
            base_url: base_url.as_str().into(),
            is_openrouter,
            #[cfg(test)]
            is_loopback,
            api_key: api_key.trim().into(),
            backoff: Duration::from_secs(2),
            retry_timeouts: true,
            prompt_tokens: AtomicU64::new(0),
            completion_tokens: AtomicU64::new(0),
        })
    }

    #[cfg(test)]
    pub(crate) fn with_timeout(mut self, timeout: Duration) -> Self {
        self.http = http_client(timeout, self.is_openrouter, self.is_loopback).unwrap();
        self
    }

    pub(crate) fn without_timeout_retries(mut self) -> Self {
        self.retry_timeouts = false;
        self
    }

    #[cfg(test)]
    pub(crate) fn with_base_url(mut self, url: &str) -> Self {
        self.base_url = url.trim_end_matches('/').into();
        self
    }

    pub(crate) fn with_backoff(mut self, backoff: Duration) -> Self {
        self.backoff = backoff;
        self
    }

    pub(crate) fn tokens(&self) -> (u64, u64) {
        (
            self.prompt_tokens.load(Ordering::Relaxed),
            self.completion_tokens.load(Ordering::Relaxed),
        )
    }

    pub(crate) fn is_openrouter(&self) -> bool {
        self.is_openrouter
    }

    pub(crate) fn model_name(&self, model: &str) -> String {
        let provider = if self.is_openrouter {
            "openrouter"
        } else {
            "self-hosted"
        };
        format!("{provider}:{model}")
    }

    fn authenticate(&self, request: RequestBuilder) -> RequestBuilder {
        if self.api_key.is_empty() {
            request
        } else {
            request.bearer_auth(&self.api_key)
        }
    }

    pub(crate) fn get_json<T: serde::de::DeserializeOwned>(&self, path: &str) -> Result<T> {
        let response = self
            .authenticate(self.http.get(format!("{}/{path}", self.base_url)))
            .send()
            .map_err(|e| {
                Error::OpenRouter(format!(
                    "Could not reach the notes server: {}",
                    e.without_url()
                ))
            })?;
        let status = response.status();
        if !status.is_success() {
            return Err(Error::OpenRouter(format!(
                "Could not list notes models: HTTP {status}"
            )));
        }
        response.json().map_err(|_| {
            Error::OpenRouter("The notes server returned an invalid model list.".into())
        })
    }

    pub(crate) fn call(
        &self,
        path: &str,
        text_at: &str,
        body: &Value,
        cancel: &CancelToken,
    ) -> Result<String> {
        self.call_with(path, text_at, cancel, |request| request.json(body))
    }

    pub(crate) fn call_with(
        &self,
        path: &str,
        text_at: &str,
        cancel: &CancelToken,
        body: impl Fn(RequestBuilder) -> RequestBuilder,
    ) -> Result<String> {
        let mut last = String::new();
        let mut wait = None;
        for attempt in 0..MAX_ATTEMPTS {
            if attempt > 0 {
                cancel.sleep(wait.take().unwrap_or(self.backoff * 2u32.pow(attempt - 1)))?;
            }
            let request = self.http.post(format!("{}/{path}", self.base_url));
            let request = self.authenticate(request);
            let request = if self.is_openrouter {
                request.header("X-Title", "meeting-annotator")
            } else {
                request
            };
            match self.attempt(body(request), text_at, cancel)? {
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
        request: RequestBuilder,
        text_at: &str,
        cancel: &CancelToken,
    ) -> Result<Attempt> {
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
            if v.get("error").is_some_and(|error| !error.is_null()) {
                return Ok(Attempt::Retry {
                    message: "HTTP 200 included an API error".into(),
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
                .ok_or_else(|| Error::OpenRouter("response without text".into()));
        }
        let message = format!("HTTP {status}");
        if status.as_u16() == 429 || status.as_u16() == 408 || status.is_server_error() {
            Ok(Attempt::Retry {
                message,
                retry_after,
            })
        } else if matches!(status.as_u16(), 401..=403) {
            Err(Error::Refused(message))
        } else {
            Err(Error::OpenRouter(message))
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

fn http_client(
    timeout: Duration,
    is_openrouter: bool,
    is_loopback: bool,
) -> Result<reqwest::blocking::Client> {
    let builder = reqwest::blocking::Client::builder().timeout(timeout);
    let builder = if is_loopback {
        builder.no_proxy()
    } else {
        builder
    };
    let builder = if is_openrouter {
        builder
    } else {
        builder.redirect(reqwest::redirect::Policy::none())
    };
    builder
        .build()
        .map_err(|e| Error::OpenRouter(e.to_string()))
}

fn send(
    request: reqwest::blocking::RequestBuilder,
    cancel: &CancelToken,
) -> Result<reqwest::Result<Reply>> {
    cancel.check()?;
    let (tx, rx) = mpsc::channel();
    let worker_cancel = cancel.clone();
    thread::spawn(move || {
        if worker_cancel.is_cancelled() {
            return;
        }
        let reply = request.send().map(|response| {
            let status = response.status();
            let retry_after = retry_after_header(&response, status);
            (status, retry_after, response.bytes().map(|b| b.to_vec()))
        });
        let _ = tx.send(reply);
    });
    loop {
        let result = rx.recv_timeout(CANCEL_POLL);
        cancel.check()?;
        match result {
            Ok(reply) => return Ok(reply),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                return Err(Error::OpenRouter(
                    "the request ended without a reply".into(),
                ));
            }
        }
    }
}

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifies_only_loopback_hosts() {
        for url in [
            "http://localhost:11434/v1",
            "http://127.0.0.1:1234/v1",
            "http://[::1]:8000/v1",
        ] {
            assert!(ApiBaseUrl::parse(url).unwrap().is_loopback(), "{url}");
        }
        for url in [
            "https://openrouter.ai/api/v1",
            "http://models.internal:8000/v1",
            "http://localhost.example/v1",
            "http://[2001:db8::1]/v1",
        ] {
            assert!(!ApiBaseUrl::parse(url).unwrap().is_loopback(), "{url}");
        }
    }

    #[test]
    fn validates_api_base_urls_and_displays_only_the_host_and_port() {
        let custom = ApiBaseUrl::parse("  http://[::1]:8080/private/v1/  ").unwrap();
        assert_eq!(custom.as_str(), "http://[::1]:8080/private/v1");
        assert_eq!(custom.host(), "[::1]:8080");
        assert!(!custom.is_openrouter());
        assert!(
            ApiBaseUrl::parse("https://OpenRouter.ai:443/api/v1///")
                .unwrap()
                .is_openrouter()
        );
        for invalid in [
            "",
            "internal/v1",
            "https:///v1",
            "file:///v1",
            "https://user:secret@internal/v1",
            "https://internal/v1?key=secret",
            "https://internal/v1#secret",
            "http://openrouter.ai/api/v1",
            "https://openrouter.ai./api/v1",
        ] {
            let error = ApiBaseUrl::parse(invalid).unwrap_err();
            assert!(!error.to_string().contains("secret"), "{error}");
        }
    }
}
