use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value, json};

use super::LlmEngine;
use crate::openrouter::{ApiBaseUrl, Client, StreamOutcome};
use crate::pipeline::CancelToken;
use crate::{Error, Result};

/// Remote chat models allowed for notes and Ask meetings.
pub const NOTES_MODELS: &[&str] = &[
    "gpt-6-luna",
    "gpt-5.6-luna",
    "deepseek/deepseek-v3.2",
    "google/gemma-4-31b-it",
];
pub const OPENAI_NOTES_MODEL: &str = "gpt-6-luna";
pub const NOTES_MODEL: &str = "deepseek/deepseek-v3.2";
pub const NOTES_REASONING: bool = true;

pub fn default_notes_model(base_url: &ApiBaseUrl) -> &'static str {
    if base_url.is_openai() {
        OPENAI_NOTES_MODEL
    } else {
        NOTES_MODEL
    }
}

fn is_openai_reasoning_model(model: &str) -> bool {
    let lower = model.to_ascii_lowercase();
    lower.starts_with("gpt-6")
        || lower.starts_with("gpt-5")
        || lower.starts_with("o1")
        || lower.starts_with("o3")
        || lower.starts_with("o4")
        || lower.contains("luna")
}
const TIMEOUT: Duration = Duration::from_secs(300);
const LIST_MODELS_TIMEOUT: Duration = Duration::from_secs(8);

#[derive(Deserialize)]
struct ModelList {
    data: Vec<ModelEntry>,
}

#[derive(Deserialize)]
struct ModelEntry {
    id: String,
}

pub struct OpenRouterLlm {
    client: Client,
    model: String,
    reasoning: bool,
}

impl OpenRouterLlm {
    pub fn new(model: &str, api_key: &str) -> Result<Self> {
        Self::for_endpoint(model, &ApiBaseUrl::default(), api_key)
    }

    pub fn for_endpoint(model: &str, base_url: &ApiBaseUrl, api_key: &str) -> Result<Self> {
        let model = model.trim();
        if model.is_empty() {
            return Err(Error::OpenRouter("Choose a notes model.".into()));
        }
        if !base_url.is_loopback() && !NOTES_MODELS.contains(&model) {
            return Err(Error::OpenRouter(format!(
                "model '{model}' is not on the supported model allowlist: {}",
                NOTES_MODELS.join(", ")
            )));
        }
        Ok(Self {
            client: Client::new(base_url, api_key, TIMEOUT)?.without_timeout_retries(),
            model: model.into(),
            reasoning: false,
        })
    }

    pub fn list_models(base_url: &ApiBaseUrl, api_key: &str) -> Result<Vec<String>> {
        let client = Client::new(base_url, api_key, LIST_MODELS_TIMEOUT)?;
        let list: ModelList = client.get_json("models")?;
        let mut models: Vec<_> = list
            .data
            .into_iter()
            .filter_map(|entry| {
                let id = entry.id.trim();
                (!id.is_empty()).then(|| id.to_owned())
            })
            .collect();
        models.sort_unstable();
        models.dedup();
        Ok(models)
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

    #[cfg(test)]
    fn with_timeout(mut self, timeout: Duration) -> Self {
        self.client = self.client.with_timeout(timeout);
        self
    }

    /// Asks the model to think before answering (OpenRouter's unified `reasoning` switch).
    pub fn with_reasoning(mut self, on: bool) -> Self {
        self.reasoning = on;
        self
    }

    /// Prompt and completion tokens so far.
    pub fn tokens(&self) -> (u64, u64) {
        self.client.tokens()
    }

    fn request_body(&self, system: &str, user: &str) -> Value {
        if self.client.is_openai() {
            openai_chat_body(&self.model, system, user, self.reasoning)
        } else {
            chat_body(
                &self.model,
                system,
                user,
                self.reasoning && self.client.is_openrouter(),
            )
        }
    }
}

pub fn chat_body(model: &str, system: &str, user: &str, reasoning: bool) -> Value {
    let mut body = json!({
        "model": model,
        "temperature": 0.2,
        "messages": [
            {"role": "system", "content": system},
            {"role": "user", "content": user}
        ]
    });
    if reasoning {
        body["reasoning"] = json!({"enabled": true});
    }
    body
}

pub fn openai_chat_body(model: &str, system: &str, user: &str, reasoning: bool) -> Value {
    let mut body = json!({
        "model": model,
        "messages": [
            {"role": "system", "content": system},
            {"role": "user", "content": user}
        ]
    });
    if is_openai_reasoning_model(model) {
        if reasoning {
            body["reasoning_effort"] = json!("low");
        } else {
            body["reasoning_effort"] = json!("none");
            body["temperature"] = json!(0.2);
        }
    } else {
        body["temperature"] = json!(0.2);
    }
    body
}

impl LlmEngine for OpenRouterLlm {
    fn complete(&self, system: &str, user: &str) -> Result<String> {
        self.complete_cancel(system, user, &CancelToken::default())
    }

    fn complete_cancel(&self, system: &str, user: &str, cancel: &CancelToken) -> Result<String> {
        let body = self.request_body(system, user);
        self.client.call(
            "chat/completions",
            "/choices/0/message/content",
            &body,
            cancel,
        )
    }

    fn complete_stream(
        &self,
        system: &str,
        user: &str,
        cancel: &CancelToken,
        on_chunk: &mut dyn FnMut(&str),
    ) -> Result<String> {
        let mut body = self.request_body(system, user);
        body["stream"] = json!(true);
        if self.client.is_openai() {
            body["stream_options"] = json!({"include_usage": true});
        }
        match self.client.call_stream(
            "chat/completions",
            "/choices/0/message/content",
            &body,
            cancel,
            on_chunk,
        )? {
            StreamOutcome::Done(text) => Ok(text),
            StreamOutcome::Unsupported => self.complete_cancel(system, user, cancel),
        }
    }

    fn name(&self) -> String {
        self.client.model_name(&self.model)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use httpmock::prelude::*;

    #[test]
    fn only_allowlisted_models_and_a_key_are_accepted() {
        assert!(matches!(
            OpenRouterLlm::new("openai/gpt-4o", "k"),
            Err(Error::OpenRouter(_))
        ));
        assert!(matches!(
            OpenRouterLlm::new(NOTES_MODEL, " "),
            Err(Error::OpenRouter(_))
        ));
        assert!(NOTES_MODELS.contains(&NOTES_MODEL));
        assert!(OpenRouterLlm::new(NOTES_MODEL, "k").is_ok());
    }

    #[test]
    fn sends_system_and_user_messages_and_returns_the_content() {
        let server = MockServer::start();
        let m = server.mock(|when, then| {
            when.method(POST)
                .path("/chat/completions")
                .header("authorization", "Bearer test-key")
                .json_body_includes(r#"{"model":"deepseek/deepseek-v3.2","temperature":0.2}"#)
                .json_body_includes(r#"{"messages":[{"role":"system","content":"SYS"},{"role":"user","content":"USER"}]}"#);
            then.status(200).json_body(json!({
                "choices": [{"message": {"role": "assistant", "content": "{\"summary\": \"x\"}"}}],
                "usage": {"prompt_tokens": 100, "completion_tokens": 20}
            }));
        });
        let llm = OpenRouterLlm::new(NOTES_MODEL, "test-key")
            .unwrap()
            .with_base_url(&server.base_url())
            .with_backoff(Duration::ZERO);
        assert_eq!(llm.complete("SYS", "USER").unwrap(), "{\"summary\": \"x\"}");
        assert_eq!(llm.tokens(), (100, 20));
        assert_eq!(llm.name(), "openrouter:deepseek/deepseek-v3.2");
        m.assert();
    }

    #[test]
    fn self_hosted_chat_omits_openrouter_extensions_and_accepts_an_optional_key() {
        let server = MockServer::start();
        let anon = server.mock(|when, then| {
            when.method(POST)
                .path("/v1/chat/completions")
                .header_missing("authorization")
                .json_body_includes(r#"{"model":"gemma3:27b"}"#)
                .body_excludes("reasoning");
            then.status(200)
                .json_body(json!({"choices": [{"message": {"content": "anonymous"}}]}));
        });
        let with_key = server.mock(|when, then| {
            when.method(POST)
                .path("/v1/chat/completions")
                .header("authorization", "Bearer custom-key")
                .json_body_includes(r#"{"model":"gemma3:27b"}"#)
                .body_excludes("reasoning");
            then.status(200)
                .json_body(json!({"choices": [{"message": {"content": "authenticated"}}]}));
        });
        let base = ApiBaseUrl::parse(&format!("{}/v1", server.base_url())).unwrap();
        for (key, expected) in [("", "anonymous"), (" custom-key ", "authenticated")] {
            let llm = OpenRouterLlm::for_endpoint("gemma3:27b", &base, key)
                .unwrap()
                .with_reasoning(true);
            assert_eq!(llm.complete("SYS", "USER").unwrap(), expected);
        }
        assert!(OpenRouterLlm::for_endpoint(NOTES_MODEL, &ApiBaseUrl::default(), "").is_err());
        anon.assert();
        with_key.assert();
    }

    #[test]
    fn only_loopback_accepts_arbitrary_nonempty_model_tags() {
        let local = ApiBaseUrl::parse("http://[::1]:1234/v1").unwrap();
        let remote = ApiBaseUrl::parse("https://models.internal:8000/v1").unwrap();
        let llm = OpenRouterLlm::for_endpoint(" gemma3:27b ", &local, "").unwrap();
        assert_eq!(llm.name(), "self-hosted:gemma3:27b");
        assert!(OpenRouterLlm::for_endpoint(" ", &local, "").is_err());
        assert!(OpenRouterLlm::for_endpoint("gemma3:27b", &remote, "").is_err());
        assert!(OpenRouterLlm::for_endpoint(NOTES_MODEL, &remote, "").is_ok());
    }

    #[test]
    fn lists_sorted_unique_models_with_optional_authentication() {
        let server = MockServer::start();
        let base = ApiBaseUrl::parse(&format!("{}/v1", server.base_url())).unwrap();
        let models = server.mock(|when, then| {
            when.method(GET)
                .path("/v1/models")
                .header("authorization", "Bearer test-key");
            then.status(200).json_body(json!({"data": [
                {"id": "qwen2.5:14b"}, {"id": "gemma3:27b"}, {"id": "qwen2.5:14b"}, {"id": " "}
            ]}));
        });
        assert_eq!(
            OpenRouterLlm::list_models(&base, " test-key ").unwrap(),
            ["gemma3:27b", "qwen2.5:14b"]
        );
        models.assert();
    }

    #[test]
    fn model_discovery_reports_http_invalid_response_and_connection_errors() {
        let server = MockServer::start();
        let url = |path| ApiBaseUrl::parse(&format!("{}{path}", server.base_url())).unwrap();
        let invalid = server.mock(|when, then| {
            when.method(GET)
                .path("/v1/models")
                .header_missing("authorization");
            then.status(200)
                .json_body(json!({"data": [{"name": "invalid"}]}));
        });
        assert!(
            OpenRouterLlm::list_models(&url("/v1"), "")
                .unwrap_err()
                .to_string()
                .contains("invalid model list")
        );
        invalid.assert();
        assert!(
            OpenRouterLlm::list_models(&url("/missing"), "")
                .unwrap_err()
                .to_string()
                .contains("HTTP 404")
        );
        let unreachable = ApiBaseUrl::parse("http://127.0.0.1:0/v1").unwrap();
        assert!(
            OpenRouterLlm::list_models(&unreachable, "")
                .unwrap_err()
                .to_string()
                .contains("Could not reach the notes server")
        );
    }

    #[test]
    fn a_cancelled_completion_does_not_send_a_request() {
        let server = MockServer::start();
        let request = server.mock(|when, then| {
            when.method(POST).path("/chat/completions");
            then.status(200)
                .json_body(json!({"choices": [{"message": {"content": "late"}}]}));
        });
        let llm = OpenRouterLlm::new(NOTES_MODEL, "test-key")
            .unwrap()
            .with_base_url(&server.base_url());
        let cancel = CancelToken::default();
        cancel.cancel();
        assert!(matches!(
            llm.complete_cancel("SYS", "USER", &cancel),
            Err(crate::Error::Cancelled)
        ));
        request.assert_calls(0);
    }

    #[test]
    fn a_timed_out_request_is_reported_without_a_second_attempt() {
        let server = MockServer::start();
        let m = server.mock(|when, then| {
            when.method(POST).path("/chat/completions");
            then.status(200)
                .delay(Duration::from_secs(3))
                .json_body(json!({"choices": [{"message": {"content": "late"}}]}));
        });
        let llm = OpenRouterLlm::new(NOTES_MODEL, "test-key")
            .unwrap()
            .with_base_url(&server.base_url())
            .with_backoff(Duration::ZERO)
            .with_timeout(Duration::from_millis(200));
        let err = llm.complete("SYS", "USER").unwrap_err();
        assert!(err.to_string().contains("timed out"), "{err}");
        m.assert_calls(1);
    }

    #[test]
    fn reasoning_is_requested_only_when_switched_on() {
        assert!(
            chat_body(NOTES_MODEL, "S", "U", false)
                .get("reasoning")
                .is_none()
        );
        assert_eq!(
            chat_body(NOTES_MODEL, "S", "U", true)["reasoning"],
            json!({"enabled": true})
        );
    }

    #[test]
    fn openai_luna_uses_reasoning_effort_without_temperature() {
        let with_reasoning = openai_chat_body(OPENAI_NOTES_MODEL, "S", "U", true);
        assert_eq!(with_reasoning["model"], "gpt-6-luna");
        assert_eq!(with_reasoning["reasoning_effort"], "low");
        assert!(with_reasoning.get("temperature").is_none());
        assert!(with_reasoning.get("reasoning").is_none());

        let without_reasoning = openai_chat_body(OPENAI_NOTES_MODEL, "S", "U", false);
        assert_eq!(without_reasoning["reasoning_effort"], "none");
        assert_eq!(without_reasoning["temperature"], 0.2);

        let server = MockServer::start();
        let m = server.mock(|when, then| {
            when.method(POST)
                .path("/chat/completions")
                .header("authorization", "Bearer sk-test")
                .json_body_includes(r#"{"model":"gpt-6-luna","reasoning_effort":"low"}"#)
                .body_excludes("temperature");
            then.status(200).json_body(json!({
                "choices": [{"message": {"role": "assistant", "content": "{\"summary\": \"ok\"}"}}]
            }));
        });
        let llm = OpenRouterLlm::for_endpoint(OPENAI_NOTES_MODEL, &ApiBaseUrl::openai(), "sk-test")
            .unwrap()
            .with_reasoning(true)
            .with_base_url(&server.base_url())
            .with_backoff(Duration::ZERO);
        assert_eq!(llm.complete("S", "U").unwrap(), "{\"summary\": \"ok\"}");
        assert_eq!(llm.name(), "openai:gpt-6-luna");
        m.assert();
    }

    #[test]
    fn complete_stream_falls_back_to_non_streaming_when_endpoint_rejects_stream() {
        let server = MockServer::start();
        let rejected = server.mock(|when, then| {
            when.method(POST)
                .path("/v1/chat/completions")
                .body_includes("\"stream\":true");
            then.status(400)
                .json_body(json!({"error": {"message": "streaming not supported"}}));
        });
        let fallback = server.mock(|when, then| {
            when.method(POST)
                .path("/v1/chat/completions")
                .body_excludes("\"stream\":true");
            then.status(200)
                .json_body(json!({"choices": [{"message": {"content": "{\"answer\":\"ok\",\"source_ids\":[]}"}}]}));
        });
        let base = ApiBaseUrl::parse(&format!("{}/v1", server.base_url())).unwrap();
        let llm = OpenRouterLlm::for_endpoint("local-model", &base, "")
            .unwrap()
            .with_backoff(Duration::ZERO);
        let mut chunks = Vec::new();
        let text = llm
            .complete_stream("SYS", "USER", &CancelToken::default(), &mut |chunk| {
                chunks.push(chunk.to_owned())
            })
            .unwrap();
        assert_eq!(text, r#"{"answer":"ok","source_ids":[]}"#);
        assert!(chunks.is_empty());
        rejected.assert_calls(1);
        fallback.assert_calls(1);
    }

    #[test]
    fn openai_streaming_requests_include_usage_in_stream_options() {
        let server = MockServer::start();
        let req = server.mock(|when, then| {
            when.method(POST)
                .path("/chat/completions")
                .json_body_includes(r#"{"stream":true,"stream_options":{"include_usage":true}}"#);
            then.status(200)
                .header("content-type", "text/event-stream")
                .body(concat!(
                    "data: {\"choices\":[{\"delta\":{\"content\":\"ok\"}}]}\n\n",
                    "data: {\"choices\":[],\"usage\":{\"prompt_tokens\":12,\"completion_tokens\":4}}\n\n",
                    "data: [DONE]\n\n"
                ));
        });
        let llm = OpenRouterLlm::for_endpoint(OPENAI_NOTES_MODEL, &ApiBaseUrl::openai(), "sk-test")
            .unwrap()
            .with_base_url(&server.base_url())
            .with_backoff(Duration::ZERO);
        let mut chunks = Vec::new();
        let text = llm
            .complete_stream("SYS", "USER", &CancelToken::default(), &mut |c| {
                chunks.push(c.to_owned())
            })
            .unwrap();
        assert_eq!(text, "ok");
        assert_eq!(chunks, ["ok"]);
        assert_eq!(llm.tokens(), (12, 4));
        req.assert_calls(1);
    }
}
