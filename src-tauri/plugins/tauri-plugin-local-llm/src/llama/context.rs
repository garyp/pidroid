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
/// # Why it must be set at all
///
/// Choosing llama.cpp 0.1.153 over 0.1.146 makes recurrent rollback *possible*,
/// not *enabled*. `n_rs_seq` defaults to 0, and 0 means no rollback — the same
/// observable behaviour as the version we rejected. Without this,
/// `llama_memory_seq_rm(mem, seq, keep, -1)` with `keep > 0` returns false for
/// every Qwen3.5 turn and Task 6's prefix reuse reprocesses the whole prompt.
///
/// # Why 2, and not "as high as possible"
///
/// `n` bounds the rollback **distance in tokens**, so the instinct is to size it
/// to the longest tail we could ever discard. The memory says otherwise, and the
/// memory wins.
///
/// `llama_memory_recurrent` allocates its state tensors with
/// `n_rows = mem_size * (1 + n_rs_seq)` (llama-memory-recurrent.cpp:99): the
/// ENTIRE recurrent-state buffer is multiplied by `1 + n_rs_seq`, and for a
/// Gated-Delta-Net architecture that buffer is not small. Measured on this
/// branch, host, `n_ctx = 4096`, from llama.cpp's own `RS buffer size` log:
///
/// | model              | per snapshot | at `n_rs_seq = 2` | at 32     |
/// |--------------------|--------------|-------------------|-----------|
/// | Qwen3.5-0.8B-Q4_K_M| 19.3 MiB     | 57.8 MiB          |  636 MiB  |
/// | Qwen3.5-9B-Q4_K_M  | 50.3 MiB     | 151 MiB           | 1658 MiB  |
///
/// So a "generous" 32 costs 1.6 GB of RAM on the 9B entry before a single token
/// is decoded, and 512 would be off the scale. Upstream's only in-tree user
/// sizes it just as tightly: `common_params_speculative::need_n_rs_seq()`
/// returns `draft.n_max` (common.h:364).
///
/// 2 buys the case the budget can actually afford: a tail of one or two tokens,
/// which is what a re-rendered assistant turn usually differs by (the template's
/// turn-closing tokens). A longer tail — a tool call re-serialised into
/// canonical form, say — degrades *gracefully*, not wrongly: `seq_rm` returns
/// false and Task 6's caller falls back to a full reprocess, which is slower and
/// never incorrect.
///
/// Non-recurrent architectures (SmolLM2, the Gemma 4 entries) pay nothing:
/// llama.cpp clamps `n_rs_seq` to 0 for them, allocating no RS buffer at all.
/// Verified — a SmolLM2 load logs no `RS buffer size` line.
///
/// # Two things Task 6 owns
///
/// - **Log `llama_n_rs_seq(ctx)` next to `keep`.** That clamp is a
///   `LLAMA_LOG_DEBUG` and nothing else, so a misconfiguration and a genuine
///   "reuse doesn't work" are indistinguishable from outside.
/// - **Revisit whether this should be per-model.** 151 MiB on the 9B for a
///   two-token rollback window is a real cost, and the right value may be 0 for
///   large entries. It is a constant today because there is no decode loop yet
///   to measure the actual tail lengths against.
///
/// A third effect worth knowing: any non-zero `n_rs_seq` switches
/// `init_batch` from `split_equal` to `split_seq`
/// (`[TAG_RECURRENT_ROLLBACK_SPLITS]`). With our single sequence the two agree,
/// so this costs nothing here — but it would matter if we ever batch.
///
/// The knob is marked `[EXPERIMENTAL]` upstream.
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
/// blocking task instead of holding the engine's lock for a whole decode.
pub type ContextRef = Arc<Context>;

// LlamaContext is not auto-Send/Sync, but every access goes through the mutex
// above and the engine is used from exactly one spawn_blocking task at a time.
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
