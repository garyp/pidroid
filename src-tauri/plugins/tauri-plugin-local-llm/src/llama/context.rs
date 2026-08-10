use llama_cpp_2::context::params::LlamaContextParams;
use llama_cpp_2::context::LlamaContext;
use llama_cpp_2::model::LlamaModel;
use llama_cpp_2::token::LlamaToken;
use self_cell::self_cell;
use std::num::NonZeroU32;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use super::model::ModelRef;
use super::{backend, lock, Error};

/// Depth, in tokens, of the recurrent-state rollback ring — how far back
/// `llama_memory_seq_rm` can rewind the recurrent half of a hybrid model.
///
/// **Zero, deliberately.** Read the whole comment before changing it: the
/// number is not a tuning knob you can raise "to be safe", and it is not the
/// prefix-reuse setting its position in this file suggests.
///
/// # What it is actually for: MTP, not prefix reuse
///
/// An attention KV cache can be truncated at any position for free — the rows
/// past the cut are simply dropped. A recurrent (Gated-Delta-Net) state cannot:
/// it is one evolving value, and rewinding it means having kept a snapshot.
/// `n_rs_seq` is how many such snapshots llama.cpp keeps per sequence, so it
/// bounds the rollback distance.
///
/// Upstream has exactly one in-tree user, and it is **speculative decoding**:
/// `common_params_speculative::need_n_rs_seq()` (`common/common.h:364`) returns
/// `draft.n_max` when the speculative type is `COMMON_SPECULATIVE_TYPE_DRAFT_MTP`
/// and `0` for every other type. That is the mechanism's purpose — MTP drafts N
/// tokens, the target model verifies them, and the rejected tail has to be
/// rolled back. Free on attention, snapshot-backed on hybrid-recurrent.
///
/// The catalog's `qwen35` / `qwen35moe` entries are the only architectures
/// llama.cpp lets this apply to at all (`llama-context.cpp:55` clamps it to 0
/// unless `llm_arch_supports_rs_rollback(arch)`, `llama-arch.cpp:895`). Every
/// other entry pays nothing regardless — a SmolLM2 load logs no
/// `RS buffer size` line at any setting.
///
/// # Why zero today
///
/// Three reasons, in order of how permanent they are:
///
/// 1. **This runtime cannot do MTP.** v1 scope excludes speculative decoding,
///    and `LlamaCppEngine::load` ignores `LoadModelRequest.speculative_decoding`
///    accordingly. Nothing can request a rollback for the reason the mechanism
///    exists.
/// 2. **Prefix reuse never requests one either.** `generate.rs`'s
///    `append_only_prefix_len` answers with only `0` or the whole cache, so
///    `reuse_kv_prefix` only ever asks `llama_memory_seq_rm` to remove an empty
///    range or to clear everything. Neither is a rollback. Measured on
///    `Qwen3.5-0.8B-Q4_K_M`: `keep=0` on every second turn, with `n_rs_seq=2`
///    genuinely unclamped at the time.
/// 3. **Even if it did, no affordable value would cover it.** Qwen3.5's
///    template appends `<think>\n\n</think>\n\n` to the *generation prompt* and
///    omits it when re-rendering that same turn as history, so a second turn
///    diverges by that block (~5 tokens) plus every token the model generated.
///    Covering a 64-token turn needs `n_rs_seq ≈ 69`, which is ~1.2 GB on the
///    0.8B by the table below.
///
/// The previous value, 2, was wrong for both purposes at once: unreachable for
/// reuse, and smaller than `draft.n_max`'s default of 3 for MTP.
///
/// # What a non-zero value costs
///
/// `llama_memory_recurrent` allocates its state tensors with
/// `n_rows = mem_size * (1 + n_rs_seq)` (llama-memory-recurrent.cpp:99): the
/// ENTIRE recurrent-state buffer is multiplied by `1 + n_rs_seq`, and for a
/// Gated-Delta-Net architecture that buffer is not small. Measured from
/// llama.cpp's own `RS buffer size` log:
///
/// | model              | per snapshot | at `n_rs_seq = 2` | at 32     |
/// |--------------------|--------------|-------------------|-----------|
/// | Qwen3.5-0.8B-Q4_K_M| 19.3 MiB     | 57.8 MiB          |  636 MiB  |
/// | Qwen3.5-9B-Q4_K_M  | 50.3 MiB     | 151 MiB           | 1658 MiB  |
///
/// Both halves of that were confirmed on this branch: at 2 the 0.8B logged
/// `CPU RS buffer size = 57.80 MiB` (3 x 19.27 MiB); at 0 it logs 19.27 MiB.
/// So this constant is ~38 MiB of phone RAM on the small entry and ~100 MiB on
/// the large one.
///
/// # When MTP lands: derive it, do not restore a constant
///
/// The moment this runtime supports speculative decoding, `n_rs_seq` must come
/// from the load request — the drafted-token count for that request — exactly as
/// `need_n_rs_seq()` derives it from `draft.n_max`. Hardcoding a number here
/// again would be wrong in both directions: too small silently disables MTP
/// rollback (`seq_rm` returns false and the caller reprocesses), too large
/// charges every Qwen3.5 load for a depth that request never uses. `Context::new`
/// is the place to plumb it through, alongside `context_size` and `n_threads`.
///
/// One behavioural effect to re-check if it ever becomes non-zero: any non-zero
/// `n_rs_seq` switches `init_batch` from `split_equal` to `split_seq`
/// (`[TAG_RECURRENT_ROLLBACK_SPLITS]`). With our single sequence the two agree,
/// so it costs nothing — but it would matter if we ever batch.
///
/// The knob is marked `[EXPERIMENTAL]` upstream. Trap T5-C, and the amendment
/// dated 2026-08-01 in
/// `docs/superpowers/decisions/2026-08-01-llama-cpp-version-choice.md`.
pub const N_RS_SEQ: u32 = 0;

pub struct ContextParams {
    pub context_size: Option<u32>,
    pub n_threads: Option<i32>,
}

self_cell!(
    struct ContextCell {
        owner: ModelRef,

        #[covariant]
        dependent: LlamaContext,
    }
);

struct ContextState {
    cell: ContextCell,
    cached_tokens: Vec<LlamaToken>,
}

pub struct Context {
    state: Mutex<ContextState>,
    /// How many prompt tokens the most recent turn reused from the KV cache.
    ///
    /// Diagnostics only — nothing branches on it. It exists because "did prefix
    /// reuse actually happen" is otherwise invisible from outside the decode
    /// loop, and that question is the whole justification for `N_RS_SEQ` above.
    last_kv_reuse: AtomicUsize,
}

/// `Arc` for the same reason as `ModelRef`: `generate` clones the handle into a
/// decode thread instead of holding the engine's lock for a whole decode.
pub type ContextRef = Arc<Context>;

// SAFETY: `LlamaContext` is not auto-Send/Sync. What makes this sound is the
// `Mutex` above and nothing else: every access to the raw context goes through
// `with_context_and_cache_mut`, which holds it.
//
// It is specifically NOT sound because "only one decode runs at a time" —
// that is not true. `LocalLlm::generate` takes only the dispatcher's RwLock
// READ guard, so two `generate` calls can be in flight at once and both decode
// threads will reach for this context; the second simply blocks on the mutex
// until the first turn finishes.
//
// Consequence worth knowing: a decode parked on that mutex is not yet in its
// token loop, so it is not polling its cancel flag. `release()`'s cancel-and-
// join therefore waits for the running turn to notice plus however long the
// queued one takes to notice afterwards. Bounded, but not one token.
unsafe impl Send for Context {}
unsafe impl Sync for Context {}

impl Context {
    pub fn new(model: &ModelRef, params: ContextParams) -> Result<ContextRef, Error> {
        let mut cp = LlamaContextParams::default().with_n_rs_seq(N_RS_SEQ);
        if let Some(size) = params.context_size {
            let size = NonZeroU32::new(size)
                .ok_or_else(|| Error::InvalidInput("context_size must be > 0".into()))?;
            cp = cp.with_n_ctx(Some(size));
        }
        if let Some(t) = params.n_threads {
            if t <= 0 {
                return Err(Error::InvalidInput("n_threads must be > 0".into()));
            }
            cp = cp.with_n_threads(t).with_n_threads_batch(t);
        }
        let cell = ContextCell::try_new(Arc::clone(model), |m| {
            m.model().new_context(backend()?, cp).map_err(|e| Error::Llama {
                op: "Failed to create context",
                message: e.to_string(),
            })
        })?;
        Ok(Arc::new(Context {
            state: Mutex::new(ContextState { cell, cached_tokens: Vec::new() }),
            last_kv_reuse: AtomicUsize::new(0),
        }))
    }

    /// The single access point to the raw context, so the token cache can never
    /// drift from the KV cache it describes: both are handed to the closure
    /// together, under one lock.
    pub(crate) fn with_context_and_cache_mut<R>(
        &self,
        f: impl for<'a, 'b> FnOnce(&'b mut LlamaContext<'a>, &'b mut Vec<LlamaToken>) -> R,
    ) -> R {
        let mut state = lock(&self.state);
        let ContextState { cell, cached_tokens } = &mut *state;
        cell.with_dependent_mut(|_owner, ctx| f(ctx, cached_tokens))
    }

    /// Called after a panic or a cancelled decode, where the KV cache and the
    /// token cache may disagree.
    pub(crate) fn invalidate_cache(&self) {
        lock(&self.state).cached_tokens.clear();
    }

    pub(crate) fn record_kv_reuse(&self, tokens: usize) {
        self.last_kv_reuse.store(tokens, Ordering::Relaxed);
    }

    /// How many prompt tokens the most recent turn reused. See the field.
    pub(crate) fn last_kv_reuse(&self) -> usize {
        self.last_kv_reuse.load(Ordering::Relaxed)
    }

    /// `N_RS_SEQ` as llama.cpp will actually have applied it for this model.
    pub(crate) fn effective_n_rs_seq(&self) -> u32 {
        self.state
            .lock()
            .map(|state| effective_n_rs_seq(state.cell.borrow_owner().model()))
            .unwrap_or(0)
    }
}

/// What `llama_n_rs_seq(ctx)` would report for a context built over `model`.
///
/// # Why this is derived rather than read back
///
/// `llama_n_rs_seq` needs the raw `llama_context *`, and `LlamaContext` keeps
/// its `NonNull<llama_context>` in a `pub(crate)` field with no accessor
/// (`llama-cpp-2-0.1.153/src/context.rs:27`). Unlike `LlamaModel` it is **not**
/// `#[repr(transparent)]` — it carries four more fields, and Rust's default
/// layout gives no guarantee about which one sits at offset 0 — so reading the
/// pointer back out would be genuine UB rather than a documented
/// reinterpretation, and there is no safe accessor to use instead.
///
/// So llama.cpp's clamp is mirrored instead: `llama-context.cpp:55` zeroes
/// `n_rs_seq` unless `llm_arch_supports_rs_rollback(model.arch)`, which
/// `llama-arch.cpp:895` defines as exactly `qwen35` and `qwen35moe`. The
/// authoritative read-back remains llama.cpp's own `llama_context: n_rs_seq = N`
/// line at LLAMA_LOG_INFO (`llama-context.cpp:243`), emitted on stderr when the
/// context is constructed; this function exists so the same number can sit in
/// one log line next to `keep`, which is what trap T5-C asks for.
///
/// If llama.cpp ever adds a third rollback-capable architecture, this list goes
/// stale in the *conservative* direction: it under-reports, and the reported
/// value is a diagnostic that nothing branches on.
pub(crate) fn effective_n_rs_seq(model: &LlamaModel) -> u32 {
    const ROLLBACK_ARCHES: &[&str] = &["qwen35", "qwen35moe"];
    match model.meta_val_str("general.architecture") {
        Ok(arch) if ROLLBACK_ARCHES.contains(&arch.as_str()) => N_RS_SEQ,
        _ => 0,
    }
}
