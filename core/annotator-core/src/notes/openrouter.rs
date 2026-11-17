//! Notes through OpenRouter's chat completions, open-weight models only.

use std::time::Duration;

use serde_json::{Value, json};

use super::LlmEngine;
use crate::openrouter::Client;
use crate::pipeline::CancelToken;
use crate::{Error, Result};

/// Open-weight chat models allowed for notes (checked 2026-10-03): the two with the highest
/// Artificial Analysis Intelligence Index of the compared four (spec §8). Changing this list is a
/// code change.
pub const NOTES_MODELS: &[&str] = &["deepseek/deepseek-v3.2", "google/gemma-4-31b-it"];
pub const NOTES_MODEL: &str = "deepseek/deepseek-v3.2";
/// Reasoning finds more action items (24/26 vs 21/26 on the synthetic transcripts, notes spec §8)
/// for about 40% more cost.
pub const NOTES_REASONING: bool = true;
/// One call writes a whole meeting's notes, which takes far longer than a speech clip; with
/// reasoning a short meeting already took 161 s once.
const TIMEOUT: Duration = Duration::from_secs(300);

pub struct OpenRouterLlm {
    client: Client,
    model: String,
    reasoning: bool,
}

impl OpenRouterLlm {
    pub fn new(model: &str, api_key: &str) -> Result<Self> {
        if !NOTES_MODELS.contains(&model) {
            return Err(Error::OpenRouter(format!(
                "model '{model}' is not on the open-weight notes allowlist: {}",
                NOTES_MODELS.join(", ")
            )));
        }
        Ok(Self {
            // Each attempt is billed, and one that timed out may still finish on the provider.
            client: Client::new(api_key, TIMEOUT)?.without_timeout_retries(),
            model: model.into(),
            reasoning: false,
        })
    }

    /// Overrides the API base URL; only meant for pointing tests at a mock server.
    pub fn with_base_url(mut self, url: &str) -> Self {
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

impl LlmEngine for OpenRouterLlm {
    fn complete(&self, system: &str, user: &str) -> Result<String> {
        self.client.call(
            "chat/completions",
            "/choices/0/message/content",
            &chat_body(&self.model, system, user, self.reasoning),
            &CancelToken::default(),
        )
    }

    fn name(&self) -> String {
        format!("openrouter:{}", self.model)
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
}
