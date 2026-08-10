use serde::{Deserialize, Serialize};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoadModelRequest {
    pub model_path: String,
    pub backend: String, // "auto" | "npu" | "gpu" | "cpu"
    pub cache_dir: Option<String>,
    /// "auto" | "on" | "off". Missing means "auto" (model default — the
    /// `ExperimentalFlags.enableSpeculativeDecoding` flag stays null, which is
    /// unchanged behaviour from before this field existed). "on" sets the
    /// flag true, which upstream can throw on at `Engine.initialize()` if the
    /// model file lacks an MTP head — that surfaces as a normal `loadModel`
    /// rejection. "off" sets it false. See `LlmEngineHost.load`'s KDoc.
    pub speculative_decoding: Option<String>,
    /// Which on-device engine runs this artifact: "litert-lm" | "llama-cpp".
    /// Authored per catalog entry (see src/local-llm/catalog.ts) — never
    /// sniffed and never a global preference, because it decides the artifact
    /// filename and therefore has to be known before the download exists.
    pub runtime: String,
    /// Requested KV-cache size in tokens. Meaningful only for "llama-cpp",
    /// where n_ctx is a load parameter; a LiteRT-LM artifact bakes its
    /// cache_length in at conversion time and ignores this.
    pub context_size: Option<u32>,
}

/// The engine selector carried by `LoadModelRequest.runtime`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Runtime {
    LitertLm,
    LlamaCpp,
}

impl Runtime {
    pub fn parse(value: &str) -> Result<Self, String> {
        match value {
            "litert-lm" => Ok(Self::LitertLm),
            "llama-cpp" => Ok(Self::LlamaCpp),
            other => Err(format!(
                "unknown runtime {other:?} (expected \"litert-lm\" or \"llama-cpp\")"
            )),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::LitertLm => "litert-lm",
            Self::LlamaCpp => "llama-cpp",
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoadModelResponse {
    pub active_backend: String, // "npu" | "gpu" | "cpu"
    /// Whether the loaded model file carries an MTP (multi-token prediction)
    /// head, per LiteRT-LM's `Capabilities.hasSpeculativeDecodingSupport()`.
    /// Absent (never a bare `null`) when the introspection itself failed —
    /// purely informational, never gates `loadModel` succeeding.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub supports_speculative_decoding: Option<bool>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct LlmToolDecl {
    pub name: String,
    pub description: String,
    pub parameters_json_schema: String,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct LlmMessage {
    pub role: String, // "user" | "assistant" | "toolResult"
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub args_json: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result_json: Option<String>,
}

/// Grouped view of a `generate` call's request-shaped fields. The `generate`
/// tauri command itself takes these as individual flattened arguments (see
/// `lib.rs`) — mirroring how `start_download` in the file-downloader template
/// builds `StartDownloadRequest` internally rather than deserializing it
/// directly off the wire — so this type exists for internal grouping and for
/// `mobile.rs`'s `run_mobile_plugin` forward, not as a command parameter.
///
/// `Clone` because `LlamaCppEngine::generate` has to hand an owned copy to the
/// decode thread: the trait method takes `&LocalLlmRequest` (the Kotlin
/// forwarder needs nothing more) and the decode outlives the call by design.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalLlmRequest {
    pub request_id: String,
    pub messages: Vec<LlmMessage>,
    pub system_prompt: Option<String>,
    pub tools: Option<Vec<LlmToolDecl>>,
    pub max_tokens: Option<u32>,
    pub temperature: Option<f64>,
    /// Sets the `enable_thinking` prompt-template variable via LiteRT-LM's
    /// `extraContext`. `None` leaves the model's own template default alone
    /// (Qwen3's is `default(true)`, i.e. thinking on).
    pub enable_thinking: Option<bool>,
    /// "auto" (default when absent) | "on" | "off" — drives LiteRT-LM's
    /// `enableConversationConstrainedDecoding`. See the guest-js docs.
    pub constrained_decoding: Option<String>,
}

/// Streamed while `generate` runs. Tagged on `type` with snake_case variant
/// names so the wire shape matches the TS discriminated union verbatim:
/// `{"type":"text_delta","text":"..."}`, `{"type":"done"}`, etc.
#[derive(Debug, Serialize, Deserialize, Clone)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum LlmEvent {
    TextDelta {
        text: String,
    },
    /// A run of the model's thinking (reasoning) content, on a channel separate
    /// from the answer.
    ///
    /// Both runtimes can produce it, by different routes. LiteRT-LM: only
    /// jinja-preserving artifacts route reasoning into a separate "thought"
    /// channel; artifacts that inline `<think>…</think>` as answer text emit it
    /// as `TextDelta` instead and the split happens in
    /// `response-text-scanner.ts`. llama.cpp: `common_chat_parse` separates
    /// `reasoning_content` from `content` using the template's own grammar, so
    /// the split is always structural and never needs guessing — see
    /// `llama/generate.rs`. See also the guest-js `LlmEvent` and
    /// docs/architecture/local-llm.md.
    ThinkingDelta {
        text: String,
    },
    ToolCall {
        id: String,
        name: String,
        #[serde(rename = "argsJson")]
        args_json: String,
    },
    Usage {
        #[serde(rename = "promptTokens")]
        prompt_tokens: u32,
        #[serde(rename = "completionTokens")]
        completion_tokens: u32,
    },
    Done,
    Error {
        message: String,
    },
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatusResponse {
    pub loaded: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_backend: Option<String>,
    /// See `LoadModelResponse::supports_speculative_decoding`. Absent when no
    /// model is loaded, or when the introspection failed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub supports_speculative_decoding: Option<bool>,
    /// Which engine currently holds the loaded model, if any. Absent when
    /// nothing is loaded.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub runtime: Option<String>,
}

/// Device SoC identifiers used for per-SoC model selection. Fields are
/// serialized as explicit `null` (no `skip_serializing_if`) rather than
/// omitted, matching the guest-js `string | null` (not optional) typing —
/// unlike `StatusResponse`'s optional fields, callers always get all four
/// keys back, whether from the real Android implementation or the desktop
/// stub.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceSocResponse {
    pub soc_manufacturer: Option<String>,
    pub soc_model: Option<String>,
    pub hardware: Option<String>,
    pub board: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::Runtime;

    #[test]
    fn parses_known_runtimes_and_rejects_others() {
        assert_eq!(Runtime::parse("litert-lm"), Ok(Runtime::LitertLm));
        assert_eq!(Runtime::parse("llama-cpp"), Ok(Runtime::LlamaCpp));
        assert!(Runtime::parse("gguf").is_err());
        assert!(Runtime::parse("").is_err());
    }

    #[test]
    fn as_str_round_trips_through_parse() {
        for r in [Runtime::LitertLm, Runtime::LlamaCpp] {
            assert_eq!(Runtime::parse(r.as_str()), Ok(r));
        }
    }
}
