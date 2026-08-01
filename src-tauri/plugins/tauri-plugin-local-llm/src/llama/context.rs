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

/// Recurrent-state rollback snapshots per sequence, for KV-prefix reuse on the
/// hybrid-recurrent architectures (Qwen3.5 / Qwen3.5-MoE — two of the five
/// catalog models). Trap T5-C.
///
/// # What Task 6 measured: this knob is currently inert
///
/// Read this before reasoning about the number. Two independent findings, both
/// from real runs against `Qwen3.5-0.8B-Q4_K_M` (see the task-6 report):
///
/// 1. **No rollback is ever requested.** `generate.rs`'s
///    `append_only_prefix_len` answers with only `0` or the whole cache, so
///    `reuse_kv_prefix` only ever asks `llama_memory_seq_rm` to remove an empty
///    range or to clear everything. Neither is a rollback. Whatever this
///    constant is set to, nothing exercises it under the current reuse
///    strategy.
/// 2. **Even a strategy that did request one could not use an affordable
///    value.** Qwen3.5's template appends `<think>\n\n</think>\n\n` to the
///    *generation prompt* and omits it when re-rendering that same turn as
///    history, so a second turn diverges from the cache by that block (~5
///    tokens) plus every token the model generated. Measured directly: a
///    2-token rollback returns true and a 3-token one returns false, exactly as
///    the ring size predicts. Covering a 64-token turn would need
///    `n_rs_seq = 64`.
///
/// # What it costs, if it is non-zero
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
/// The 0.8B figure was confirmed on this branch: `CPU RS buffer size = 57.80
/// MiB`, i.e. 3 x 19.27 MiB. Upstream's only in-tree user sizes it just as
/// tightly: `common_params_speculative::need_n_rs_seq()` returns `draft.n_max`
/// (common.h:364).
///
/// Non-recurrent architectures (SmolLM2, the Gemma 4 entries) pay nothing:
/// llama.cpp clamps `n_rs_seq` to 0 for them (llama-context.cpp:55, gated on
/// `llm_arch_supports_rs_rollback` — `qwen35`/`qwen35moe` only) and allocates no
/// RS buffer. Verified: a SmolLM2 load logs no `RS buffer size` line.
///
/// # Why it is still 2
///
/// Because **whether it should be 0 is an open decision, not this file's to
/// take.** On today's evidence 2 buys nothing and costs 57.8 MiB on the 0.8B and
/// ~151 MiB on the 9B, so 0 is the obvious saving; the counter-argument is that
/// a future longest-common-prefix reuse would want a non-zero value for the
/// small-divergence cases that do exist (a re-serialised tool call, a template
/// whose history render matches its generation prompt). That is with the plan
/// owner. Nothing in `generate.rs` depends on the value either way — it reads it
/// only to log it, and `reuse_kv_prefix` is correct at any setting.
///
/// One effect worth knowing if the value changes: any non-zero `n_rs_seq`
/// switches `init_batch` from `split_equal` to `split_seq`
/// (`[TAG_RECURRENT_ROLLBACK_SPLITS]`). With our single sequence the two agree,
/// so it costs nothing here — but it would matter if we ever batch.
///
/// The knob is marked `[EXPERIMENTAL]` upstream. Trap T5-C.
pub const N_RS_SEQ: u32 = 2;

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
