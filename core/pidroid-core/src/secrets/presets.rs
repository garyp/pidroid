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

/// The secret that holds the user's GitHub token: the `git` tool (to github.com) and the `github` tool (to the API)
/// send the placeholder `pidroid-secret:github-token` and egress swaps in the token.
pub const GITHUB_SECRET: &str = "github-token";
/// The GitHub REST API origin: the token is sent as `Bearer` here.
pub const GITHUB_ORIGIN: &str = "https://api.github.com";
/// The origin of git's smart-HTTP traffic: the token is sent as `Basic` here.
pub const GITHUB_GIT_ORIGIN: &str = "https://github.com";

/// The binding of the GitHub token, to [`GITHUB_ORIGIN`] and [`GITHUB_GIT_ORIGIN`] and nowhere else. It has two
/// `authorization` slots: `Bearer <token>` for the API, and `Basic base64(x-access-token:<token>)` for git over
/// `github.com` (egress builds the Basic value; see the egress secrets module doc).
pub fn github_binding() -> SecretBinding {
    SecretBinding {
        name: GITHUB_SECRET.into(),
        origins: vec![GITHUB_ORIGIN.into(), GITHUB_GIT_ORIGIN.into()],
        auths: vec![
            AuthSlot {
                header: "authorization".into(),
                prefix: "Bearer ".into(),
            },
            AuthSlot {
                header: "authorization".into(),
                prefix: "Basic ".into(),
            },
        ],
        method: "api_key".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn github_binding_is_bearer_for_the_api_and_basic_for_git() {
        let b = github_binding();
        assert_eq!(b.name, "github-token");
        assert_eq!(b.placeholder(), "pidroid-secret:github-token");
        assert_eq!(
            b.origins,
            vec![
                "https://api.github.com".to_string(),
                "https://github.com".to_string()
            ]
        );
        assert_eq!(b.auths.len(), 2);
        assert_eq!(b.auths[0].header, "authorization");
        assert_eq!(b.auths[0].prefix, "Bearer ");
        assert_eq!(b.auths[1].header, "authorization");
        assert_eq!(b.auths[1].prefix, "Basic ");
    }
}
