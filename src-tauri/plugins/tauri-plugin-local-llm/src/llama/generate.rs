//! The decode loop: prompt rendering, sampling, streaming, and the bridge from
//! llama.cpp's chat parser to our wire `LlmEvent`s.
//!
//! # Shape of a turn
//!
//! ```text
//!   request  --to_chat_messages-->  ChatMsg[]
//!                                       |
//!            ChatTemplates::apply <------+   (+ tools, + enable_thinking)
//!                    |
//!                    +--> prompt ----------> tokenize -> KV-prefix reuse -> decode
//!                    +--> grammar ---------> LlamaSampler::grammar[_lazy_patterns]
//!                    +--> additional_stops -> StreamDecoder
//!                    +--> parser (PEG arena) + chat_format + generation_prompt
//!                                            |
//!   sample -> detokenize -> StreamDecoder ---+--> chat_shim::parse (is_partial)
//!                                                     |
//!                                             compute_diffs(prev, new)
//!                                                     |
//!                                             chat_delta_to_events -> LlmEvent
//! ```
//!
//! # Why the parser is the source of truth for emitted text
//!
//! The raw token stream contains the model family's tool-call syntax and its
//! `<think>` markers verbatim. Emitting it directly would put the whole chain of
//! thought and a chunk of JSON into the assistant's visible answer — which is
//! precisely the field report that forced `response-text-scanner.ts` to exist on
//! the LiteRT-LM side. Here we do not have to guess: `common_chat_parse` knows
//! this template's grammar, so `content` / `reasoning_content` / `tool_calls`
//! arrive already separated, and the raw stream is used only for stop-sequence
//! detection and as a last-resort fallback if the parser produces nothing at all.
//!
//! # Streaming model: parse-then-diff, not a stateful updater
//!
//! `common_chat_parse` is a pure function over the whole generated text so far,
//! so deltas come from diffing consecutive parses (`compute_diffs`). The caller
//! therefore owns `prev_msg`. This replaces 0.1.146's
//! `ChatParseStateOaicompat::update`, which did the diffing internally and was
//! deleted along with the rest of the OpenAI-compat FFI.

use std::sync::atomic::{AtomicBool, Ordering};

use llama_cpp_2::context::LlamaContext;
use llama_cpp_2::llama_batch::LlamaBatch;
use llama_cpp_2::model::{AddBos, LlamaModel};
use llama_cpp_2::sampling::LlamaSampler;
use llama_cpp_2::token::LlamaToken;

use super::chat_shim::{
    self, ChatMsg, ChatMsgDiff, ChatTemplateInputs, ChatTemplateResult, ChatTemplates, ChatTool,
    ChatToolCall, GrammarTrigger, GrammarTriggerType, ParseOutcome,
};
use super::context::ContextRef;
use super::stream_decode::{append_only_prefix_len, StreamDecoder};
use super::Error;
use crate::models::{LlmEvent, LlmMessage, LocalLlmRequest, Runtime};

/// llama.cpp's "pick a seed for me" sentinel (`LLAMA_DEFAULT_SEED`). We have no
/// seed on the wire and no reproducibility requirement, and a fixed seed would
/// make every regenerate of the same prompt return the same words.
const RANDOM_SEED: u32 = 0xFFFF_FFFF;

/// Used when the request carries no `temperature`. Matches llama.cpp's own
/// default rather than inventing one.
const DEFAULT_TEMPERATURE: f32 = 0.8;

/// Nucleus sampling cutoff, and the floor on how many candidates survive it.
/// Both are llama.cpp's own defaults (`common_params_sampling::top_p = 0.95`,
/// `min_keep = 0` — 1 here because the crate's signature takes a `usize` count
/// and 0 would be a degenerate empty set). Copied rather than tuned: the wire
/// protocol exposes only `temperature`, so there is nothing for a caller to
/// tune these against, and diverging from upstream's defaults would silently
/// change every model's behaviour relative to how it is evaluated elsewhere.
const TOP_P: f32 = 0.95;
const TOP_P_MIN_KEEP: usize = 1;

/// Only one sequence is ever in flight — the context is per-loaded-model and
/// `LocalLlm` serializes generations behind it.
const SEQ_ID: i32 = 0;

/// Everything one `generate` call needs that is not on the request.
pub struct GenerationInputs<'a> {
    pub context: &'a ContextRef,
    pub templates: &'a ChatTemplates,
    pub request: &'a LocalLlmRequest,
    /// Polled once per token. Set by `cancel_generation`, and also by the
    /// engine's `release()` — see `LlamaCppEngine::release`, where cancelling
    /// and *joining* is the only way to be sure a decode thread has dropped its
    /// `Arc<Model>` before a second model is loaded.
    pub cancel: &'a AtomicBool,
}

/// Runs one turn to completion, emitting events as they are produced.
///
/// Emits `TextDelta` / `ThinkingDelta` / `ToolCall` / `Usage`. It deliberately
/// does **not** emit `Done` or `Error`: the caller owns the terminal event, so
/// that "exactly one terminal event per generation" is enforced in one place
/// rather than on every early-return path here. `local-model-provider.ts`'s
/// settle-on-reject depends on that invariant.
pub fn generate(
    inputs: GenerationInputs<'_>,
    emit: &mut dyn FnMut(LlmEvent),
) -> Result<(), Error> {
    let GenerationInputs { context, templates, request, cancel } = inputs;

    let applied = templates.apply(&build_template_inputs(request))?;

    let result = context.with_context_and_cache_mut(|ctx, cached| {
        let result = decode_turn(ctx, cached, request, cancel, &applied, emit, context);
        if result.is_err() {
            // A half-decoded KV cache must never be reused: `cached` claims a
            // prefix the cache may no longer hold, and the next turn would
            // decode from a position the model was never advanced to. Cheaper
            // to throw the cache away than to reason about how far it got.
            ctx.clear_kv_cache();
            cached.clear();
        }
        result
    });

    // `n_rs_seq` next to `keep`, per decision doc §7 trap T5-C: llama.cpp
    // clamps `n_rs_seq` to 0 for architectures without recurrent rollback and
    // says so only at LLAMA_LOG_DEBUG, so without this line a clamp and a
    // genuine "reuse does not work" are indistinguishable from the outside.
    // Logged after the decode rather than inside it because reading either
    // value takes the context lock the decode is holding.
    eprintln!(
        "[pidroid][llama] kv-prefix reuse: keep={} tokens, n_rs_seq={}",
        context.last_kv_reuse(),
        context.effective_n_rs_seq(),
    );

    result
}

/// Builds the per-turn template inputs. Pure, so the message flattening below
/// is testable without a model.
fn build_template_inputs(request: &LocalLlmRequest) -> ChatTemplateInputs {
    ChatTemplateInputs {
        messages: to_chat_messages(request),
        tools: request
            .tools
            .as_ref()
            .map(|tools| {
                tools
                    .iter()
                    .map(|tool| ChatTool {
                        name: tool.name.clone(),
                        description: tool.description.clone(),
                        parameters: tool.parameters_json_schema.clone(),
                    })
                    .collect()
            })
            .unwrap_or_default(),
        add_generation_prompt: true,
        // `enable_thinking` is the request's, but `reasoning_format` is ours
        // unconditionally: it is what makes the generated parser route thinking
        // into `reasoning_content` instead of leaving it inline in the answer,
        // and a model that is not thinking simply produces none. "auto" is
        // upstream's recommended value (common.h:399 — "in most cases, use
        // COMMON_REASONING_FORMAT_AUTO").
        reasoning_format: "auto".to_string(),
        enable_thinking: request.enable_thinking.unwrap_or(true),
        ..Default::default()
    }
}

/// Flattens the wire message list into `common_chat_msg`s.
///
/// Two shape mismatches to absorb, both from `request-mapping.ts`:
///
/// - `system_prompt` is a separate request field rather than a message, so it
///   becomes the leading system message.
/// - An assistant turn with N tool calls arrives as N separate wire messages,
///   one per call (`request-mapping.ts:267-276`), plus possibly a text-only
///   assistant message. A chat template expects **one** assistant message with
///   a `tool_calls` array; rendering N adjacent assistant turns would put N
///   turn headers in the prompt and teach the model a format it never saw in
///   training. So consecutive assistant messages are merged.
fn to_chat_messages(request: &LocalLlmRequest) -> Vec<ChatMsg> {
    let mut out: Vec<ChatMsg> = Vec::with_capacity(request.messages.len() + 1);

    if let Some(system) = request.system_prompt.as_ref().filter(|s| !s.is_empty()) {
        out.push(ChatMsg {
            role: "system".into(),
            content: system.clone(),
            ..Default::default()
        });
    }

    for message in &request.messages {
        match message.role.as_str() {
            "assistant" => push_assistant(&mut out, message),
            "toolResult" => out.push(ChatMsg {
                role: "tool".into(),
                content: message.result_json.clone().unwrap_or_default(),
                tool_name: message.tool_name.clone().unwrap_or_default(),
                tool_call_id: message.tool_call_id.clone().unwrap_or_default(),
                ..Default::default()
            }),
            // "user" and anything unrecognized. An unknown role is passed
            // through as a user turn rather than dropped: losing a message
            // silently would corrupt the conversation far more than mislabeling
            // one, and the wire type is closed on the TS side anyway.
            _ => out.push(ChatMsg {
                role: "user".into(),
                content: message.text.clone().unwrap_or_default(),
                ..Default::default()
            }),
        }
    }

    out
}

fn push_assistant(out: &mut Vec<ChatMsg>, message: &LlmMessage) {
    let tool_call = message.tool_name.as_ref().map(|name| ChatToolCall {
        name: name.clone(),
        arguments: message.args_json.clone().unwrap_or_else(|| "{}".to_string()),
        id: message.tool_call_id.clone().unwrap_or_default(),
    });

    if let Some(previous) = out.last_mut().filter(|m| m.role == "assistant") {
        if let Some(text) = message.text.as_ref().filter(|t| !t.is_empty()) {
            if !previous.content.is_empty() {
                previous.content.push('\n');
            }
            previous.content.push_str(text);
        }
        previous.tool_calls.extend(tool_call);
        return;
    }

    out.push(ChatMsg {
        role: "assistant".into(),
        content: message.text.clone().unwrap_or_default(),
        tool_calls: tool_call.into_iter().collect(),
        ..Default::default()
    });
}

/// The runtime whose decode loop this module *is*. Every path through this file
/// runs under `LlamaCppEngine`, so this is a constant rather than something read
/// off the request — but naming it is what makes the gate below legible as
/// runtime-keyed rather than as a bare default flip, and it is what
/// `constrained_decoding_enabled_for`'s tests vary.
const THIS_RUNTIME: Runtime = Runtime::LlamaCpp;

/// "auto" (default) | "on" | "off", per the wire field's documented semantics,
/// **with `"auto"` resolved per RUNTIME** — see
/// `constrained_decoding_enabled_for`.
fn constrained_decoding_enabled(request: &LocalLlmRequest) -> bool {
    constrained_decoding_enabled_for(THIS_RUNTIME, request)
}

/// Resolves the three-way `constrained_decoding` request field into a yes/no,
/// keyed on the runtime that would execute the turn.
///
/// `"on"` and `"off"` are explicit and mean what they say. It is `"auto"` —
/// which is also what an ABSENT field means, i.e. the default for every request
/// the app sends today — that is runtime-dependent:
///
/// | runtime | `"auto"` resolves to |
/// |---|---|
/// | `llama-cpp` | **`false`** — see below |
/// | `litert-lm` | `true` — the pre-gate rule, kept for contrast |
///
/// # Scope: only the `llama-cpp` row governs anything in production
///
/// This function is reached exclusively from this module, i.e. only ever with
/// `Runtime::LlamaCpp` (`constrained_decoding_enabled` is its only caller and
/// passes `THIS_RUNTIME`). **The `litert-lm` row is exercised by unit tests
/// only.** Real LiteRT-LM never comes near here: `litertlm_engine.rs` forwards
/// `request.constrained_decoding` straight across the JNI boundary as a string
/// and the Kotlin host applies its own, entirely different rule to it (that
/// flag toggles LiteRT-LM's `enableConversationConstrainedDecoding`, not a
/// grammar sampler — see docs/architecture/local-llm.md).
///
/// The row is still worth having: it is what makes the gate legible and
/// testable AS a runtime-keyed gate rather than as a bare default flip, and it
/// records what the rule was before the gate for the runtime that kept it.
/// Do not read it as a claim about how LiteRT-LM behaves at runtime.
///
/// # Why `llama-cpp`'s auto is off
///
/// Arming llama.cpp's grammar sampler puts `GGML_ASSERT(!stacks.empty())`
/// (`llama-grammar.cpp`, in `llama_grammar_accept`) on a live decode path. If the
/// model emits tool-call-shaped text the grammar then REJECTS — a
/// template/grammar mismatch, or the model drifting off-script after its trigger
/// phrase fires — that assert calls `abort()`. That is a process-level abort, not
/// a Rust panic: `llama_cpp_engine.rs`'s `catch_unwind` around the decode thread
/// cannot intercept it, because there is nothing to unwind. The user loses the
/// whole app, not the turn.
///
/// Nothing has ruled that out empirically. The evidence that exists is one model
/// (Qwen3.5-0.8B), one prompt, greedy sampling, on an x86-64 host — see
/// `llama_cpp_engine.rs`'s `a_tool_tuned_model_emits_a_structured_tool_call`,
/// which is itself env-gated. It has never run on a device, sampled, or against
/// Gemma 4 (a different parser entirely, `COMMON_CHAT_FORMAT_PEG_GEMMA4`). So the
/// safe default for the runtime that ships those catalog entries is off, and
/// `"on"` remains the opt-in that makes the grammar-armed path reachable for the
/// testing that would retire this gate.
///
/// # Why this is keyed on the runtime and not on a setting
///
/// A global Settings toggle cannot distinguish "this catalog entry's template is
/// known to arm a grammar" from "this one never produces one" — and the risk is
/// specific to llama.cpp's grammar sampler, which LiteRT-LM does not have (its
/// own `constrained_decoding` flag toggles something else entirely; see
/// `docs/architecture/local-llm.md`). Keying on the runtime puts the gate exactly
/// where the hazard is.
///
/// # What this does NOT change
///
/// The call site is unchanged: `!applied.grammar.is_empty() &&
/// constrained_decoding_enabled(request)`. There is still **no "declares tools"
/// condition** anywhere in this check — a tool-free request against a template
/// that happens to emit a grammar is treated identically to a tool-declaring one.
/// Do not read "auto" as "only when tools are declared."
fn constrained_decoding_enabled_for(runtime: Runtime, request: &LocalLlmRequest) -> bool {
    match request.constrained_decoding.as_deref() {
        Some("on") => true,
        Some("off") => false,
        // "auto", and an absent field, which means the same thing.
        _ => !matches!(runtime, Runtime::LlamaCpp),
    }
}

/// Splits the template's grammar triggers into the two lists
/// `LlamaSampler::grammar_lazy_patterns` takes.
///
/// # This is not a filter, and treating it as one is a silent no-op
///
/// There are four trigger types and **three of them are patterns**. An earlier
/// version of this function kept only `Pattern`/`PatternFull` and dropped
/// `Word`, on the assumption that a "word" was something other than a pattern.
/// It is not: upstream's reference conversion (`common/sampling.cpp:212-215`)
/// pushes `regex_escape(word)` into the very same pattern list.
///
/// Dropping `Word` is invisible and total. Qwen3.5-0.8B's *only* trigger is
/// `{type: WORD, token: -1, value: "<tool_call>\n"}`, so the lazy grammar was
/// being installed with zero patterns and zero tokens and could never activate
/// — llama.cpp logged `Grammar still awaiting trigger` for every token of every
/// turn and nothing else complained. `chat.cpp` shows `WORD` is the sole
/// trigger type for many families (`[TOOL_CALLS]`, `<|tool_call>`,
/// `<|tool_call_begin|>`, …), so `constrained_decoding: "on"` was a no-op for
/// most tool-tuned models.
///
/// The three conversions mirror `sampling.cpp:212-233` exactly:
///
/// | type | becomes |
/// |---|---|
/// | `Word` | `regex_escape(value)`, as a pattern |
/// | `Pattern` | `value`, verbatim |
/// | `PatternFull` | `value` anchored `^…$` (the whole output must match) |
/// | `Token` | a token id, in the other list |
///
/// An unrecognized type is an **error** rather than a skip. Upstream
/// `GGML_ASSERT`s on it; erroring is the gentler equivalent, and silently
/// skipping is precisely the bug documented above.
fn grammar_triggers_to_sampler_inputs(
    triggers: &[GrammarTrigger],
) -> Result<(Vec<String>, Vec<LlamaToken>), Error> {
    let mut patterns = Vec::new();
    let mut tokens = Vec::new();
    for trigger in triggers {
        match GrammarTriggerType::from_raw(trigger.trigger_type) {
            Some(GrammarTriggerType::Word) => patterns.push(regex_escape(&trigger.value)),
            Some(GrammarTriggerType::Pattern) => patterns.push(trigger.value.clone()),
            Some(GrammarTriggerType::PatternFull) => patterns.push(anchor_pattern(&trigger.value)),
            Some(GrammarTriggerType::Token) => tokens.push(LlamaToken(trigger.token)),
            None => {
                return Err(Error::InvalidInput(format!(
                    "the chat template produced an unknown grammar trigger type {}",
                    trigger.trigger_type,
                )))
            }
        }
    }
    Ok((patterns, tokens))
}

/// `common/common.cpp:502`'s `regex_escape`, character for character: the
/// grammar sampler compiles these with `std::regex`, so a literal trigger word
/// containing any of `.^$|()*+?[]{}\` has to be escaped or it silently matches
/// the wrong thing (or fails to compile).
fn regex_escape(value: &str) -> String {
    const SPECIAL: &[char] = &[
        '.', '^', '$', '|', '(', ')', '*', '+', '?', '[', ']', '{', '}', '\\',
    ];
    let mut escaped = String::with_capacity(value.len());
    for ch in value.chars() {
        if SPECIAL.contains(&ch) {
            escaped.push('\\');
        }
        escaped.push(ch);
    }
    escaped
}

/// `sampling.cpp:222-233`. A `PatternFull` trigger means "the whole output so
/// far must match", which `std::regex_search` only expresses with explicit
/// anchors; passing the pattern raw (as this code used to) turns a full match
/// into a substring match, which fires far too eagerly. An empty pattern
/// anchors to `^$`, matching upstream.
fn anchor_pattern(pattern: &str) -> String {
    if pattern.is_empty() {
        return "^$".to_string();
    }
    let prefix = if pattern.starts_with('^') { "" } else { "^" };
    let suffix = if pattern.ends_with('$') { "" } else { "$" };
    format!("{prefix}{pattern}{suffix}")
}

/// The sampler chain for one turn.
///
/// Grammar first: it is a *constraint*, and constraining after a distribution
/// has already been sampled from would do nothing.
fn build_sampler(
    model: &LlamaModel,
    request: &LocalLlmRequest,
    applied: &ChatTemplateResult,
) -> Result<LlamaSampler, Error> {
    let mut samplers: Vec<LlamaSampler> = Vec::new();

    if !applied.grammar.is_empty() && constrained_decoding_enabled(request) {
        let (patterns, tokens) = grammar_triggers_to_sampler_inputs(&applied.grammar_triggers)?;

        let grammar = if applied.grammar_lazy {
            // Lazy: the model writes prose freely and is constrained to valid
            // tool-call JSON only once a trigger fires. Eager-constraining a
            // whole turn would force a tool call on every single reply.
            //
            // A lazy grammar with no triggers at all can never fire, which
            // makes the whole grammar inert. That is a template problem rather
            // than ours, but it is worth saying out loud rather than leaving it
            // to be inferred from llama.cpp's debug log.
            if patterns.is_empty() && tokens.is_empty() {
                eprintln!(
                    "[pidroid][llama] the chat template produced a lazy grammar with no triggers; \
                     constrained decoding will never activate this turn"
                );
            }
            LlamaSampler::grammar_lazy_patterns(model, &applied.grammar, "root", &patterns, &tokens)
        } else {
            LlamaSampler::grammar(model, &applied.grammar, "root")
        }
        .map_err(|e| Error::InvalidInput(format!("Invalid grammar: {e}")))?;
        samplers.push(grammar);
    }

    let temperature = request.temperature.unwrap_or(f64::from(DEFAULT_TEMPERATURE)) as f32;
    if temperature <= 0.0 {
        // Not `temp(0.0)` + `dist`: llama.cpp's temp sampler with t <= 0 keeps
        // the max logit and -infs the rest, which greedy expresses directly and
        // without a redundant distribution draw.
        samplers.push(LlamaSampler::greedy());
    } else {
        samplers.push(LlamaSampler::temp(temperature));
        samplers.push(LlamaSampler::top_p(TOP_P, TOP_P_MIN_KEEP));
        samplers.push(LlamaSampler::dist(RANDOM_SEED));
    }

    Ok(LlamaSampler::chain_simple(samplers))
}

/// Detokenizes one token.
///
/// `special = true` on purpose: the chat parser is matching this template's own
/// markers, and some of them (`<think>`, `<tool_call>`) are real vocabulary
/// tokens on some models and plain text on others. Hiding specials would make
/// the parse depend on which of those two a given GGUF chose.
///
/// The two-step buffer sizing mirrors the deprecated `token_to_bytes`, which is
/// the only reason this helper exists rather than a direct call.
fn detokenize(model: &LlamaModel, token: LlamaToken) -> Result<Vec<u8>, Error> {
    use llama_cpp_2::TokenToStringError;
    match model.token_to_piece_bytes(token, 32, true, None) {
        Err(TokenToStringError::InsufficientBufferSpace(needed)) => model
            .token_to_piece_bytes(
                token,
                usize::try_from(-needed).unwrap_or(1024),
                true,
                None,
            )
            .map_err(|e| Error::Llama { op: "Failed to detokenize", message: e.to_string() }),
        // A token with no printable form (some control tokens) is not an error;
        // it contributes nothing to the text stream.
        Err(TokenToStringError::UnknownTokenType) => Ok(Vec::new()),
        other => other.map_err(|e| Error::Llama {
            op: "Failed to detokenize",
            message: e.to_string(),
        }),
    }
}

/// Reuses as much of the KV cache as is provably safe and returns how many
/// prompt tokens are already resident.
///
/// # What this actually does today
///
/// `append_only_prefix_len` answers with only two values: `0`, or the whole of
/// `cached`. So the removal below is always one of two no-controversy cases —
/// `[len, ∞)`, which is empty, or a full clear. **A rollback of one or more
/// tokens is never requested**, and consequently `n_rs_seq` (see
/// `context.rs`'s `N_RS_SEQ`) is never exercised and the `false` branch below
/// is unreachable. That is not a defect: reuse either applies whole or not at
/// all, and the "not at all" path is a full reprocess, which is always correct.
///
/// # The `false` return is not advisory — keep the check
///
/// It is unreachable *today*, and it is kept anyway, first in the function so
/// it cannot be forgotten, because it is the one check a longest-common-prefix
/// reuse strategy must not omit. `llama_memory_seq_rm` returns false when it
/// cannot honour a truncation — on the recurrent half of a hybrid model,
/// whenever the rollback exceeds the bounded `n_rs_seq` snapshot ring
/// (`llama-memory-recurrent.cpp`'s `rollback <= n_rs_seq` guard). Decoding from
/// `keep` after a false would produce **wrong output**, not merely stale
/// output, because the recurrent state still reflects tokens that are no longer
/// in the prompt. So: fall all the way back to a full reprocess.
fn reuse_kv_prefix(
    ctx: &mut LlamaContext<'_>,
    cached: &mut Vec<LlamaToken>,
    prompt_tokens: &[LlamaToken],
) -> usize {
    let mut keep = append_only_prefix_len(cached, prompt_tokens);

    if keep > 0 {
        let removed = ctx
            .clear_kv_cache_seq(Some(SEQ_ID as u32), Some(keep as u32), None)
            .unwrap_or(false);
        if !removed {
            keep = 0;
        }
    }

    if keep == 0 {
        ctx.clear_kv_cache();
        cached.clear();
    } else {
        cached.truncate(keep);
    }

    keep
}

/// The whole turn, from a rendered prompt to the last event.
///
/// Split out of `generate` so the caller can wrap it in one place with the
/// "invalidate the cache on any failure" guard, rather than repeating that on
/// every `?`.
fn decode_turn(
    ctx: &mut LlamaContext<'_>,
    cached: &mut Vec<LlamaToken>,
    request: &LocalLlmRequest,
    cancel: &AtomicBool,
    applied: &ChatTemplateResult,
    emit: &mut dyn FnMut(LlmEvent),
    context: &ContextRef,
) -> Result<(), Error> {
    // `model` is a `&LlamaModel` field on the context, so copying it out ends
    // the borrow immediately and leaves `ctx` free to be borrowed mutably.
    let model: &LlamaModel = ctx.model;

    // `AddBos::Never`: `common_chat_templates_init` reads `add_bos` off the
    // vocab and the template already emitted BOS if the model wants one.
    // Adding a second one here would double it.
    let prompt_tokens = model.str_to_token(&applied.prompt, AddBos::Never).map_err(|e| {
        Error::Llama { op: "Failed to tokenize the prompt", message: e.to_string() }
    })?;

    // Not merely defensive: an empty prompt would leave the batch empty and
    // the first `sample` would read logits at index -1. Every chat template
    // renders something, so reaching this means the template is broken.
    if prompt_tokens.is_empty() {
        return Err(Error::InvalidInput(
            "the chat template rendered an empty prompt".into(),
        ));
    }

    let n_ctx = ctx.n_ctx() as usize;
    if prompt_tokens.len() >= n_ctx {
        return Err(Error::PromptTooLong {
            tokens: prompt_tokens.len(),
            context_size: n_ctx as u32,
        });
    }

    let keep = reuse_kv_prefix(ctx, cached, &prompt_tokens);
    context.record_kv_reuse(keep);

    let n_batch = (ctx.n_batch() as usize).max(1);
    let mut batch = LlamaBatch::new(n_batch, 1);
    let mut pos = keep as i32;

    let mut index = keep;
    while index < prompt_tokens.len() {
        // Prefill is polled too, not just the token loop. A multi-thousand-token
        // prompt on a phone can take longer than `RELEASE_JOIN_TIMEOUT` to
        // prefill, and a decode that only checked between sampled tokens would
        // turn an ordinary "switch models while the prompt is still loading"
        // into a failed release.
        if cancel.load(Ordering::Relaxed) {
            return Err(Error::Cancelled);
        }
        let end = (index + n_batch).min(prompt_tokens.len());
        batch.clear();
        for (offset, token) in prompt_tokens[index..end].iter().enumerate() {
            // Logits are only needed for the very last prompt token — that is
            // what the first sample reads.
            let is_last = index + offset == prompt_tokens.len() - 1;
            batch.add(*token, pos, &[SEQ_ID], is_last).map_err(|e| Error::Llama {
                op: "Failed to build the prompt batch",
                message: e.to_string(),
            })?;
            pos += 1;
        }
        ctx.decode(&mut batch).map_err(|e| Error::Llama {
            op: "Failed to decode the prompt",
            message: e.to_string(),
        })?;
        index = end;
    }
    cached.clear();
    cached.extend_from_slice(&prompt_tokens);

    let mut sampler = build_sampler(model, request, applied)?;

    // The template's stop sequences. The wire request has no stop-sequence
    // field of its own, so these are the whole set — and they are the ones that
    // matter anyway: a turn-closing marker that the vocab does not expose as an
    // EOG token would otherwise run the decode straight past the end of the
    // turn, which is the exact failure `response-text-scanner.ts` was added to
    // paper over on the LiteRT-LM side.
    let mut decoder = StreamDecoder::new(&applied.additional_stops);

    // The turn budget. `max_tokens` caps it, and the context always does — a
    // decode past `n_ctx` is an error inside llama.cpp, not a truncation.
    let budget = request
        .max_tokens
        .map(|m| m as usize)
        .filter(|m| *m > 0)
        .unwrap_or(usize::MAX)
        .min(n_ctx - prompt_tokens.len());

    let mut prev_msg = ChatMsg::default();
    let mut raw_text = String::new();
    let mut emitted_anything = false;
    // Counts tokens the model produced, including the EOG or stop-sequence
    // token it ended on — that is what `Usage.completionTokens` means. It is
    // deliberately not the same as the number appended to `cached`, which
    // excludes that final token because it is never decoded.
    let mut sampled = 0usize;

    while sampled < budget {
        // Once per token, before the expensive part, so a cancel lands within
        // one token rather than at the end of the turn.
        if cancel.load(Ordering::Relaxed) {
            return Err(Error::Cancelled);
        }

        // NO explicit `sampler.accept(token)` here. `llama_sampler_sample`
        // already calls `llama_sampler_accept` on the token it selected
        // (llama-sampler.cpp, at the end of `llama_sampler_sample`), and the
        // crate's `LlamaSampler::sample` is a thin wrapper over it. Accepting
        // again advances every stateful sampler in the chain twice.
        //
        // That was invisible for as long as the chain was greedy/dist-only —
        // those are stateless, so a double accept is a no-op. It stops being
        // invisible the moment a grammar is in the chain: the grammar consumes
        // the piece twice, its stacks go empty on the second pass, and the next
        // `apply` trips `GGML_ASSERT(!stacks.empty())` in llama-grammar.cpp,
        // which **aborts the process**. Observed exactly that on Qwen3.5 the
        // first time the lazy grammar was armed correctly. A penalties sampler
        // would have been corrupted the same way, more quietly.
        let token = sampler.sample(ctx, batch.n_tokens() - 1);
        sampled += 1;
        if model.is_eog_token(token) {
            break;
        }

        let step = decoder.push_bytes(&detokenize(model, token)?);
        if let Some(text) = step.text {
            raw_text.push_str(&text);
        }

        if let Some(msg) = parse_partial(&decoder, applied) {
            emitted_anything |= emit_message_deltas(&prev_msg, &msg, emit);
            prev_msg = msg;
        }

        if step.stop {
            break;
        }

        batch.clear();
        batch.add(token, pos, &[SEQ_ID], true).map_err(|e| Error::Llama {
            op: "Failed to build the decode batch",
            message: e.to_string(),
        })?;
        pos += 1;
        ctx.decode(&mut batch).map_err(|e| Error::Llama {
            op: "Failed to decode",
            message: e.to_string(),
        })?;
        cached.push(token);
    }

    if let Some(text) = decoder.flush() {
        raw_text.push_str(&text);
    }

    // One last parse with `is_partial = false`, which is what lets the parser
    // settle a trailing tool call it was still treating as incomplete.
    match chat_shim::parse(
        decoder.text(),
        false,
        applied.format,
        true,
        &applied.parser,
        &applied.generation_prompt,
    ) {
        Ok(ParseOutcome::Parsed(msg)) => {
            emitted_anything |= emit_message_deltas(&prev_msg, &msg, emit);
            prev_msg = msg;
        }
        Ok(ParseOutcome::NotParseable(why)) => {
            eprintln!("[pidroid][llama] final parse did not match the template: {why}");
        }
        Err(err) => {
            eprintln!("[pidroid][llama] final parse failed: {err}");
        }
    }

    // Tool calls are emitted here, from the settled message, and NOT from the
    // per-token diffs. `LlmEvent::ToolCall` carries a complete `argsJson` — the
    // TS adapter documents it as arriving "as ONE complete wire event, never
    // incrementally" (event-adapter.ts) and immediately `JSON.parse`s it — so
    // forwarding `compute_diffs`'s incremental argument fragments would hand it
    // a stream of unparseable half-objects.
    for event in tool_calls_to_events(&prev_msg, &request.request_id) {
        emitted_anything = true;
        emit(event);
    }

    // Last resort: the parser produced nothing at all for a turn that did
    // generate text. Better a raw answer than a silently empty one.
    if !emitted_anything && !raw_text.is_empty() {
        emit(LlmEvent::TextDelta { text: raw_text });
    }

    emit(LlmEvent::Usage {
        prompt_tokens: prompt_tokens.len() as u32,
        completion_tokens: sampled as u32,
    });
    Ok(())
}

/// Parses the turn so far, treating "does not parse yet" as "no update".
///
/// A half-written tool call fails to parse on most of the tokens that make it
/// up; that is the normal state of a stream, not an error, and it must not end
/// the turn.
fn parse_partial(decoder: &StreamDecoder, applied: &ChatTemplateResult) -> Option<ChatMsg> {
    match chat_shim::parse(
        decoder.text(),
        true,
        applied.format,
        true,
        &applied.parser,
        &applied.generation_prompt,
    ) {
        Ok(ParseOutcome::Parsed(msg)) => Some(msg),
        Ok(ParseOutcome::NotParseable(_)) => None,
        Err(err) => {
            eprintln!("[pidroid][llama] partial parse failed: {err}");
            None
        }
    }
}

/// Emits the text/reasoning deltas between two consecutive parses. Returns
/// whether anything was emitted.
///
/// A `compute_diffs` failure is swallowed rather than propagated: it throws
/// when a partial re-parse *loses* a tool call (upstream's "Invalid diff: now
/// finding less tool calls"), which a mid-stream reparse can legitimately do.
/// Keeping `prev_msg` where it is lets the next token's diff catch up, whereas
/// failing the turn would throw away a working generation over a transient
/// parser state.
fn emit_message_deltas(
    prev: &ChatMsg,
    next: &ChatMsg,
    emit: &mut dyn FnMut(LlmEvent),
) -> bool {
    let diffs = match chat_shim::compute_diffs(prev, next) {
        Ok(diffs) => diffs,
        Err(err) => {
            eprintln!("[pidroid][llama] skipping an unstable streaming diff: {err}");
            return false;
        }
    };

    let mut emitted = false;
    for diff in &diffs {
        for event in chat_delta_to_events(diff) {
            emitted = true;
            emit(event);
        }
    }
    emitted
}

/// One `common_chat_msg_diff` -> wire events.
///
/// Pure, and deliberately narrow: `content` and `reasoning_content` only. Tool
/// calls are excluded because the diff's `tool_call_delta.arguments` is an
/// argument *fragment* and `LlmEvent::ToolCall` has no fragment representation
/// — see the comment at the emit site in `decode_turn`.
fn chat_delta_to_events(diff: &ChatMsgDiff) -> Vec<LlmEvent> {
    let mut events = Vec::new();
    if !diff.reasoning_content_delta.is_empty() {
        events.push(LlmEvent::ThinkingDelta { text: diff.reasoning_content_delta.clone() });
    }
    if !diff.content_delta.is_empty() {
        events.push(LlmEvent::TextDelta { text: diff.content_delta.clone() });
    }
    events
}

/// The settled message's tool calls -> wire events.
///
/// `common_chat_msg` leaves `id` empty for most templates (only a few carry one
/// in the generated text), but `LlmEvent::ToolCall.id` is what pi-ai matches a
/// later `toolResult` message against, so an empty id would make every result
/// unattributable. Synthesised ids are derived from the request id and the call
/// index so they are unique across concurrent requests and stable across a
/// retry of the same one.
fn tool_calls_to_events(msg: &ChatMsg, request_id: &str) -> Vec<LlmEvent> {
    msg.tool_calls
        .iter()
        .enumerate()
        .map(|(index, call)| LlmEvent::ToolCall {
            id: if call.id.is_empty() {
                format!("{request_id}-tool-{index}")
            } else {
                call.id.clone()
            },
            name: call.name.clone(),
            // An empty arguments string is not valid JSON, and the TS side
            // parses this eagerly. A no-argument call is `{}`.
            args_json: if call.arguments.is_empty() {
                "{}".to_string()
            } else {
                call.arguments.clone()
            },
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::llama::chat_shim::GrammarTrigger;
    use crate::models::LlmToolDecl;
    use std::os::raw::c_int;

    fn request(messages: Vec<LlmMessage>) -> LocalLlmRequest {
        LocalLlmRequest {
            request_id: "req-1".into(),
            messages,
            system_prompt: None,
            tools: None,
            max_tokens: None,
            temperature: None,
            enable_thinking: None,
            constrained_decoding: None,
        }
    }

    fn wire(role: &str) -> LlmMessage {
        LlmMessage {
            role: role.into(),
            text: None,
            tool_call_id: None,
            tool_name: None,
            args_json: None,
            result_json: None,
        }
    }

    #[test]
    fn the_system_prompt_becomes_the_leading_system_message() {
        let mut req = request(vec![LlmMessage { text: Some("hi".into()), ..wire("user") }]);
        req.system_prompt = Some("be terse".into());

        let msgs = to_chat_messages(&req);
        assert_eq!(msgs.len(), 2);
        assert_eq!(msgs[0].role, "system");
        assert_eq!(msgs[0].content, "be terse");
        assert_eq!(msgs[1].role, "user");
    }

    /// An empty system prompt must not produce an empty system turn — some
    /// templates render one unconditionally and the model then sees a blank
    /// instruction block.
    #[test]
    fn an_empty_system_prompt_produces_no_message() {
        let mut req = request(vec![LlmMessage { text: Some("hi".into()), ..wire("user") }]);
        req.system_prompt = Some(String::new());
        assert_eq!(to_chat_messages(&req).len(), 1);
    }

    /// `request-mapping.ts` emits one wire message per tool call. A template
    /// expects one assistant turn carrying them all.
    #[test]
    fn consecutive_assistant_tool_calls_merge_into_one_turn() {
        let req = request(vec![
            LlmMessage { text: Some("hi".into()), ..wire("user") },
            LlmMessage { text: Some("on it".into()), ..wire("assistant") },
            LlmMessage {
                tool_name: Some("a".into()),
                args_json: Some(r#"{"x":1}"#.into()),
                tool_call_id: Some("call_a".into()),
                ..wire("assistant")
            },
            LlmMessage {
                tool_name: Some("b".into()),
                args_json: Some(r#"{"y":2}"#.into()),
                tool_call_id: Some("call_b".into()),
                ..wire("assistant")
            },
            LlmMessage {
                tool_name: Some("a".into()),
                tool_call_id: Some("call_a".into()),
                result_json: Some(r#"{"ok":true}"#.into()),
                ..wire("toolResult")
            },
        ]);

        let msgs = to_chat_messages(&req);
        assert_eq!(msgs.len(), 3, "expected user + one assistant + one tool: {msgs:?}");
        assert_eq!(msgs[1].role, "assistant");
        assert_eq!(msgs[1].content, "on it");
        assert_eq!(msgs[1].tool_calls.len(), 2);
        assert_eq!(msgs[1].tool_calls[0].name, "a");
        assert_eq!(msgs[1].tool_calls[1].name, "b");
        assert_eq!(msgs[2].role, "tool", "toolResult maps to the template's `tool` role");
        assert_eq!(msgs[2].tool_call_id, "call_a");
        assert_eq!(msgs[2].content, r#"{"ok":true}"#);
    }

    /// Splitting the turn with a tool result must start a new assistant turn,
    /// not append to the one before it.
    #[test]
    fn a_tool_result_breaks_the_assistant_merge_run() {
        let req = request(vec![
            LlmMessage { tool_name: Some("a".into()), ..wire("assistant") },
            LlmMessage { result_json: Some("{}".into()), ..wire("toolResult") },
            LlmMessage { tool_name: Some("b".into()), ..wire("assistant") },
        ]);
        let msgs = to_chat_messages(&req);
        assert_eq!(msgs.len(), 3);
        assert_eq!(msgs[0].tool_calls.len(), 1);
        assert_eq!(msgs[2].tool_calls.len(), 1);
    }

    #[test]
    fn tools_carry_their_json_schema_through() {
        let mut req = request(vec![]);
        req.tools = Some(vec![LlmToolDecl {
            name: "get_weather".into(),
            description: "get the weather".into(),
            parameters_json_schema: r#"{"type":"object"}"#.into(),
        }]);

        let inputs = build_template_inputs(&req);
        assert_eq!(inputs.tools.len(), 1);
        assert_eq!(inputs.tools[0].parameters, r#"{"type":"object"}"#);
    }

    /// Criterion (2) in one assertion: reasoning must be requested at apply
    /// time or the parser leaves `<think>` inline in the answer and nothing
    /// reports it. See the matching comment in `shim/chat_shim.cpp`.
    #[test]
    fn reasoning_extraction_is_always_requested() {
        let inputs = build_template_inputs(&request(vec![]));
        assert_eq!(inputs.reasoning_format, "auto");
    }

    #[test]
    fn enable_thinking_defaults_on_and_is_honoured_when_set() {
        assert!(build_template_inputs(&request(vec![])).enable_thinking);
        let mut req = request(vec![]);
        req.enable_thinking = Some(false);
        assert!(!build_template_inputs(&req).enable_thinking);
    }

    /// The whole three-way x two-runtime table in one exact comparison, so a
    /// mutation to any single cell is caught. A per-cell `assert!` chain would
    /// let a change that flipped only the litert-lm/auto cell pass under a
    /// "llama-cpp auto is off" spot check, and vice versa.
    #[test]
    fn auto_is_runtime_keyed_while_on_and_off_mean_the_same_everywhere() {
        let resolve = |runtime: Runtime, field: Option<&str>| {
            let mut req = request(vec![]);
            req.constrained_decoding = field.map(str::to_string);
            constrained_decoding_enabled_for(runtime, &req)
        };
        let table = |runtime: Runtime| {
            [
                // An absent field is "auto" — this is what every request the
                // app sends today actually carries.
                resolve(runtime, None),
                resolve(runtime, Some("auto")),
                resolve(runtime, Some("on")),
                resolve(runtime, Some("off")),
                // Anything unrecognized falls through to the "auto" arm rather
                // than to "on": an unknown value must not be the one that arms
                // the abort-risky path.
                resolve(runtime, Some("nonsense")),
            ]
        };

        // llama-cpp: auto (and absent, and unknown) is OFF — the
        // GGML_ASSERT(!stacks.empty()) abort gate. Only an explicit "on" arms
        // the grammar sampler.
        assert_eq!(
            table(Runtime::LlamaCpp),
            [false, false, true, false, false],
            "llama-cpp's auto must be OFF (see constrained_decoding_enabled_for)",
        );
        // litert-lm: auto stays ON — the pre-gate rule. Unit-test-only (see
        // this function's "Scope" section: production LiteRT-LM forwards the
        // raw field over JNI and never calls this), and asserted anyway
        // because it is what distinguishes a runtime-KEYED gate from a global
        // default flip that happened to be applied in a llama-only file.
        assert_eq!(
            table(Runtime::LitertLm),
            [true, true, true, false, true],
            "the gate must be keyed on llama-cpp specifically, not a global default flip",
        );
    }

    /// The gate is not just *available* — it is what this module's own decode
    /// path uses. Without this, `constrained_decoding_enabled` could be left
    /// calling the old unkeyed rule and every assertion above would still pass.
    #[test]
    fn this_modules_decode_path_resolves_auto_through_the_llama_cpp_key() {
        let mut req = request(vec![]);
        assert!(!constrained_decoding_enabled(&req), "absent means auto, and auto is off here");
        req.constrained_decoding = Some("auto".into());
        assert!(!constrained_decoding_enabled(&req));
        req.constrained_decoding = Some("on".into());
        assert!(constrained_decoding_enabled(&req));
        req.constrained_decoding = Some("off".into());
        assert!(!constrained_decoding_enabled(&req));
    }

    fn trigger(kind: c_int, value: &str, token: i32) -> GrammarTrigger {
        GrammarTrigger { trigger_type: kind, value: value.into(), token }
    }

    /// Raw values of `common_grammar_trigger_type` (common.h:131), spelled out
    /// rather than derived from `GrammarTriggerType` so a renumbering upstream
    /// shows up as a failing test rather than as two mirrors agreeing with each
    /// other and disagreeing with C++.
    const WORD: c_int = 1;
    const PATTERN: c_int = 2;
    const PATTERN_FULL: c_int = 3;
    const TOKEN: c_int = 0;

    /// The regression guard for the bug this function's doc comment describes:
    /// `WORD` is a *pattern* source, and dropping it makes a lazy grammar
    /// unarmable. Qwen3.5-0.8B's only trigger is exactly this shape.
    #[test]
    fn a_word_trigger_becomes_an_escaped_pattern() {
        let (patterns, tokens) =
            grammar_triggers_to_sampler_inputs(&[trigger(WORD, "<tool_call>\n", -1)])
                .expect("a WORD trigger is valid");
        assert_eq!(patterns, vec!["<tool_call>\n".to_string()]);
        assert!(tokens.is_empty());
    }

    /// The escaping half. `std::regex` metacharacters in a literal trigger word
    /// would otherwise match the wrong thing, or fail to compile at all.
    #[test]
    fn a_word_triggers_regex_metacharacters_are_escaped() {
        let (patterns, _) =
            grammar_triggers_to_sampler_inputs(&[trigger(WORD, "[TOOL_CALLS]", -1)])
                .expect("valid");
        assert_eq!(patterns, vec![r"\[TOOL_CALLS\]".to_string()]);

        // Every character `common.cpp:502`'s regex_escape covers.
        assert_eq!(regex_escape(r".^$|()*+?[]{}\"), r"\.\^\$\|\(\)\*\+\?\[\]\{\}\\");
        // ...and nothing else. `/`, `-`, `<`, `>` and `\n` are not special.
        assert_eq!(regex_escape("a/b-c<d>\n"), "a/b-c<d>\n");
    }

    #[test]
    fn a_pattern_trigger_is_passed_through_verbatim() {
        let (patterns, _) =
            grammar_triggers_to_sampler_inputs(&[trigger(PATTERN, r"<tool_call>\s*", -1)])
                .expect("valid");
        assert_eq!(patterns, vec![r"<tool_call>\s*".to_string()]);
    }

    /// `PatternFull` means "the whole output so far must match"; the sampler
    /// only expresses that with explicit anchors, so passing it raw turns a
    /// full match into a substring match that fires far too eagerly.
    #[test]
    fn a_pattern_full_trigger_is_anchored() {
        let (patterns, _) =
            grammar_triggers_to_sampler_inputs(&[trigger(PATTERN_FULL, "abc", -1)])
                .expect("valid");
        assert_eq!(patterns, vec!["^abc$".to_string()]);

        // Already-anchored ends are not doubled, and an empty pattern anchors
        // to the empty string — both matching sampling.cpp:222-233.
        assert_eq!(anchor_pattern("^abc"), "^abc$");
        assert_eq!(anchor_pattern("abc$"), "^abc$");
        assert_eq!(anchor_pattern("^abc$"), "^abc$");
        assert_eq!(anchor_pattern(""), "^$");
    }

    #[test]
    fn a_token_trigger_goes_to_the_token_list_not_the_patterns() {
        let (patterns, tokens) =
            grammar_triggers_to_sampler_inputs(&[trigger(TOKEN, "", 12345)]).expect("valid");
        assert!(patterns.is_empty());
        assert_eq!(tokens, vec![LlamaToken(12345)]);
    }

    /// All four types at once, in one trigger set — the shape a real template
    /// can produce, and the case a "filter for the ones I recognise"
    /// implementation silently gets wrong.
    #[test]
    fn every_trigger_type_reaches_the_sampler() {
        let (patterns, tokens) = grammar_triggers_to_sampler_inputs(&[
            trigger(WORD, "[TOOL_CALLS]", -1),
            trigger(PATTERN, r"<tool>\s*", -1),
            trigger(PATTERN_FULL, "only-this", -1),
            trigger(TOKEN, "", 7),
        ])
        .expect("valid");
        assert_eq!(
            patterns,
            vec![
                r"\[TOOL_CALLS\]".to_string(),
                r"<tool>\s*".to_string(),
                "^only-this$".to_string(),
            ],
            "three of the four trigger types are pattern sources",
        );
        assert_eq!(tokens, vec![LlamaToken(7)]);
    }

    /// Skipping an unknown type is how the original bug behaved. Upstream
    /// `GGML_ASSERT`s here; an error is the gentler equivalent and is still
    /// loud.
    #[test]
    fn an_unknown_trigger_type_is_an_error_not_a_skip() {
        let err = grammar_triggers_to_sampler_inputs(&[trigger(99, "x", -1)])
            .expect_err("an unknown trigger type must not be silently dropped");
        assert!(err.to_string().contains("unknown grammar trigger type 99"), "{err}");
    }

    fn diff(reasoning: &str, content: &str) -> ChatMsgDiff {
        ChatMsgDiff {
            reasoning_content_delta: reasoning.into(),
            content_delta: content.into(),
        }
    }

    #[test]
    fn a_content_delta_becomes_a_text_delta() {
        let events = chat_delta_to_events(&diff("", "hello"));
        assert_eq!(events.len(), 1);
        assert!(matches!(&events[0], LlmEvent::TextDelta { text } if text == "hello"));
    }

    #[test]
    fn a_reasoning_delta_becomes_a_thinking_delta() {
        let events = chat_delta_to_events(&diff("hmm", ""));
        assert_eq!(events.len(), 1);
        assert!(matches!(&events[0], LlmEvent::ThinkingDelta { text } if text == "hmm"));
    }

    /// A diff with both text channels empty produces nothing. That is also
    /// exactly what a tool-call-fragment diff looks like from here: the shim
    /// serializes `tool_call_index`/`tool_call_delta`, this side deliberately
    /// does not mirror them (see `ChatMsgDiff`), and `LlmEvent::ToolCall` could
    /// not carry a partial `argsJson` anyway. Tool calls are emitted once, from
    /// the settled message, by `tool_calls_to_events`.
    #[test]
    fn a_delta_with_no_text_produces_no_events() {
        assert!(chat_delta_to_events(&diff("", "")).is_empty());
    }

    #[test]
    fn tool_calls_get_ids_and_never_an_empty_args_json() {
        let msg = ChatMsg {
            tool_calls: vec![
                ChatToolCall { name: "a".into(), arguments: String::new(), id: String::new() },
                ChatToolCall {
                    name: "b".into(),
                    arguments: r#"{"x":1}"#.into(),
                    id: "given".into(),
                },
            ],
            ..Default::default()
        };
        let events = tool_calls_to_events(&msg, "req-1");
        assert_eq!(events.len(), 2);
        match &events[0] {
            LlmEvent::ToolCall { id, name, args_json } => {
                assert_eq!(id, "req-1-tool-0", "an id must be synthesised when the model gives none");
                assert_eq!(name, "a");
                assert_eq!(args_json, "{}", "an empty args string is not parseable JSON");
            }
            other => panic!("expected a tool call, got {other:?}"),
        }
        match &events[1] {
            LlmEvent::ToolCall { id, args_json, .. } => {
                assert_eq!(id, "given", "a model-supplied id must be preserved");
                assert_eq!(args_json, r#"{"x":1}"#);
            }
            other => panic!("expected a tool call, got {other:?}"),
        }
    }
}
