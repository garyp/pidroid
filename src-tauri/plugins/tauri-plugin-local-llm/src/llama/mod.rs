//! Rust-native llama.cpp bindings: the backend singleton, the error type, and
//! the model/context handles the engine drives.
//!
//! Everything here is platform-independent — llama.cpp is the same library on
//! Android and desktop — which is why `llama_cpp_engine.rs` is compiled for
//! both, unlike `litertlm_engine.rs`.
//!
//! Version and shim rationale:
//! `docs/superpowers/decisions/2026-08-01-llama-cpp-version-choice.md`.

mod chat_shim;
mod context;
mod model;

pub use context::*;
pub use model::*;

use llama_cpp_2::llama_backend::LlamaBackend;
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

/// `allow(dead_code)`: `Cancelled`, `Panicked`, `Unsupported` and
/// `PromptTooLong` are the decode loop's vocabulary and are constructed by
/// Task 6, not by the load path this task landed. They are declared now because
/// they are part of the interface Task 5 was specified to produce — delete the
/// allow once the decode loop exists, not the variants.
#[allow(dead_code)]
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Generation cancelled")]
    Cancelled,
    #[error("Generation panicked")]
    Panicked,
    #[error("{0}")]
    InvalidInput(String),
    #[error("{what} not found at {path}")]
    NotFound { what: &'static str, path: String },
    #[error("{0}")]
    Unsupported(&'static str),
    #[error("Prompt length {tokens} exceeds context size {context_size}")]
    PromptTooLong { tokens: usize, context_size: u32 },
    #[error("{op}: {message}")]
    Llama { op: &'static str, message: String },
}

pub type Result<T> = std::result::Result<T, Error>;

/// Process-global, initialised once. llama.cpp's backend is not per-model.
static BACKEND: OnceLock<std::result::Result<LlamaBackend, String>> = OnceLock::new();

/// Poisoning is not a correctness signal here — a panic during generation is
/// already handled by catch_unwind, which invalidates the token cache. Taking
/// the inner guard keeps one panicked turn from bricking the engine.
pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(crate) fn backend() -> Result<&'static LlamaBackend> {
    match BACKEND.get_or_init(|| LlamaBackend::init().map_err(|e| e.to_string())) {
        Ok(b) => Ok(b),
        Err(message) => {
            Err(Error::Llama { op: "Failed to initialize backend", message: message.clone() })
        }
    }
}

pub(crate) use chat_shim::verify_linkage as verify_chat_shim_linkage;
