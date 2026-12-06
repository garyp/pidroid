//! Binding presets for the pi-ai `KnownApi` names (OD-25): which header carries a provider's
//! key, and the text before it. The only per-API code (spec Global Constraints).

use crate::egress::{AuthSlot, SecretBinding};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApiPreset {
    /// `anthropic-messages`: `x-api-key: <key>`.
    AnthropicMessages,
    /// `openai-completions`: `authorization: Bearer <key>`.
    OpenAiCompletions,
    /// `openai-responses`: `authorization: Bearer <key>`.
    OpenAiResponses,
    /// `mistral-conversations`: `authorization: Bearer <key>`.
    MistralConversations,
    /// `google-generative-ai`: `x-goog-api-key: <key>`.
    GoogleGenerativeAi,
}

impl ApiPreset {
    /// The preset for a pi-ai API name, or `None` for an API without one.
    pub fn from_api(api: &str) -> Option<Self> {
        match api {
            "anthropic-messages" => Some(Self::AnthropicMessages),
            "openai-completions" => Some(Self::OpenAiCompletions),
            "openai-responses" => Some(Self::OpenAiResponses),
            "mistral-conversations" => Some(Self::MistralConversations),
            "google-generative-ai" => Some(Self::GoogleGenerativeAi),
            _ => None,
        }
    }

    /// The header and prefix this API sends its key in.
    pub fn slot(&self) -> AuthSlot {
        let (header, prefix) = match self {
            Self::AnthropicMessages => ("x-api-key", ""),
            Self::OpenAiCompletions | Self::OpenAiResponses | Self::MistralConversations => {
                ("authorization", "Bearer ")
            }
            Self::GoogleGenerativeAi => ("x-goog-api-key", ""),
        };
        AuthSlot {
            header: header.into(),
            prefix: prefix.into(),
        }
    }

    /// A binding of the API key `name` to `origins` through this preset's one slot.
    pub fn binding(&self, name: &str, origins: Vec<String>) -> SecretBinding {
        SecretBinding {
            name: name.into(),
            origins,
            auths: vec![self.slot()],
            method: "api_key".into(),
        }
    }
}
