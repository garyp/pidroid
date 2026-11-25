//! Binding presets for the pi-ai `KnownApi` names (OD-25): which header carries a provider's
//! key, and the text before it.

use crate::egress::SecretBinding;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApiPreset {
    /// `anthropic-messages`: `x-api-key: <key>`.
    AnthropicMessages,
    /// `openai-completions`: `authorization: Bearer <key>`.
    OpenAiCompletions,
    /// `google-generative-ai`: `x-goog-api-key: <key>`.
    GoogleGenerativeAi,
}

impl ApiPreset {
    /// The preset for a pi-ai API name, or `None` for an API without one.
    pub fn from_api(api: &str) -> Option<Self> {
        match api {
            "anthropic-messages" => Some(Self::AnthropicMessages),
            "openai-completions" => Some(Self::OpenAiCompletions),
            "google-generative-ai" => Some(Self::GoogleGenerativeAi),
            _ => None,
        }
    }

    /// A binding of secret `name` to `origins` through this preset's header and prefix.
    pub fn binding(
        &self,
        name: &str,
        origins: Vec<String>,
        provider: Option<String>,
    ) -> SecretBinding {
        let (header, prefix) = match self {
            Self::AnthropicMessages => ("x-api-key", ""),
            Self::OpenAiCompletions => ("authorization", "Bearer "),
            Self::GoogleGenerativeAi => ("x-goog-api-key", ""),
        };
        SecretBinding {
            name: name.into(),
            origins,
            header: header.into(),
            prefix: prefix.into(),
            provider,
        }
    }
}
