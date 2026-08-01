//! The LiteRT-LM engine: a thin forwarder to the Kotlin plugin.
//!
//! Everything here was previously inlined in `mobile.rs`; moving it behind
//! `LocalLlmEngine` changed no wire shape and no Kotlin code. The Kotlin
//! plugin class (`LocalLlmPlugin`) is what actually owns the LiteRT-LM engine;
//! every method is a `run_mobile_plugin` forward using the same camelCase
//! command names the guest-js bindings invoke, so the wire shape stays one
//! name in two places instead of three.

use serde::Serialize;
use tauri::{ipc::Channel, plugin::PluginHandle, Runtime as TauriRuntime};

use crate::engine::LocalLlmEngine;
use crate::models::{
    LlmEvent, LlmMessage, LlmToolDecl, LoadModelRequest, LoadModelResponse, LocalLlmRequest,
    Runtime, StatusResponse,
};
use crate::Result;

pub struct LiteRtLmEngine<R: TauriRuntime> {
    handle: PluginHandle<R>,
    /// Cached from the last successful `load` so `supports_speculative_decoding`
    /// can answer without a round trip. Cleared at the START of both `load` and
    /// `unload` — see those methods for why invalidating first, not last, is
    /// what keeps a rejected call from leaving a stale answer behind.
    supports_speculative_decoding: Option<bool>,
}

impl<R: TauriRuntime> LiteRtLmEngine<R> {
    pub fn new(handle: PluginHandle<R>) -> Self {
        Self { handle, supports_speculative_decoding: None }
    }
}

/// Borrowed mirrors of the request types. The request structs themselves are
/// `Deserialize`-only — they model the shape the guest-js command args
/// deserialize *from*, not something this crate re-serializes — and borrowing
/// keeps the multi-message `generate` payload from being deep-cloned on every
/// turn. Note that `runtime`/`contextSize` are deliberately NOT forwarded:
/// the runtime selector is consumed by the Rust dispatch, and `contextSize` is
/// a llama.cpp-only knob (a LiteRT-LM artifact bakes its cache_length in at
/// conversion time).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct LoadModelArgs<'a> {
    model_path: &'a str,
    backend: &'a str,
    cache_dir: Option<&'a str>,
    speculative_decoding: Option<&'a str>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct GenerateArgs<'a> {
    request_id: &'a str,
    messages: &'a [LlmMessage],
    system_prompt: Option<&'a str>,
    tools: Option<&'a [LlmToolDecl]>,
    max_tokens: Option<u32>,
    temperature: Option<f64>,
    enable_thinking: Option<bool>,
    constrained_decoding: Option<&'a str>,
    on_event: Channel<LlmEvent>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CancelGenerationArgs<'a> {
    request_id: &'a str,
}

impl<R: TauriRuntime> LocalLlmEngine for LiteRtLmEngine<R> {
    fn load(&mut self, req: &LoadModelRequest) -> Result<LoadModelResponse> {
        // Invalidated BEFORE the call, not after it: Kotlin documents that a
        // rejected `loadModel` leaves NO model loaded (`LiteRtLmEngineHost.load`
        // unloads the previous engine before its first attempt), so a failure
        // here must not leave the *previous* model's answer cached against a
        // model that is no longer loaded.
        self.supports_speculative_decoding = None;
        let response: LoadModelResponse = self.handle.run_mobile_plugin(
            "loadModel",
            LoadModelArgs {
                model_path: &req.model_path,
                backend: &req.backend,
                cache_dir: req.cache_dir.as_deref(),
                speculative_decoding: req.speculative_decoding.as_deref(),
            },
        )?;
        self.supports_speculative_decoding = response.supports_speculative_decoding;
        Ok(response)
    }

    fn generate(&self, req: &LocalLlmRequest, on_event: Channel<LlmEvent>) -> Result<()> {
        self.handle
            .run_mobile_plugin(
                "generate",
                GenerateArgs {
                    request_id: &req.request_id,
                    messages: &req.messages,
                    system_prompt: req.system_prompt.as_deref(),
                    tools: req.tools.as_deref(),
                    max_tokens: req.max_tokens,
                    temperature: req.temperature,
                    enable_thinking: req.enable_thinking,
                    constrained_decoding: req.constrained_decoding.as_deref(),
                    on_event,
                },
            )
            .map_err(Into::into)
    }

    fn cancel_generation(&self, request_id: &str) -> Result<()> {
        self.handle
            .run_mobile_plugin("cancelGeneration", CancelGenerationArgs { request_id })
            .map_err(Into::into)
    }

    fn unload(&mut self) -> Result<()> {
        // Same reasoning as `load`: invalidate first, so a rejected unload
        // (Kotlin's `unloadModel` can reject, e.g. "plugin has been destroyed")
        // cannot leave a stale answer behind either.
        self.supports_speculative_decoding = None;
        // Turbofished because the discarded result would otherwise land on the
        // never-type fallback, which is a hard error from edition 2024 on.
        self.handle.run_mobile_plugin::<()>("unloadModel", ())?;
        Ok(())
    }

    fn status(&self) -> Result<StatusResponse> {
        self.handle.run_mobile_plugin("status", ()).map_err(Into::into)
    }

    fn runtime(&self) -> Runtime {
        Runtime::LitertLm
    }

    fn supports_speculative_decoding(&self) -> Option<bool> {
        self.supports_speculative_decoding
    }
}
