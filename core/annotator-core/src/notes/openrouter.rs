//! Notes through OpenRouter's chat completions, open-weight models only.

use std::time::Duration;

use serde_json::{Value, json};

use super::LlmEngine;
use crate::openrouter::Client;
use crate::{Error, Result};

/// Open-weight chat models allowed for notes (checked 2026-10-03). The comparison in spec §6
/// picks the default; changing this list is a code change.
pub const NOTES_MODELS: &[&str] = &[
    "qwen/qwen3-235b-a22b-2507",
    "deepseek/deepseek-v3.2",
    "google/gemma-4-31b-it",
    "openai/gpt-oss-120b",
];
pub const NOTES_MODEL: &str = "qwen/qwen3-235b-a22b-2507";
/// One call writes a whole meeting's notes, which takes far longer than a speech clip.
const TIMEOUT: Duration = Duration::from_secs(180);

pub struct OpenRouterLlm {
    client: Client,
    model: String,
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
            client: Client::new(api_key, TIMEOUT)?,
            model: model.into(),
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

    /// Prompt and completion tokens so far.
    pub fn tokens(&self) -> (u64, u64) {
        self.client.tokens()
    }
}

pub fn chat_body(model: &str, system: &str, user: &str) -> Value {
    json!({
        "model": model,
        "temperature": 0.2,
        "messages": [
            {"role": "system", "content": system},
            {"role": "user", "content": user}
        ]
    })
}

impl LlmEngine for OpenRouterLlm {
    fn complete(&self, system: &str, user: &str) -> Result<String> {
        self.client.call(
            "chat/completions",
            "/choices/0/message/content",
            &chat_body(&self.model, system, user),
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
                .json_body_includes(r#"{"model":"qwen/qwen3-235b-a22b-2507","temperature":0.2}"#)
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
        assert_eq!(llm.name(), "openrouter:qwen/qwen3-235b-a22b-2507");
        m.assert();
    }
}
