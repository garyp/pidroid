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
    /// `typesafe-system-one`: `authorization: Bearer <key>` (pi-ai `json-request.js` L48).
    TypesafeSystemOne,
    /// `openai-decisions`: `authorization: Bearer <key>` (pi-ai `json-request.js` L48).
    OpenAiDecisions,
    /// `openrouter-images`: `authorization: Bearer <key>` (pi-ai `json-request.js` L48).
    OpenRouterImages,
    /// `openrouter-chat-images`: `authorization: Bearer <key>` (pi-ai `json-request.js` L48).
    OpenRouterChatImages,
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
            "typesafe-system-one" => Some(Self::TypesafeSystemOne),
            "openai-decisions" => Some(Self::OpenAiDecisions),
            "openrouter-images" => Some(Self::OpenRouterImages),
            "openrouter-chat-images" => Some(Self::OpenRouterChatImages),
            _ => None,
        }
    }

    /// The header and prefix this API sends its key in.
    pub fn slot(&self) -> AuthSlot {
        let (header, prefix) = match self {
            Self::AnthropicMessages => ("x-api-key", ""),
            Self::OpenAiCompletions
            | Self::OpenAiResponses
            | Self::MistralConversations
            | Self::TypesafeSystemOne
            | Self::OpenAiDecisions
            | Self::OpenRouterImages
            | Self::OpenRouterChatImages => ("authorization", "Bearer "),
            Self::GoogleGenerativeAi => ("x-goog-api-key", ""),
        };
        AuthSlot {
            user: None,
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
