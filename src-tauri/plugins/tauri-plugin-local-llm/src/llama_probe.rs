//! SPIKE ONLY (2026-07-31 llama.cpp backend evaluation) — not for merge.
//!
//! Reference to `llama-cpp-2` broad enough that the linker cannot
//! garbage-collect llama.cpp/ggml out of the final `libpidroid_lib.so`.
//!
//! A one-call probe (`LlamaBackend::init()` only) is NOT enough: with
//! `--gc-sections` the linker keeps only the reachable subgraph, so the
//! measured size delta comes out ~15x too small. This walks a realistic
//! load → tokenize → decode → sample → detokenize path instead, which is what
//! a production backend would pull in.

use std::path::Path;

use llama_cpp_2::context::params::LlamaContextParams;
use llama_cpp_2::llama_backend::LlamaBackend;
use llama_cpp_2::llama_batch::LlamaBatch;
use llama_cpp_2::model::params::LlamaModelParams;
use llama_cpp_2::model::{AddBos, LlamaModel, Special};
use llama_cpp_2::sampling::LlamaSampler;

/// Runs a minimal inference round-trip and reports the outcome as a string.
///
/// Never called in normal operation — see `lib.rs`'s env-gated call site.
pub fn probe(model_path: &Path) -> String {
    let backend = match LlamaBackend::init() {
        Ok(backend) => backend,
        Err(err) => return format!("backend init failed: {err}"),
    };

    let model = match LlamaModel::load_from_file(&backend, model_path, &LlamaModelParams::default())
    {
        Ok(model) => model,
        Err(err) => return format!("model load failed: {err}"),
    };

    let mut ctx = match model.new_context(&backend, LlamaContextParams::default()) {
        Ok(ctx) => ctx,
        Err(err) => return format!("context creation failed: {err}"),
    };

    let tokens = match model.str_to_token("hello", AddBos::Always) {
        Ok(tokens) => tokens,
        Err(err) => return format!("tokenize failed: {err}"),
    };

    let mut batch = LlamaBatch::new(512, 1);
    for (i, token) in tokens.iter().enumerate() {
        let is_last = i == tokens.len() - 1;
        if let Err(err) = batch.add(*token, i as i32, &[0], is_last) {
            return format!("batch add failed: {err}");
        }
    }
    if let Err(err) = ctx.decode(&mut batch) {
        return format!("decode failed: {err}");
    }

    let mut sampler = LlamaSampler::chain_simple([LlamaSampler::temp(0.7), LlamaSampler::dist(42)]);
    let next = sampler.sample(&ctx, batch.n_tokens() - 1);
    sampler.accept(next);

    match model.token_to_str(next, Special::Tokenize) {
        Ok(text) => format!("n_ctx={} sampled={text:?}", ctx.n_ctx()),
        Err(err) => format!("detokenize failed: {err}"),
    }
}
