use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use reqwest::{RequestBuilder, Response, StatusCode, Url};
use serde_json::Value;

use crate::http;
use crate::pipeline::CancelToken;
use crate::{Error, Result};

pub const DEFAULT_BASE_URL: &str = "https://openrouter.ai/api/v1";
pub const OPENAI_BASE_URL: &str = "https://api.openai.com/v1";
pub const PROVIDER_ENV: &str = "ANNOTATOR_PROVIDER";
pub const OPENAI_API_KEY_ENV: &str = "OPENAI_API_KEY";
pub const OPENROUTER_API_KEY_ENV: &str = "OPENROUTER_API_KEY";
pub const ANNOTATOR_API_KEY_ENV: &str = "ANNOTATOR_API_KEY";
pub const API_BASE_URL_ENV: &str = "ANNOTATOR_API_BASE_URL";
pub const ASR_MODEL_ENV: &str = "ANNOTATOR_ASR_MODEL";
pub const NOTES_MODEL_ENV: &str = "ANNOTATOR_NOTES_MODEL";
pub const MAX_ATTEMPTS: u32 = 4;
const MAX_RETRY_AFTER: Duration = Duration::from_secs(30);
const MAX_JSON_BYTES: usize = 16 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApiBaseUrl(Url);

impl Default for ApiBaseUrl {
    fn default() -> Self {
        Self(Url::parse(DEFAULT_BASE_URL).expect("valid default API base URL"))
    }
}

impl ApiBaseUrl {
    pub fn openai() -> Self {
        Self(Url::parse(OPENAI_BASE_URL).expect("valid OpenAI API base URL"))
    }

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
        if base
            .0
            .host_str()
            .is_some_and(|host| host.trim_end_matches('.') == "api.openai.com")
            && !base.is_openai()
        {
            return Err(Error::OpenRouter(format!(
                "use {OPENAI_BASE_URL} for OpenAI"
            )));
        }
        if base.0.scheme() == "http" && !base.is_loopback() {
            return Err(Error::OpenRouter(
                "API base URL must use HTTPS for non-loopback hosts".into(),
            ));
        }
        Ok(base)
    }

    pub fn is_openrouter(&self) -> bool {
        self.as_str() == DEFAULT_BASE_URL
    }

    pub fn is_openai(&self) -> bool {
        self.as_str() == OPENAI_BASE_URL
    }

    pub fn same_origin(&self, other: &Self) -> bool {
        self.0.origin() == other.0.origin()
    }

    pub fn is_loopback(&self) -> bool {
        let Some(host) = self.0.host_str() else {
            return false;
        };
        if host.eq_ignore_ascii_case("localhost") {
            return true;
        }
        if let Ok(ip) = host.parse::<std::net::Ipv4Addr>() {
            return ip.is_loopback();
        }
        host.strip_prefix('[')
            .and_then(|s| s.strip_suffix(']'))
            .and_then(|s| s.parse::<std::net::Ipv6Addr>().ok())
            .is_some_and(|ip| ip.is_loopback())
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
        if self.is_openai() {
            OPENAI_API_KEY_ENV
        } else if self.is_openrouter() {
            OPENROUTER_API_KEY_ENV
        } else {
            ANNOTATOR_API_KEY_ENV
        }
    }
}

pub(crate) struct Client {
    http: reqwest::Client,
    base_url: String,
    is_openrouter: bool,
    is_openai: bool,
    #[cfg(test)]
    is_loopback: bool,
    api_key: String,
    backoff: Duration,
    retry_timeouts: bool,
    prompt_tokens: AtomicU64,
    completion_tokens: AtomicU64,
}

impl Client {
    pub(crate) fn new(base_url: &ApiBaseUrl, api_key: &str, timeout: Duration) -> Result<Self> {
        let is_openrouter = base_url.is_openrouter();
        let is_openai = base_url.is_openai();
        let is_loopback = base_url.is_loopback();
        if is_openrouter && api_key.trim().is_empty() {
            return Err(Error::OpenRouter(
                "OPENROUTER_API_KEY is not set (see .env.example)".into(),
            ));
        }
        if is_openai && api_key.trim().is_empty() {
            return Err(Error::OpenRouter(
                "OPENAI_API_KEY is not set (see .env.example)".into(),
            ));
        }
        Ok(Self {
            http: http_client(timeout, is_openrouter || is_openai, is_loopback)?,
            base_url: base_url.as_str().into(),
            is_openrouter,
            is_openai,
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
        self.http = http_client(
            timeout,
            self.is_openrouter || self.is_openai,
            self.is_loopback,
        )
        .unwrap();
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

    pub(crate) fn is_openai(&self) -> bool {
        self.is_openai
    }

    pub(crate) fn model_name(&self, model: &str) -> String {
        let provider = if self.is_openai {
            "openai"
        } else if self.is_openrouter {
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
        http::run(async {
            let response = self
                .authenticate(self.http.get(format!("{}/{path}", self.base_url)))
                .send()
                .await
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
            let invalid =
                || Error::OpenRouter("The notes server returned an invalid model list.".into());
            let bytes = bounded_body(response).await?.map_err(|_| invalid())?;
            serde_json::from_slice(&bytes).map_err(|_| invalid())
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

    pub(crate) fn call_stream(
        &self,
        path: &str,
        text_at: &str,
        body: &Value,
        cancel: &CancelToken,
        on_chunk: &mut dyn FnMut(&str),
    ) -> Result<StreamOutcome> {
        let mut last = String::new();
        let mut wait = None;
        for attempt in 0..MAX_ATTEMPTS {
            cancel.check()?;
            if attempt > 0 {
                cancel.sleep(wait.take().unwrap_or(self.backoff * 2u32.pow(attempt - 1)))?;
            }
            let request = self.post_request(path).json(body);
            match http::run(http::cancellable(
                cancel,
                self.attempt_stream(request, text_at, cancel, on_chunk),
            ))? {
                StreamAttempt::Done {
                    text,
                    prompt_tokens,
                    completion_tokens,
                } => {
                    self.prompt_tokens
                        .fetch_add(prompt_tokens, Ordering::Relaxed);
                    self.completion_tokens
                        .fetch_add(completion_tokens, Ordering::Relaxed);
                    return Ok(StreamOutcome::Done(text));
                }
                StreamAttempt::Unsupported => return Ok(StreamOutcome::Unsupported),
                StreamAttempt::Retry {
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
            cancel.check()?;
            if attempt > 0 {
                cancel.sleep(wait.take().unwrap_or(self.backoff * 2u32.pow(attempt - 1)))?;
            }
            let request = self.post_request(path);
            match http::run(http::cancellable(
                cancel,
                self.attempt(body(request), text_at),
            ))? {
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

    fn post_request(&self, path: &str) -> RequestBuilder {
        let request = self.http.post(format!("{}/{path}", self.base_url));
        let request = self.authenticate(request);
        if self.is_openrouter {
            request.header("X-Title", "meeting-annotator")
        } else {
            request
        }
    }

    async fn attempt(&self, request: RequestBuilder, text_at: &str) -> Result<Attempt> {
        let response = match request.send().await {
            Ok(reply) => reply,
            Err(e) => return self.transport_error(e),
        };
        let status = response.status();
        let retry_after = retry_after_header(&response, status);
        if status.is_success() {
            let bytes = match bounded_body(response).await? {
                Ok(bytes) => bytes,
                Err(e) if e.is_timeout() => return self.transport_error(e),
                Err(e) => {
                    return Ok(Attempt::Retry {
                        message: format!("undecodable response: {}", e.without_url()),
                        retry_after,
                    });
                }
            };
            return parse_json_response(&bytes, text_at, retry_after);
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

    async fn attempt_stream(
        &self,
        request: RequestBuilder,
        text_at: &str,
        cancel: &CancelToken,
        on_chunk: &mut dyn FnMut(&str),
    ) -> Result<StreamAttempt> {
        let mut response = match request.send().await {
            Ok(reply) => reply,
            Err(e) => return self.transport_error(e).map(StreamAttempt::from),
        };
        let status = response.status();
        let retry_after = retry_after_header(&response, status);
        if status.is_success() {
            if response
                .content_length()
                .is_some_and(|size| size > MAX_JSON_BYTES as u64)
            {
                return Err(oversize_response());
            }
            return match content_kind(&response) {
                ContentKind::Json => match bounded_body(response).await? {
                    Ok(bytes) => {
                        parse_json_response(&bytes, text_at, retry_after).map(StreamAttempt::from)
                    }
                    Err(e) if e.is_timeout() => self.transport_error(e).map(StreamAttempt::from),
                    Err(e) => Ok(StreamAttempt::Retry {
                        message: format!("undecodable response: {}", e.without_url()),
                        retry_after,
                    }),
                },
                ContentKind::EventStream => {
                    self.read_sse_stream(response, Vec::new(), retry_after, cancel, on_chunk)
                        .await
                }
                ContentKind::Unknown => {
                    let mut prefix = Vec::new();
                    let kind = loop {
                        match response.chunk().await {
                            Ok(Some(chunk)) if chunk.len() <= MAX_JSON_BYTES - prefix.len() => {
                                prefix.extend_from_slice(&chunk);
                                if let Some(kind) = sniff_content_kind(&prefix) {
                                    break kind;
                                }
                            }
                            Ok(Some(_)) => return Err(oversize_response()),
                            Ok(None) => {
                                return Err(Error::OpenRouter("response without text".into()));
                            }
                            Err(e) if e.is_timeout() => {
                                return self.transport_error(e).map(StreamAttempt::from);
                            }
                            Err(e) => {
                                return Ok(StreamAttempt::Retry {
                                    message: format!("undecodable response: {}", e.without_url()),
                                    retry_after,
                                });
                            }
                        }
                    };
                    match kind {
                        ContentKind::Json => {
                            match read_remaining_bounded(response, prefix).await? {
                                Ok(bytes) => parse_json_response(&bytes, text_at, retry_after)
                                    .map(StreamAttempt::from),
                                Err(e) if e.is_timeout() => {
                                    self.transport_error(e).map(StreamAttempt::from)
                                }
                                Err(e) => Ok(StreamAttempt::Retry {
                                    message: format!("undecodable response: {}", e.without_url()),
                                    retry_after,
                                }),
                            }
                        }
                        ContentKind::EventStream | ContentKind::Unknown => {
                            self.read_sse_stream(response, prefix, retry_after, cancel, on_chunk)
                                .await
                        }
                    }
                }
            };
        }
        let code = status.as_u16();
        let message = format!("HTTP {status}");
        if matches!(code, 400 | 422 | 501) {
            Ok(StreamAttempt::Unsupported)
        } else if code == 429 || code == 408 || status.is_server_error() {
            Ok(StreamAttempt::Retry {
                message,
                retry_after,
            })
        } else if matches!(code, 401..=403) {
            Err(Error::Refused(message))
        } else {
            Err(Error::OpenRouter(message))
        }
    }

    async fn read_sse_stream(
        &self,
        mut response: Response,
        initial: Vec<u8>,
        retry_after: Option<Duration>,
        cancel: &CancelToken,
        on_chunk: &mut dyn FnMut(&str),
    ) -> Result<StreamAttempt> {
        let mut total_bytes = initial.len();
        let mut parser = SseParser::default();
        let mut output_started = false;
        let mut text = String::new();
        let mut prompt_tokens = 0u64;
        let mut completion_tokens = 0u64;

        let mut handle_event = |data: &str| -> Result<Option<SseStop>> {
            let trimmed = data.trim();
            if trimmed.is_empty() {
                return Ok(None);
            }
            if trimmed == "[DONE]" {
                return Ok(Some(SseStop::Done));
            }
            let v = match serde_json::from_str::<Value>(trimmed) {
                Ok(v) => v,
                Err(e) => {
                    let message = format!("undecodable stream chunk: {e}");
                    if output_started {
                        return Err(Error::OpenRouter(message));
                    }
                    return Ok(Some(SseStop::Retry(message)));
                }
            };
            // OpenRouter can send an error object inside an HTTP 200 SSE stream after headers.
            if v.get("error").is_some_and(|error| !error.is_null()) {
                let message = "HTTP 200 stream included an API error".to_owned();
                if output_started {
                    return Err(Error::OpenRouter(message));
                }
                return Ok(Some(SseStop::Retry(message)));
            }
            if let Some(usage) = v.get("usage").filter(|u| u.is_object()) {
                if let Some(p) = usage["prompt_tokens"]
                    .as_u64()
                    .or_else(|| usage["input_tokens"].as_u64())
                {
                    prompt_tokens = p;
                }
                if let Some(c) = usage["completion_tokens"]
                    .as_u64()
                    .or_else(|| usage["output_tokens"].as_u64())
                {
                    completion_tokens = c;
                }
            }
            if let Some(choice) = v.pointer("/choices/0") {
                if choice
                    .get("delta")
                    .and_then(Value::as_object)
                    .is_some_and(|delta| !delta.is_empty())
                    || choice.get("finish_reason").is_some_and(|r| !r.is_null())
                {
                    output_started = true;
                }
                if choice.get("finish_reason").and_then(Value::as_str) == Some("error") {
                    return Err(Error::OpenRouter(
                        "stream ended with a provider error".into(),
                    ));
                }
                if let Some(delta) = choice.pointer("/delta/content").and_then(Value::as_str)
                    && !delta.is_empty()
                {
                    cancel.check()?;
                    output_started = true;
                    text.push_str(delta);
                    on_chunk(delta);
                }
            }
            Ok(None)
        };

        let mut stopped = match parser.push(&initial, &mut handle_event) {
            Ok(stop) => stop,
            Err(SseError::Utf8(message)) if output_started => {
                return Err(Error::OpenRouter(message));
            }
            Err(SseError::Utf8(message)) => {
                return Ok(StreamAttempt::Retry {
                    message,
                    retry_after,
                });
            }
            Err(SseError::Error(error)) => return Err(error),
        };
        if let Some(SseStop::Retry(message)) = stopped {
            return Ok(StreamAttempt::Retry {
                message,
                retry_after,
            });
        }

        while stopped.is_none() {
            match response.chunk().await {
                Ok(Some(chunk)) if chunk.len() <= MAX_JSON_BYTES - total_bytes => {
                    total_bytes += chunk.len();
                    match parser.push(&chunk, &mut handle_event) {
                        Ok(Some(SseStop::Done)) => stopped = Some(SseStop::Done),
                        Ok(Some(SseStop::Retry(message))) => {
                            return Ok(StreamAttempt::Retry {
                                message,
                                retry_after,
                            });
                        }
                        Ok(None) => {}
                        Err(SseError::Utf8(message)) if output_started => {
                            return Err(Error::OpenRouter(message));
                        }
                        Err(SseError::Utf8(message)) => {
                            return Ok(StreamAttempt::Retry {
                                message,
                                retry_after,
                            });
                        }
                        Err(SseError::Error(error)) => return Err(error),
                    }
                }
                Ok(Some(_)) => return Err(oversize_response()),
                Ok(None) => {
                    match parser.finish(&mut handle_event) {
                        Ok(Some(SseStop::Retry(message))) => {
                            return Ok(StreamAttempt::Retry {
                                message,
                                retry_after,
                            });
                        }
                        Ok(_) => {}
                        Err(SseError::Utf8(message)) if output_started => {
                            return Err(Error::OpenRouter(message));
                        }
                        Err(SseError::Utf8(message)) => {
                            return Ok(StreamAttempt::Retry {
                                message,
                                retry_after,
                            });
                        }
                        Err(SseError::Error(error)) => return Err(error),
                    }
                    break;
                }
                Err(e) => {
                    if output_started {
                        let e = e.without_url();
                        if e.is_timeout() {
                            return Err(Error::OpenRouter(format!("request timed out: {e}")));
                        }
                        return Err(Error::OpenRouter(format!("stream interrupted: {e}")));
                    }
                    if e.is_timeout() {
                        return self.transport_error(e).map(StreamAttempt::from);
                    }
                    return Ok(StreamAttempt::Retry {
                        message: e.without_url().to_string(),
                        retry_after,
                    });
                }
            }
        }

        if text.is_empty() {
            return Err(Error::OpenRouter("response without text".into()));
        }
        Ok(StreamAttempt::Done {
            text,
            prompt_tokens,
            completion_tokens,
        })
    }

    fn transport_error(&self, e: reqwest::Error) -> Result<Attempt> {
        let e = e.without_url();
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
) -> Result<reqwest::Client> {
    let builder = reqwest::Client::builder().timeout(timeout);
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
        .map_err(|e| Error::OpenRouter(e.without_url().to_string()))
}

fn oversize_response() -> Error {
    Error::OpenRouter("JSON response exceeds the 16 MiB size limit".into())
}

async fn bounded_body(response: Response) -> Result<reqwest::Result<Vec<u8>>> {
    if response
        .content_length()
        .is_some_and(|size| size > MAX_JSON_BYTES as u64)
    {
        return Err(oversize_response());
    }
    read_remaining_bounded(response, Vec::new()).await
}

async fn read_remaining_bounded(
    mut response: Response,
    mut body: Vec<u8>,
) -> Result<reqwest::Result<Vec<u8>>> {
    loop {
        match response.chunk().await {
            Ok(Some(chunk)) if chunk.len() <= MAX_JSON_BYTES - body.len() => {
                body.extend_from_slice(&chunk);
            }
            Ok(Some(_)) => return Err(oversize_response()),
            Ok(None) => return Ok(Ok(body)),
            Err(e) => return Ok(Err(e)),
        }
    }
}

fn parse_json_response(
    bytes: &[u8],
    text_at: &str,
    retry_after: Option<Duration>,
) -> Result<Attempt> {
    let v = match serde_json::from_slice::<Value>(bytes) {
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
    let tokens = |chat: &str, stt: &str| {
        v["usage"][chat]
            .as_u64()
            .or_else(|| v["usage"][stt].as_u64())
            .unwrap_or(0)
    };
    let prompt_tokens = tokens("prompt_tokens", "input_tokens");
    let completion_tokens = tokens("completion_tokens", "output_tokens");
    v.pointer(text_at)
        .and_then(Value::as_str)
        .map(|s| Attempt::Done {
            text: s.to_owned(),
            prompt_tokens,
            completion_tokens,
        })
        .ok_or_else(|| Error::OpenRouter("response without text".into()))
}

enum ContentKind {
    EventStream,
    Json,
    Unknown,
}

fn content_kind(response: &Response) -> ContentKind {
    let Some(media_type) = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .map(|value| value.split(';').next().unwrap_or("").trim())
    else {
        return ContentKind::Unknown;
    };
    if media_type.eq_ignore_ascii_case("text/event-stream") {
        ContentKind::EventStream
    } else if media_type.eq_ignore_ascii_case("application/json")
        || media_type
            .rsplit_once('+')
            .is_some_and(|(_, suffix)| suffix.eq_ignore_ascii_case("json"))
    {
        ContentKind::Json
    } else {
        ContentKind::Unknown
    }
}

fn sniff_content_kind(bytes: &[u8]) -> Option<ContentKind> {
    let rest = if bytes.starts_with(b"\xEF\xBB\xBF") {
        &bytes[3..]
    } else if (bytes.len() == 1 && bytes[0] == 0xEF) || (bytes.len() == 2 && bytes == [0xEF, 0xBB])
    {
        return None;
    } else {
        bytes
    };
    let first = rest.iter().copied().find(|b| !b.is_ascii_whitespace())?;
    Some(if first == b'{' {
        ContentKind::Json
    } else {
        ContentKind::EventStream
    })
}

fn retry_after_header(response: &Response, status: StatusCode) -> Option<Duration> {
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

pub(crate) enum StreamOutcome {
    Done(String),
    Unsupported,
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

enum StreamAttempt {
    Done {
        text: String,
        prompt_tokens: u64,
        completion_tokens: u64,
    },
    Unsupported,
    Retry {
        message: String,
        retry_after: Option<Duration>,
    },
}

impl From<Attempt> for StreamAttempt {
    fn from(attempt: Attempt) -> Self {
        match attempt {
            Attempt::Done {
                text,
                prompt_tokens,
                completion_tokens,
            } => Self::Done {
                text,
                prompt_tokens,
                completion_tokens,
            },
            Attempt::Retry {
                message,
                retry_after,
            } => Self::Retry {
                message,
                retry_after,
            },
        }
    }
}

enum SseStop {
    Done,
    Retry(String),
}

enum SseError {
    Utf8(String),
    Error(Error),
}

#[derive(Default)]
struct SseParser {
    line: Vec<u8>,
    event: String,
    has_data: bool,
    seen_line: bool,
}

impl SseParser {
    fn push(
        &mut self,
        bytes: &[u8],
        on_event: &mut impl FnMut(&str) -> Result<Option<SseStop>>,
    ) -> std::result::Result<Option<SseStop>, SseError> {
        for &byte in bytes {
            if byte == b'\n' {
                if self.line.last() == Some(&b'\r') {
                    self.line.pop();
                }
                if let Some(stop) = self.finish_line(on_event)? {
                    return Ok(Some(stop));
                }
            } else {
                self.line.push(byte);
            }
        }
        Ok(None)
    }

    fn finish(
        &mut self,
        on_event: &mut impl FnMut(&str) -> Result<Option<SseStop>>,
    ) -> std::result::Result<Option<SseStop>, SseError> {
        if !self.line.is_empty() {
            if self.line.last() == Some(&b'\r') {
                self.line.pop();
            }
            if let Some(stop) = self.finish_line(on_event)? {
                return Ok(Some(stop));
            }
        }
        if self.has_data {
            let data = std::mem::take(&mut self.event);
            self.has_data = false;
            return on_event(&data).map_err(SseError::Error);
        }
        Ok(None)
    }

    fn finish_line(
        &mut self,
        on_event: &mut impl FnMut(&str) -> Result<Option<SseStop>>,
    ) -> std::result::Result<Option<SseStop>, SseError> {
        let raw = std::mem::take(&mut self.line);
        let line = std::str::from_utf8(&raw)
            .map_err(|e| SseError::Utf8(format!("invalid UTF-8 in stream: {e}")))?;
        let line = if !self.seen_line {
            self.seen_line = true;
            line.strip_prefix('\u{feff}').unwrap_or(line)
        } else {
            line
        };
        if line.is_empty() {
            if self.has_data {
                let data = std::mem::take(&mut self.event);
                self.has_data = false;
                return on_event(&data).map_err(SseError::Error);
            }
            return Ok(None);
        }
        if line.starts_with(':') {
            return Ok(None);
        }
        let (field, value) = line.split_once(':').unwrap_or((line, ""));
        if field == "data" {
            let value = value.strip_prefix(' ').unwrap_or(value);
            if self.has_data {
                self.event.push('\n');
            }
            self.event.push_str(value);
            self.has_data = true;
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::net::TcpListener;
    use std::time::Instant;

    use super::*;
    use crate::http::tests::{accept_request, assert_disconnected};

    fn local_client(listener: &TcpListener) -> Client {
        let base =
            ApiBaseUrl::parse(&format!("http://{}", listener.local_addr().unwrap())).unwrap();
        Client::new(&base, "", Duration::from_secs(10)).unwrap()
    }

    #[test]
    fn cancellation_disconnects_requests_waiting_for_headers_or_body() {
        for send_headers in [false, true] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let client = local_client(&listener);
            let cancel = CancelToken::default();
            std::thread::scope(|scope| {
                let server = scope.spawn(|| {
                    let mut connection = accept_request(listener);
                    if send_headers {
                        connection
                            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\n{")
                            .unwrap();
                    }
                    let start = Instant::now();
                    cancel.cancel();
                    assert_disconnected(connection);
                    start
                });
                let error = client
                    .call_with("chat", "/message", &cancel, |request| request)
                    .unwrap_err();
                let returned = Instant::now();
                assert!(matches!(error, Error::Cancelled), "{error}");
                assert!(returned.duration_since(server.join().unwrap()) < Duration::from_secs(1));
            });
        }
    }

    #[test]
    fn model_list_rejects_an_advertised_oversize_body() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let client = local_client(&listener);
        let server = std::thread::spawn(move || {
            let mut connection = accept_request(listener);
            write!(
                connection,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n",
                MAX_JSON_BYTES + 1
            )
            .unwrap();
            assert_disconnected(connection);
        });
        let error = client.get_json::<Value>("models").unwrap_err();
        assert!(error.to_string().contains("16 MiB"), "{error}");
        server.join().unwrap();
    }

    #[test]
    fn chat_rejects_an_oversize_chunked_body_before_its_end() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let client = local_client(&listener);
        let server = std::thread::spawn(move || {
            let mut connection = accept_request(listener);
            connection
                .write_all(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n")
                .unwrap();
            let chunk = vec![b' '; 64 * 1024];
            for _ in 0..MAX_JSON_BYTES / chunk.len() {
                write!(connection, "{:x}\r\n", chunk.len()).unwrap();
                connection.write_all(&chunk).unwrap();
                connection.write_all(b"\r\n").unwrap();
            }
            connection.write_all(b"1\r\n \r\n").unwrap();
            assert_disconnected(connection);
        });
        let error = client
            .call_with("chat", "/message", &CancelToken::default(), |request| {
                request
            })
            .unwrap_err();
        assert!(error.to_string().contains("16 MiB"), "{error}");
        server.join().unwrap();
    }

    #[test]
    fn identifies_only_loopback_hosts() {
        for url in [
            "http://localhost:11434/v1",
            "http://127.0.0.1:1234/v1",
            "http://127.0.0.2:1234/v1",
            "http://[::1]:8000/v1",
        ] {
            assert!(ApiBaseUrl::parse(url).unwrap().is_loopback(), "{url}");
        }
        for url in [
            "https://openrouter.ai/api/v1",
            "https://models.internal:8000/v1",
            "https://localhost.example/v1",
            "https://[2001:db8::1]/v1",
        ] {
            assert!(!ApiBaseUrl::parse(url).unwrap().is_loopback(), "{url}");
        }
    }

    #[test]
    fn validates_api_base_urls_and_displays_only_the_host_and_port() {
        let custom = ApiBaseUrl::parse("  http://[::1]:8080/private/v1/  ").unwrap();
        assert_eq!(custom.as_str(), "http://[::1]:8080/private/v1");
        assert_eq!(custom.host(), "[::1]:8080");
        assert_eq!(custom.key_env(), ANNOTATOR_API_KEY_ENV);
        assert!(!custom.is_openrouter());
        assert!(
            ApiBaseUrl::parse("https://OpenRouter.ai:443/api/v1///")
                .unwrap()
                .is_openrouter()
        );
        let openai = ApiBaseUrl::openai();
        assert!(openai.is_openai());
        assert!(!openai.is_openrouter());
        assert_eq!(openai.key_env(), "OPENAI_API_KEY");
        assert!(
            ApiBaseUrl::parse("https://api.openai.com/v1/")
                .unwrap()
                .is_openai()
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
            "http://api.openai.com/v1",
            "https://api.openai.com/v2",
            "http://models.internal:8000/v1",
            "http://localhost.example/v1",
            "http://[2001:db8::1]/v1",
        ] {
            let error = ApiBaseUrl::parse(invalid).unwrap_err();
            assert!(!error.to_string().contains("secret"), "{error}");
        }
    }

    fn read_http_request(connection: &mut std::net::TcpStream) -> String {
        use std::io::Read;
        let timeout = Some(Duration::from_secs(3));
        connection.set_read_timeout(timeout).unwrap();
        connection.set_write_timeout(timeout).unwrap();
        let mut head = Vec::new();
        while !head.ends_with(b"\r\n\r\n") {
            let mut byte = [0];
            connection.read_exact(&mut byte).unwrap();
            head.push(byte[0]);
        }
        let header_str = String::from_utf8_lossy(&head);
        let content_length = header_str
            .lines()
            .find_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.eq_ignore_ascii_case("content-length")
                    .then(|| value.trim().parse::<usize>().ok())
                    .flatten()
            })
            .unwrap_or(0);
        let mut body = vec![0; content_length];
        connection.read_exact(&mut body).unwrap();
        String::from_utf8(body).unwrap()
    }

    fn write_chunk(connection: &mut std::net::TcpStream, bytes: &[u8]) {
        write!(connection, "{:x}\r\n", bytes.len()).unwrap();
        connection.write_all(bytes).unwrap();
        connection.write_all(b"\r\n").unwrap();
        connection.flush().unwrap();
    }

    #[test]
    fn stream_parses_chunked_sse_with_split_utf8_comments_reasoning_and_usage() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let client = local_client(&listener).with_backoff(Duration::ZERO);
        let server = std::thread::spawn(move || {
            let (mut conn, _) = listener.accept().unwrap();
            let req = read_http_request(&mut conn);
            assert!(req.contains("\"stream\":true"), "{req}");
            conn.write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream; charset=utf-8\r\nTransfer-Encoding: chunked\r\n\r\n",
            )
            .unwrap();
            let event1 = b"\xEF\xBB\xBF: OPENROUTER PROCESSING\r\n\r\ndata: {\"choices\":[{\"delta\":{\"role\":\"assistant\",\"reasoning\":\"hidden\",\"reasoning_content\":\"also hidden\"}}]}\r\n\r\n";
            write_chunk(&mut conn, event1);

            let utf8_event = "data: {\"choices\":[{\"delta\":{\"content\":\"Caf\u{00e9} \u{2014} \u{1f980}\"}}]}\r\n\r\n";
            let raw = utf8_event.as_bytes();
            let split_at = raw.iter().position(|&b| b == 0xC3).unwrap() + 1;
            let split_crab = raw.iter().position(|&b| b == 0xF0).unwrap() + 2;
            write_chunk(&mut conn, &raw[..split_at]);
            write_chunk(&mut conn, &raw[split_at..split_crab]);
            write_chunk(&mut conn, &raw[split_crab..raw.len() - 1]);
            write_chunk(&mut conn, &raw[raw.len() - 1..]);

            write_chunk(
                &mut conn,
                b"data: {\"choices\":[{\"delta\":{\"content\":\" ok\"},\"finish_reason\":\"stop\"}]}\n\n",
            );
            write_chunk(
                &mut conn,
                b"data: {\"choices\":[],\"usage\":{\"prompt_tokens\":42,\"completion_tokens\":17}}\n\n",
            );
            write_chunk(&mut conn, b"data: [DONE]\n\n");
            conn.write_all(b"0\r\n\r\n").unwrap();
        });

        let mut chunks = Vec::new();
        let outcome = client
            .call_stream(
                "chat/completions",
                "/choices/0/message/content",
                &serde_json::json!({"stream": true}),
                &CancelToken::default(),
                &mut |chunk| chunks.push(chunk.to_owned()),
            )
            .unwrap();
        server.join().unwrap();
        assert!(matches!(outcome, StreamOutcome::Done(ref text) if text == "Café — 🦀 ok"));
        assert_eq!(chunks, ["Café — 🦀", " ok"]);
        assert_eq!(client.tokens(), (42, 17));
    }

    #[test]
    fn stream_accepts_non_sse_json_without_fake_chunks() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let client = local_client(&listener).with_backoff(Duration::ZERO);
        let server = std::thread::spawn(move || {
            let (mut conn, _) = listener.accept().unwrap();
            let _ = read_http_request(&mut conn);
            let body = r#"{"choices":[{"message":{"content":"plain reply"}}],"usage":{"prompt_tokens":5,"completion_tokens":3}}"#;
            write!(
                conn,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                body.len(),
                body
            )
            .unwrap();
        });
        let mut chunks = Vec::new();
        let outcome = client
            .call_stream(
                "chat/completions",
                "/choices/0/message/content",
                &serde_json::json!({"stream": true}),
                &CancelToken::default(),
                &mut |chunk| chunks.push(chunk.to_owned()),
            )
            .unwrap();
        server.join().unwrap();
        assert!(matches!(outcome, StreamOutcome::Done(ref text) if text == "plain reply"));
        assert!(chunks.is_empty());
        assert_eq!(client.tokens(), (5, 3));
    }

    #[test]
    fn stream_marks_unsupported_statuses_and_does_not_retry_after_output_begins() {
        for status in [
            "400 Bad Request",
            "422 Unprocessable Entity",
            "501 Not Implemented",
        ] {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let client = local_client(&listener).with_backoff(Duration::ZERO);
            let server = std::thread::spawn(move || {
                let (mut conn, _) = listener.accept().unwrap();
                let _ = read_http_request(&mut conn);
                write!(conn, "HTTP/1.1 {status}\r\nContent-Length: 0\r\n\r\n").unwrap();
            });
            let outcome = client
                .call_stream(
                    "chat/completions",
                    "/choices/0/message/content",
                    &serde_json::json!({"stream": true}),
                    &CancelToken::default(),
                    &mut |_| {},
                )
                .unwrap();
            assert!(matches!(outcome, StreamOutcome::Unsupported), "{status}");
            server.join().unwrap();
        }

        {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let client = local_client(&listener).with_backoff(Duration::ZERO);
            let server = std::thread::spawn(move || {
                let (mut conn, _) = listener.accept().unwrap();
                let _ = read_http_request(&mut conn);
                conn.write_all(b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\n\r\n")
                    .unwrap();
            });
            let err = client
                .call_stream(
                    "chat/completions",
                    "/choices/0/message/content",
                    &serde_json::json!({"stream": true}),
                    &CancelToken::default(),
                    &mut |_| {},
                )
                .err()
                .expect("401 must fail as refused");
            assert!(matches!(err, Error::Refused(_)), "{err}");
            server.join().unwrap();
        }

        {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let client = local_client(&listener).with_backoff(Duration::ZERO);
            let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let server_calls = calls.clone();
            let server = std::thread::spawn(move || {
                let (mut conn, _) = listener.accept().unwrap();
                server_calls.fetch_add(1, Ordering::SeqCst);
                let _ = read_http_request(&mut conn);
                conn.write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n",
                )
                .unwrap();
                write_chunk(
                    &mut conn,
                    b"data: {\"choices\":[{\"delta\":{\"content\":\"partial\"}}]}\n\n",
                );
            });
            let mut chunks = Vec::new();
            let err = client
                .call_stream(
                    "chat/completions",
                    "/choices/0/message/content",
                    &serde_json::json!({"stream": true}),
                    &CancelToken::default(),
                    &mut |c| chunks.push(c.to_owned()),
                )
                .err()
                .expect("mid-stream disconnect must fail");
            assert!(matches!(err, Error::OpenRouter(_)), "{err}");
            assert_eq!(chunks, ["partial"]);
            server.join().unwrap();
            assert_eq!(calls.load(Ordering::SeqCst), 1);
        }

        {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let client = local_client(&listener).with_backoff(Duration::ZERO);
            let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let server_calls = calls.clone();
            let server = std::thread::spawn(move || {
                let (mut conn, _) = listener.accept().unwrap();
                server_calls.fetch_add(1, Ordering::SeqCst);
                let _ = read_http_request(&mut conn);
                conn.write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n",
                )
                .unwrap();
                write_chunk(
                    &mut conn,
                    b"data: {\"choices\":[{\"delta\":{\"reasoning\":\"thinking\"}}]}\n\n",
                );
                write_chunk(&mut conn, b"data: {\"error\":{\"message\":\"failed\"}}\n\n");
                conn.write_all(b"0\r\n\r\n").unwrap();
            });
            let err = client
                .call_stream(
                    "chat/completions",
                    "/choices/0/message/content",
                    &serde_json::json!({"stream": true}),
                    &CancelToken::default(),
                    &mut |_| {},
                )
                .err()
                .expect("post-reasoning error must fail");
            assert!(matches!(err, Error::OpenRouter(_)), "{err}");
            server.join().unwrap();
            assert_eq!(calls.load(Ordering::SeqCst), 1);
        }

        {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let client = local_client(&listener).with_backoff(Duration::ZERO);
            let server = std::thread::spawn(move || {
                for attempt in 0..2 {
                    let (mut conn, _) = listener.accept().unwrap();
                    let _ = read_http_request(&mut conn);
                    conn.write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n",
                    )
                    .unwrap();
                    if attempt == 0 {
                        write_chunk(&mut conn, b": OPENROUTER PROCESSING\n\n");
                        write_chunk(&mut conn, b"data: {\"error\":{\"message\":\"busy\"}}\n\n");
                    } else {
                        write_chunk(
                            &mut conn,
                            b"data: {\"choices\":[{\"delta\":{\"content\":\"recovered\"}}]}\n\n",
                        );
                        write_chunk(&mut conn, b"data: [DONE]\n\n");
                    }
                    conn.write_all(b"0\r\n\r\n").unwrap();
                }
            });
            let outcome = client
                .call_stream(
                    "chat/completions",
                    "/choices/0/message/content",
                    &serde_json::json!({"stream": true}),
                    &CancelToken::default(),
                    &mut |_| {},
                )
                .unwrap();
            assert!(matches!(outcome, StreamOutcome::Done(ref text) if text == "recovered"));
            server.join().unwrap();
        }
    }

    #[test]
    fn stream_cancellation_disconnects_and_oversize_sse_is_rejected() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let client = local_client(&listener).with_backoff(Duration::ZERO);
        let cancel = CancelToken::default();
        std::thread::scope(|scope| {
            let server = scope.spawn(|| {
                let (mut conn, _) = listener.accept().unwrap();
                let _ = read_http_request(&mut conn);
                conn.write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n",
                )
                .unwrap();
                write_chunk(
                    &mut conn,
                    b"data: {\"choices\":[{\"delta\":{\"content\":\"first\"}}]}\n\n",
                );
                assert_disconnected(conn);
            });
            let mut seen = Vec::new();
            let err = client
                .call_stream(
                    "chat/completions",
                    "/choices/0/message/content",
                    &serde_json::json!({"stream": true}),
                    &cancel,
                    &mut |chunk| {
                        seen.push(chunk.to_owned());
                        cancel.cancel();
                    },
                )
                .err()
                .expect("cancellation must stop stream");
            assert!(matches!(err, Error::Cancelled), "{err}");
            assert_eq!(seen, ["first"]);
            server.join().unwrap();
        });

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let client = local_client(&listener).with_backoff(Duration::ZERO);
        let server = std::thread::spawn(move || {
            let (mut conn, _) = listener.accept().unwrap();
            let _ = read_http_request(&mut conn);
            conn.write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n",
            )
            .unwrap();
            let pad = vec![b' '; 64 * 1024];
            for _ in 0..MAX_JSON_BYTES / pad.len() {
                write_chunk(&mut conn, &pad);
            }
            write_chunk(&mut conn, b"x");
            assert_disconnected(conn);
        });
        let err = client
            .call_stream(
                "chat/completions",
                "/choices/0/message/content",
                &serde_json::json!({"stream": true}),
                &CancelToken::default(),
                &mut |_| {},
            )
            .err()
            .expect("oversize stream must fail");
        assert!(err.to_string().contains("16 MiB"), "{err}");
        server.join().unwrap();
    }
}
