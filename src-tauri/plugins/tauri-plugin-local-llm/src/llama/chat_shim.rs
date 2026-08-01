//! Rust side of the `common_chat_*` C++ shim: the `extern "C"` declarations,
//! the serde mirrors of the JSON shapes `shim/chat_shim.h` documents, and the
//! RAII wrappers that make the ownership rules unmissable.
//!
//! Read `shim/chat_shim.h` first — it is the contract file, and the JSON shapes
//! below are field-for-field mirrors of the C++ structs named there.
//!
//! Everything here is marshalling. The interesting behaviour (which template
//! variant is chosen, which PEG parser is generated, how a tool call is spelled
//! for this model family) stays upstream's problem, which is the entire point
//! of routing through `common_chat_*` rather than hand-rolling per-family
//! prompt syntax.

use std::collections::BTreeMap;
use std::ffi::{CStr, CString};
use std::os::raw::{c_char, c_int, c_void};
use std::sync::OnceLock;

use llama_cpp_2::model::LlamaModel;
use serde::{Deserialize, Serialize};

use super::Error;

/// Mirrors the `PIDROID_CHAT_*` codes in `shim/chat_shim.h`.
const OK: c_int = 0;
const ERR_PARSE: c_int = 2;

extern "C" {
    /// See `shim/chat_shim.h`. Returns 2 on success, negative on failure.
    fn pidroid_chat_smoke() -> c_int;

    fn pidroid_chat_templates_init(
        model: *const c_void,
        template_override: *const c_char,
        out_tmpls: *mut *mut c_void,
        out_err: *mut *mut c_char,
    ) -> c_int;

    fn pidroid_chat_templates_free(tmpls: *mut c_void);

    fn pidroid_chat_templates_apply(
        tmpls: *const c_void,
        inputs_json: *const c_char,
        out_result_json: *mut *mut c_char,
        out_err: *mut *mut c_char,
    ) -> c_int;

    fn pidroid_chat_parse(
        input: *const c_char,
        is_partial: bool,
        chat_format: c_int,
        parse_tool_calls: bool,
        parser_data: *const c_char,
        generation_prompt: *const c_char,
        out_msg_json: *mut *mut c_char,
        out_err: *mut *mut c_char,
    ) -> c_int;

    fn pidroid_chat_compute_diffs(
        prev_msg_json: *const c_char,
        new_msg_json: *const c_char,
        out_diffs_json: *mut *mut c_char,
        out_err: *mut *mut c_char,
    ) -> c_int;

    fn pidroid_chat_string_free(ptr: *mut c_char);
}

// ---------------------------------------------------------------------------
// JSON mirrors. Field names are the C++ field names verbatim (snake_case, serde
// default) so the two sides can be diffed by eye against `chat.h`.
// ---------------------------------------------------------------------------

/// `common_chat_msg` (chat.h:79). Round-trips losslessly: this exact struct is
/// both `pidroid_chat_parse`'s output and `pidroid_chat_compute_diffs`'s input,
/// and any field lost in between would make the streaming diff invent deltas.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatMsg {
    #[serde(default)]
    pub role: String,
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub content_parts: Vec<ChatContentPart>,
    #[serde(default)]
    pub tool_calls: Vec<ChatToolCall>,
    #[serde(default)]
    pub reasoning_content: String,
    #[serde(default)]
    pub tool_name: String,
    #[serde(default)]
    pub tool_call_id: String,
}

/// `common_chat_msg_content_part` (chat.h:37).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatContentPart {
    #[serde(rename = "type")]
    pub part_type: String,
    pub text: String,
}

/// `common_chat_tool_call` (chat.h:28).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatToolCall {
    #[serde(default)]
    pub name: String,
    /// A JSON *string*, not an object — that is upstream's own representation
    /// and also exactly what `LlmEvent::ToolCall::args_json` wants.
    #[serde(default)]
    pub arguments: String,
    #[serde(default)]
    pub id: String,
}

/// `common_chat_tool` (chat.h:152).
#[derive(Debug, Clone, Default, Serialize)]
pub struct ChatTool {
    pub name: String,
    pub description: String,
    /// The tool's JSON-Schema, as text.
    pub parameters: String,
}

/// `common_chat_templates_inputs` (chat.h:180). Only the fields we actually
/// drive are mirrored; the shim leaves the rest at their C++ defaults, and
/// `Default` here matches those defaults so an omitted field never means
/// something different from an omitted C++ initialiser.
#[derive(Debug, Clone, Serialize)]
pub struct ChatTemplateInputs {
    pub messages: Vec<ChatMsg>,
    pub tools: Vec<ChatTool>,
    /// "auto" | "required" | "none". Empty leaves upstream's default (auto).
    pub tool_choice: String,
    pub json_schema: String,
    pub grammar: String,
    pub add_generation_prompt: bool,
    pub parallel_tool_calls: bool,
    /// "none" | "auto" | "deepseek" | "deepseek-legacy", per
    /// `common_reasoning_format_from_name`. Anything but "none" makes the
    /// generated parser split reasoning into `ChatMsg::reasoning_content`
    /// instead of leaving it inline in `content`. See the long comment at the
    /// matching line in `shim/chat_shim.cpp` — this is decided here, at apply
    /// time, and cannot be changed at parse time.
    pub reasoning_format: String,
    pub enable_thinking: bool,
    /// Values are pre-serialized JSON *text* (`chat.cpp` does `json::parse` on
    /// them), so a string value must arrive already quoted.
    pub chat_template_kwargs: BTreeMap<String, String>,
    pub add_bos: bool,
    pub add_eos: bool,
}

impl Default for ChatTemplateInputs {
    fn default() -> Self {
        Self {
            messages: Vec::new(),
            tools: Vec::new(),
            tool_choice: String::new(),
            json_schema: String::new(),
            grammar: String::new(),
            add_generation_prompt: true,
            parallel_tool_calls: false,
            reasoning_format: String::new(),
            enable_thinking: true,
            chat_template_kwargs: BTreeMap::new(),
            add_bos: false,
            add_eos: false,
        }
    }
}

/// `common_chat_params` (chat.h:198) — what one rendered turn produced.
///
/// Only the fields we consume are mirrored. The shim also emits
/// `supports_thinking`, `thinking_start_tag`, `thinking_end_tag` and
/// `preserved_tokens` (they are part of the documented result shape in
/// `shim/chat_shim.h`); serde ignores unknown keys, so adding one here later
/// costs a line and nothing else.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct ChatTemplateResult {
    /// The rendered prompt. Already carries BOS if the vocab asks for one
    /// (`common_chat_templates_init` sets `add_bos` off the vocab), so it must
    /// be tokenized with `AddBos::Never`.
    pub prompt: String,
    pub grammar: String,
    pub grammar_lazy: bool,
    /// The assistant-turn prefix the template emitted. `common_chat_peg_parse`
    /// prepends it to the input before parsing, so it must be passed back
    /// alongside `parser`.
    pub generation_prompt: String,
    /// `common_chat_format` as an int.
    pub format: c_int,
    pub grammar_triggers: Vec<GrammarTrigger>,
    pub additional_stops: Vec<String>,
    /// The serialized PEG arena (`common_peg_arena::save()`).
    ///
    /// **Do not drop this on the floor.** It is the one field whose loss
    /// degrades silently: `common_chat_parse` with an empty arena substitutes a
    /// pure-content parser and returns the whole turn as text, with no error of
    /// any kind and no tool calls, ever. Decision doc §7 trap T5-D landmine 2.
    pub parser: String,
}

/// `common_grammar_trigger` (common.h:138).
#[derive(Debug, Clone, Deserialize)]
pub struct GrammarTrigger {
    #[serde(rename = "type")]
    pub trigger_type: c_int,
    pub value: String,
    /// `LLAMA_TOKEN_NULL` (-1) when the trigger is not a token trigger.
    pub token: i32,
}

/// `common_grammar_trigger_type` (common.h:131). Mirrored as our own enum
/// because the crate no longer exposes one — the values come off our result
/// JSON, not off a crate type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GrammarTriggerType {
    Token,
    Word,
    Pattern,
    PatternFull,
}

impl GrammarTriggerType {
    pub fn from_raw(value: c_int) -> Option<Self> {
        match value {
            0 => Some(Self::Token),
            1 => Some(Self::Word),
            2 => Some(Self::Pattern),
            3 => Some(Self::PatternFull),
            _ => None,
        }
    }
}

/// `common_chat_msg_diff` (chat.h:126), serialized by hand on the C++ side
/// because `common_chat_msg_diff_to_json_oaicompat` no longer exists in
/// `common` (decision doc §7 trap T5-D landmine 1).
///
/// The shim serializes all four fields; only the two text deltas are mirrored
/// here. `tool_call_index`/`tool_call_delta` are deliberately not consumed:
/// they carry an argument *fragment*, and `LlmEvent::ToolCall` can only express
/// a complete `argsJson`, so tool calls are emitted once from the settled
/// message instead (see the emit site in `generate.rs`).
#[derive(Debug, Clone, Default, Deserialize)]
pub struct ChatMsgDiff {
    #[serde(default)]
    pub reasoning_content_delta: String,
    #[serde(default)]
    pub content_delta: String,
}

// ---------------------------------------------------------------------------
// RAII wrappers.
// ---------------------------------------------------------------------------

/// A `char *` the shim allocated with `malloc`. Freeing goes through the one
/// function the C++ side exposes, so nothing on this side has to know which
/// allocator ran.
struct ShimString(*mut c_char);

impl ShimString {
    /// Adopts an out-param, or `None` if the shim left it NULL.
    fn adopt(ptr: *mut c_char) -> Option<Self> {
        if ptr.is_null() {
            None
        } else {
            Some(Self(ptr))
        }
    }

    fn to_string_lossy(&self) -> String {
        // SAFETY: the pointer came from `dup_str`, which always writes a NUL
        // terminator, and this type owns it until `Drop`.
        unsafe { CStr::from_ptr(self.0) }.to_string_lossy().into_owned()
    }
}

impl Drop for ShimString {
    fn drop(&mut self) {
        // SAFETY: adopted from a shim out-param, freed exactly once.
        unsafe { pidroid_chat_string_free(self.0) };
    }
}

/// Reads an `out_err` out-param into a message, defaulting when the shim could
/// not even allocate one.
fn take_err(err: *mut c_char) -> String {
    ShimString::adopt(err)
        .map(|s| s.to_string_lossy())
        .unwrap_or_else(|| "the chat shim reported a failure with no message".to_string())
}

/// The parsed chat templates for one loaded model.
///
/// Built once per model rather than per turn: `common_chat_templates_init` lexes
/// and parses the Jinja source, which is not cheap, and the result is immutable.
pub struct ChatTemplates {
    ptr: *mut c_void,
}

// SAFETY: the handle is an opaque `common_chat_templates *` that is only ever
// read after construction — `common_chat_templates_apply` takes it by
// `const *` and keeps all its scratch state in locals. The engine holds it in
// an `Arc` and clones that into the decode thread, which is what needs `Sync`.
unsafe impl Send for ChatTemplates {}
unsafe impl Sync for ChatTemplates {}

impl ChatTemplates {
    /// Parses the model's own chat template(s).
    ///
    /// # The model pointer, and why this is a pointer cast
    ///
    /// `pidroid_chat_templates_init` needs the raw `llama_model *`, and
    /// `LlamaModel` keeps its `NonNull<llama_model>` in a `pub(crate)` field
    /// (`llama-cpp-2-0.1.153/src/model.rs:30`) with no public accessor. The
    /// type is `#[repr(transparent)]` over exactly that pointer (`model.rs:27`)
    /// and `llama-cpp-sys-2` is already a direct dependency, so reading the
    /// pointer back out is well-defined.
    ///
    /// The tempting alternative — pass `model = nullptr` plus the template
    /// source as a string — compiles, runs, and **silently** loses the vocab's
    /// BOS/EOS tokens, because `common_chat_templates_init` only reads them off
    /// the vocab when `model` is non-null. Templates that interpolate
    /// `bos_token`/`eos_token` then render them as empty strings and every
    /// prompt is subtly wrong with nothing reporting it. Hence the cast rather
    /// than the fallback.
    pub fn new(model: &LlamaModel) -> Result<Self, Error> {
        // SAFETY: `LlamaModel` is `#[repr(transparent)]` over
        // `NonNull<llama_cpp_sys_2::llama_model>`, so its single field occupies
        // the whole struct and this read yields that pointer. The borrow keeps
        // the model alive for the duration of the call, and the returned handle
        // does not retain it (chat.cpp copies the template source and the
        // BOS/EOS strings out of the vocab during `init`).
        let model_ptr: *const c_void =
            unsafe { *(model as *const LlamaModel as *const *const c_void) };
        Self::init(model_ptr, None)
    }

    /// Model-free construction from an explicit template source.
    ///
    /// Test-only, and deliberately not reachable from the engine: without a
    /// model there is no vocab, so BOS/EOS interpolate as empty strings. That
    /// does not matter when the assertions are about the JSON round trip and
    /// the PEG arena rather than about the exact prompt bytes.
    #[cfg(test)]
    pub fn for_tests(template_src: &str) -> Result<Self, Error> {
        Self::init(std::ptr::null(), Some(template_src))
    }

    fn init(model: *const c_void, template_override: Option<&str>) -> Result<Self, Error> {
        let override_c = template_override.map(to_cstring).transpose()?;
        let mut ptr: *mut c_void = std::ptr::null_mut();
        let mut err: *mut c_char = std::ptr::null_mut();
        // SAFETY: `override_c` outlives the call; both out-params are valid
        // writable locals; the C++ side catches every exception.
        let rc = unsafe {
            pidroid_chat_templates_init(
                model,
                override_c.as_ref().map_or(std::ptr::null(), |s| s.as_ptr()),
                &mut ptr,
                &mut err,
            )
        };
        if rc != OK || ptr.is_null() {
            return Err(Error::Llama {
                op: "Failed to initialize the chat template",
                message: take_err(err),
            });
        }
        Ok(Self { ptr })
    }

    /// Renders one turn: messages + tools in, prompt + grammar + PEG arena out.
    pub fn apply(&self, inputs: &ChatTemplateInputs) -> Result<ChatTemplateResult, Error> {
        let inputs_json = to_cstring(&serde_json::to_string(inputs).map_err(|e| Error::Llama {
            op: "Failed to serialize chat template inputs",
            message: e.to_string(),
        })?)?;
        let mut out: *mut c_char = std::ptr::null_mut();
        let mut err: *mut c_char = std::ptr::null_mut();
        // SAFETY: `self.ptr` is a live handle by construction; `inputs_json`
        // outlives the call; both out-params are valid writable locals.
        let rc = unsafe {
            pidroid_chat_templates_apply(self.ptr, inputs_json.as_ptr(), &mut out, &mut err)
        };
        let out = ShimString::adopt(out);
        if rc != OK {
            return Err(Error::Llama {
                op: "Failed to apply the chat template",
                message: take_err(err),
            });
        }
        let json = out.ok_or_else(|| Error::Llama {
            op: "Failed to apply the chat template",
            message: "the shim reported success but returned no result".into(),
        })?;
        serde_json::from_str(&json.to_string_lossy()).map_err(|e| Error::Llama {
            op: "Failed to read the chat template result",
            message: e.to_string(),
        })
    }
}

impl Drop for ChatTemplates {
    fn drop(&mut self) {
        // SAFETY: constructed by `init`, freed exactly once.
        unsafe { pidroid_chat_templates_free(self.ptr) };
    }
}

/// What one `parse` call produced.
#[derive(Debug)]
pub enum ParseOutcome {
    Parsed(ChatMsg),
    /// The text does not parse *yet*. Normal mid-stream: `common_chat_peg_parse`
    /// throws when the input matches nothing and no partial AST was captured,
    /// which is the state of the first few tokens of most turns. The caller
    /// keeps its previous message and carries on rather than failing the turn.
    NotParseable(String),
}

/// Text -> structured message.
///
/// `parser_data` must be `ChatTemplateResult::parser` from the same turn's
/// `apply`. Passing an empty arena is not an error and produces no warning —
/// it just makes every parse return content-only, which is why this parameter
/// is not `Option`-shaped anywhere above.
pub fn parse(
    input: &str,
    is_partial: bool,
    chat_format: c_int,
    parse_tool_calls: bool,
    parser_data: &str,
    generation_prompt: &str,
) -> Result<ParseOutcome, Error> {
    let input_c = to_cstring(input)?;
    let parser_c = to_cstring(parser_data)?;
    let prompt_c = to_cstring(generation_prompt)?;
    let mut out: *mut c_char = std::ptr::null_mut();
    let mut err: *mut c_char = std::ptr::null_mut();
    // SAFETY: every input string outlives the call; both out-params are valid
    // writable locals; the C++ side catches every exception.
    let rc = unsafe {
        pidroid_chat_parse(
            input_c.as_ptr(),
            is_partial,
            chat_format,
            parse_tool_calls,
            parser_c.as_ptr(),
            prompt_c.as_ptr(),
            &mut out,
            &mut err,
        )
    };
    let out = ShimString::adopt(out);
    if rc == ERR_PARSE {
        return Ok(ParseOutcome::NotParseable(take_err(err)));
    }
    if rc != OK {
        return Err(Error::Llama { op: "Failed to parse the model output", message: take_err(err) });
    }
    let json = out.ok_or_else(|| Error::Llama {
        op: "Failed to parse the model output",
        message: "the shim reported success but returned no message".into(),
    })?;
    serde_json::from_str(&json.to_string_lossy())
        .map(ParseOutcome::Parsed)
        .map_err(|e| Error::Llama { op: "Failed to read the parsed message", message: e.to_string() })
}

/// Streaming deltas between two consecutive parses of the same turn.
pub fn compute_diffs(prev: &ChatMsg, next: &ChatMsg) -> Result<Vec<ChatMsgDiff>, Error> {
    let serialize = |msg: &ChatMsg| {
        serde_json::to_string(msg).map_err(|e| Error::Llama {
            op: "Failed to serialize a chat message",
            message: e.to_string(),
        })
    };
    let prev_c = to_cstring(&serialize(prev)?)?;
    let next_c = to_cstring(&serialize(next)?)?;
    let mut out: *mut c_char = std::ptr::null_mut();
    let mut err: *mut c_char = std::ptr::null_mut();
    // SAFETY: both inputs outlive the call; both out-params are valid writable
    // locals; the C++ side catches every exception.
    let rc =
        unsafe { pidroid_chat_compute_diffs(prev_c.as_ptr(), next_c.as_ptr(), &mut out, &mut err) };
    let out = ShimString::adopt(out);
    if rc != OK {
        return Err(Error::Llama {
            op: "Failed to diff the streamed message",
            message: take_err(err),
        });
    }
    let json = out.ok_or_else(|| Error::Llama {
        op: "Failed to diff the streamed message",
        message: "the shim reported success but returned no diffs".into(),
    })?;
    serde_json::from_str(&json.to_string_lossy()).map_err(|e| Error::Llama {
        op: "Failed to read the streamed diffs",
        message: e.to_string(),
    })
}

/// Interior NULs cannot cross a C string boundary. Model output is arbitrary
/// bytes, so this is a real (if rare) case rather than a formality.
fn to_cstring(value: &str) -> Result<CString, Error> {
    CString::new(value).map_err(|_| {
        Error::InvalidInput("text passed to the chat shim contains an interior NUL byte".into())
    })
}

/// Runs the shim's render-with-tools -> parse round trip once per process.
///
/// # Why this is called from a real code path, not just a test
///
/// `libpidroid_lib.so` is a **cdylib**, and rustc passes no `-Wl,--no-undefined`
/// for cdylibs. If nothing in this crate referenced `llama_cpp_2`, rustc would
/// drop the `llama-cpp-2`/`llama-cpp-sys-2` rlibs from the cdylib link line and
/// with them the `cargo:rustc-link-lib=static=llama-common` flag the sys build
/// script emits — the link would succeed **silently** with every `common_chat_*`
/// symbol undefined, and the failure would surface only as a `dlopen` error on
/// device, at model-load time, far from its cause. The Task 4 spike produced
/// exactly that: a 487 KB `.so` with four undefined symbols and exit status 0,
/// where the correct build is 4.88 MB with zero.
///
/// Two defences, both required (decision doc §7, trap T5-A):
///
/// 1. `scripts/check-llama-shim-symbols.sh` asserts the built `.so` has zero
///    undefined `common_chat_*`. It runs automatically after every
///    `npm run test:android:build` / `npm run build:apk` via the npm `post*`
///    hooks, which is also how CI's `apk-build` job picks it up.
/// 2. This function, called from `LlamaCppEngine::load`, is the runtime half:
///    it makes the reference real (so the archive member is genuinely linked,
///    and the symbol check above is not vacuous) and turns a broken link into a
///    clear "chat shim self-check" error at load time rather than a mystery
///    crash later.
///
/// Cost is one chatml render, paid once per process and memoised below.
pub(crate) fn verify_linkage() -> Result<(), Error> {
    static RESULT: OnceLock<Result<(), String>> = OnceLock::new();

    RESULT
        .get_or_init(|| {
            // SAFETY: no arguments, no pointers; the C++ side catches every
            // exception and returns a code, so nothing unwinds across the
            // boundary.
            let rc = unsafe { pidroid_chat_smoke() };
            if rc == 2 {
                Ok(())
            } else {
                Err(format!(
                    "pidroid_chat_smoke returned {rc} (expected 2). The common_chat_* shim is \
                     linked but not working; see shim/chat_shim.cpp"
                ))
            }
        })
        .clone()
        .map_err(|message| Error::Llama { op: "chat shim self-check", message })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The host half of trap T5-A: proves the shim compiled, linked, and that
    /// `common_chat_templates_init` -> `templates_apply` (with a tool) ->
    /// `common_chat_parse` actually run. The Android half is
    /// `scripts/check-llama-shim-symbols.sh`.
    #[test]
    fn chat_shim_links_and_round_trips() {
        verify_linkage().expect("the common_chat_* shim must link and run");
    }

    fn user(text: &str) -> ChatMsg {
        ChatMsg { role: "user".into(), content: text.into(), ..Default::default() }
    }

    fn weather_tool() -> ChatTool {
        ChatTool {
            name: "get_weather".into(),
            description: "get the weather".into(),
            parameters:
                r#"{"type":"object","properties":{"city":{"type":"string"}},"required":["city"]}"#
                    .into(),
        }
    }

    fn apply_with_tools() -> ChatTemplateResult {
        let tmpls = ChatTemplates::for_tests("chatml").expect("chatml is a built-in template");
        tmpls
            .apply(&ChatTemplateInputs {
                messages: vec![user("what is the weather in Paris?")],
                tools: vec![weather_tool()],
                reasoning_format: "auto".into(),
                ..Default::default()
            })
            .expect("chatml + one tool must render")
    }

    /// The whole reason this shim exists: 0.1.153's `apply_chat_template` has
    /// no parameter a tool list could travel through, so a rendered prompt that
    /// does not mention the tool means tools never reached the model.
    ///
    /// Rendered against a purpose-built template rather than `chatml`, because
    /// plain chatml has no tools section at all — it is one of the templates
    /// chat.cpp warns about ("supports tool calls but does not natively
    /// describe tools"), so a chatml prompt legitimately never names the tool
    /// and would make this assertion vacuous. `tools` arrives in the Jinja
    /// context in OpenAI shape (`common_chat_tools_to_json_oaicompat`), hence
    /// `tool.function.name`.
    #[test]
    fn tools_reach_the_rendered_prompt() {
        const TEMPLATE: &str = "\
{%- for tool in tools %}TOOL:{{ tool.function.name }}:{{ tool.function.description }}
{% endfor %}\
{%- for message in messages %}{{ message.role }}: {{ message.content }}
{% endfor %}";
        let tmpls = ChatTemplates::for_tests(TEMPLATE).expect("the fixture template must parse");
        let applied = tmpls
            .apply(&ChatTemplateInputs {
                messages: vec![user("what is the weather in Paris?")],
                tools: vec![weather_tool()],
                ..Default::default()
            })
            .expect("the fixture template + one tool must render");

        assert!(
            applied.prompt.contains("TOOL:get_weather:get the weather"),
            "the tool declaration never reached the prompt:\n{}",
            applied.prompt
        );
    }

    /// LANDMINE 2 (decision doc §7 T5-D), guarded at the apply end: if
    /// `common_chat_params::parser` is not carried out through the result JSON
    /// there is nothing to hand back to `parse`, and every parse afterwards
    /// silently degrades to content-only.
    #[test]
    fn apply_returns_a_non_empty_peg_arena_when_tools_are_declared() {
        let applied = apply_with_tools();
        assert!(
            !applied.parser.is_empty(),
            "no PEG arena came back from templates_apply — tool-call parsing cannot work \
             without it, and its absence produces no error of any kind"
        );
        assert!(
            applied.format != 0,
            "chat_format is CONTENT_ONLY ({}) for a tools request; the autoparser did not run",
            applied.format
        );
    }

    /// Gemma 4 delimits its thinking with `<|channel>thought … <channel|>`, not
    /// `<think>` — verified from the real chat template in
    /// docs/superpowers/decisions/2026-08-01-llama-cpp-model-catalog.md §4,
    /// which counted ZERO `<think>` tags in it.
    ///
    /// That fact carried a warning on the LiteRT-LM catalog entries: the TS
    /// `response-text-scanner.ts` only knows the `<think>`/`<thinking>`
    /// families, so a Gemma model's chain of thought renders as ordinary answer
    /// text. Fix round 1 of the Task 11 review asked whether the same warning
    /// applies to the new `runtime: "llama-cpp"` Gemma entries. **It does not**,
    /// and this test is why: on this path the reasoning never reaches the
    /// scanner, because llama.cpp's own Gemma 4 parser has already split it out.
    ///
    /// `common_chat_params_init_gemma4` (`common/chat.cpp`) sets
    /// `supports_thinking`, `thinking_start_tag = "<|channel>thought"`,
    /// `thinking_end_tag = "<channel|>"`, and — when `reasoning_format` is
    /// anything but `none`, which `generate.rs` guarantees by always sending
    /// "auto" — wraps the thought rule in `p.reasoning(...)` so it lands in
    /// `reasoning_content` rather than `content`. `generate.rs` then turns
    /// `reasoning_content_delta` into `LlmEvent::ThinkingDelta`, which
    /// `event-adapter.ts` handles directly, bypassing the scanner entirely.
    ///
    /// Driven through a synthetic template rather than a real 2.9 GB Gemma 4
    /// GGUF: chat.cpp's Gemma 4 detection is a substring test for the literal
    /// `'<|tool_call>call:'` in the template source (`chat.cpp`'s "Gemma4 format
    /// detection"), so including it routes `apply` to the same
    /// `common_chat_params_init_gemma4` a real artifact would reach.
    ///
    /// # How this knows it really got the Gemma 4 parser
    ///
    /// Not by naming the format: `common_chat_format`'s discriminant is an
    /// unstable C++ enum and the shim exposes no name for it, so an
    /// `assert_eq!(format, 3)` would be a magic number and a probe that reused
    /// the same marker would just be asserting the fixture classifies like
    /// itself. Instead this uses a CONTROL: the identical template with the
    /// marker REMOVED must classify differently AND must leave the `<|channel>`
    /// block in the answer text. Two templates that differ only by chat.cpp's
    /// documented Gemma 4 trigger, behaving differently in exactly the way the
    /// Gemma 4 parser is specified to behave, is the claim being made.
    ///
    /// What it does NOT prove: that the shipped GGUF's own embedded template is
    /// classified as Gemma 4 on a device. That needs a real load — see the
    /// residual note on the catalog entries.
    #[test]
    fn gemma4s_channel_thinking_is_extracted_as_reasoning_not_answer_text() {
        // The body is identical in both; only the marker line differs. The
        // `{#- OpenAI Chat Completions:` text also suppresses chat.cpp's
        // "outdated gemma4 template" compatibility path, so this exercises the
        // current one.
        const BODY: &str = "\
{%- for message in messages %}<|turn>{{ message.role }}
{{ message.content }}<turn|>
{% endfor %}<|turn>model
";
        const GEMMA4_MARKER: &str = "{#- OpenAI Chat Completions: '<|tool_call>call:' -#}\n";
        const TURN: &str =
            "<|channel>thought\nShort wavelengths scatter more.<channel|>Rayleigh scattering.";

        let apply = |template: &str| {
            ChatTemplates::for_tests(template)
                .expect("the fixture template must parse")
                .apply(&ChatTemplateInputs {
                    messages: vec![user("why is the sky blue?")],
                    // Exactly what generate.rs sends, unconditionally.
                    reasoning_format: "auto".into(),
                    ..Default::default()
                })
                .expect("the fixture template must render")
        };

        let applied = apply(&format!("{GEMMA4_MARKER}{BODY}"));
        let control = apply(BODY);
        assert_ne!(
            applied.format, control.format,
            "the marker did not change the chat format, so `applied` is not going through the \
             Gemma 4 parser and this test would prove nothing (both were {})",
            applied.format,
        );

        let parsed = parse(
            TURN,
            false,
            applied.format,
            true,
            &applied.parser,
            &applied.generation_prompt,
        )
        .expect("a complete gemma4 turn must parse");
        let ParseOutcome::Parsed(message) = parsed else {
            panic!("a complete gemma4 turn must parse into a message, got {parsed:?}");
        };

        assert_eq!(
            message.reasoning_content, "Short wavelengths scatter more.",
            "the <|channel>thought block did not land in reasoning_content — it would then render \
             as the assistant's answer, which is the LiteRT-LM-side bug this test exists to prove \
             does NOT apply to the llama.cpp path",
        );
        assert_eq!(
            message.content, "Rayleigh scattering.",
            "the answer text is wrong; the thinking block leaked into it or was dropped",
        );
        // The delimiters themselves must not survive into either field.
        assert!(!message.content.contains("<|channel>"), "{:?}", message.content);
        assert!(!message.content.contains("<channel|>"), "{:?}", message.content);
        assert!(!message.reasoning_content.contains("<channel|>"), "{:?}", message.reasoning_content);

        // The control: same turn, same reasoning_format, template without the
        // Gemma 4 marker. Nothing here knows what `<|channel>thought` means, so
        // the block stays in the answer — which is both what makes the
        // assertions above specific to the Gemma 4 parser, and a demonstration
        // of the LiteRT-LM-side symptom this whole question was about.
        let control_parsed = parse(
            TURN,
            false,
            control.format,
            true,
            &control.parser,
            &control.generation_prompt,
        )
        .expect("the control turn must parse");
        // Asserted unconditionally, not behind an `if let`: a control that
        // quietly failed to parse would make the comparison vacuous.
        let ParseOutcome::Parsed(control_message) = control_parsed else {
            panic!("the control turn must parse into a message, got {control_parsed:?}");
        };
        assert!(
            control_message.reasoning_content.is_empty(),
            "a non-Gemma-4 format extracted <|channel> reasoning, so the extraction proves \
             nothing about the Gemma 4 parser: {:?}",
            control_message.reasoning_content,
        );
        assert!(
            control_message.content.contains("<|channel>thought"),
            "expected the untouched thinking block in the control's answer text: {:?}",
            control_message.content,
        );
    }

    /// `compute_diffs` is fed `parse`'s own output on the next token, so the
    /// JSON round trip has to be lossless in every field or the diff invents
    /// deltas nobody generated.
    #[test]
    fn a_message_round_trips_through_the_diff_boundary_unchanged() {
        let msg = ChatMsg {
            role: "assistant".into(),
            content: "hello".into(),
            content_parts: vec![ChatContentPart { part_type: "text".into(), text: "hello".into() }],
            tool_calls: vec![ChatToolCall {
                name: "f".into(),
                arguments: r#"{"a":1}"#.into(),
                id: "call_1".into(),
            }],
            reasoning_content: "because".into(),
            tool_name: "f".into(),
            tool_call_id: "call_1".into(),
        };
        let diffs = compute_diffs(&msg, &msg).expect("diffing a message against itself");
        assert!(diffs.is_empty(), "a message differs from itself after a round trip: {diffs:?}");
    }

    /// Content and reasoning must arrive on separate diffs — that separation
    /// is what `chat_delta_to_events` turns into `TextDelta` vs
    /// `ThinkingDelta`. The tool-call fields of a diff are not mirrored (see
    /// `ChatMsgDiff`), so tool calls are covered by
    /// `the_peg_arena_is_what_turns_text_into_a_tool_call` instead.
    #[test]
    fn diffs_carry_content_and_reasoning_separately() {
        let prev = ChatMsg { role: "assistant".into(), ..Default::default() };
        let next = ChatMsg {
            role: "assistant".into(),
            content: "hi".into(),
            reasoning_content: "thinking".into(),
            tool_calls: vec![ChatToolCall {
                name: "f".into(),
                arguments: r#"{"a":1}"#.into(),
                id: "call_1".into(),
            }],
            ..Default::default()
        };
        let diffs = compute_diffs(&prev, &next).expect("diffing");
        assert!(diffs.iter().any(|d| d.reasoning_content_delta == "thinking"), "{diffs:?}");
        assert!(diffs.iter().any(|d| d.content_delta == "hi"), "{diffs:?}");
        // Separate diffs, not one carrying both: a single diff would make the
        // two channels indistinguishable downstream.
        assert!(
            !diffs
                .iter()
                .any(|d| !d.reasoning_content_delta.is_empty() && !d.content_delta.is_empty()),
            "content and reasoning arrived on one diff: {diffs:?}",
        );
    }

    /// A half-written tool call must come back as `NotParseable`, not as an
    /// error that kills the turn — that state occurs on nearly every token of
    /// nearly every streamed tool call.
    #[test]
    fn an_unparseable_partial_is_not_a_failure() {
        let applied = apply_with_tools();
        let outcome =
            parse("<tool_c", true, applied.format, true, &applied.parser, &applied.generation_prompt)
                .expect("a partial must never be a hard error");
        match outcome {
            ParseOutcome::Parsed(msg) => {
                assert!(msg.tool_calls.is_empty(), "a fragment must not yield a tool call: {msg:?}")
            }
            ParseOutcome::NotParseable(_) => {}
        }
    }

    /// Model output is arbitrary bytes; an interior NUL must be a clean error
    /// rather than a truncated C string the shim silently parses.
    #[test]
    fn an_interior_nul_is_rejected_rather_than_truncating() {
        let err = parse("a\0b", true, 0, true, "", "").expect_err("interior NUL must be rejected");
        assert!(err.to_string().contains("NUL"), "{err}");
    }
    /// A minimal template whose caps the autoparser recognises as tool-calling.
    /// `chatml` is not usable for this: chat.cpp warns that it "supports tool
    /// calls but does not natively describe tools", and its generated arena is
    /// content-only, so a chatml-based assertion about tool calls would be
    /// vacuous. `| tojson` on the arguments is load-bearing — the autoparser
    /// probes the template with an object-valued `arguments`, and rendering that
    /// without `tojson` produces invalid JSON and fails parser generation.
    const TOOLCALL_TEMPLATE: &str = r#"{%- for tool in tools %}<|tool|>{{ tool.function.name }}: {{ tool.function.description }}
{% endfor %}
{%- for message in messages %}
{%- if message.role == 'assistant' and message.tool_calls %}<|im_start|>assistant
{% for tc in message.tool_calls %}<tool_call>
{"name": "{{ tc.function.name }}", "arguments": {{ tc.function.arguments | tojson }}}
</tool_call>
{% endfor %}<|im_end|>
{% else %}<|im_start|>{{ message.role }}
{{ message.content }}<|im_end|>
{% endif %}
{%- endfor %}
{%- if add_generation_prompt %}<|im_start|>assistant
{% endif %}"#;

    /// The other end of landmine 2 (decision doc §7 T5-D), and the strongest
    /// regression guard in this file: the same text parsed with and without the
    /// arena. With it, the tool call comes back structured. Without it, the
    /// parse **succeeds** and returns the raw text as content — no exception,
    /// no error, no tool call, ever. That silence is exactly what makes the
    /// landmine dangerous, so the control half of this test matters as much as
    /// the positive half.
    #[test]
    fn the_peg_arena_is_what_turns_text_into_a_tool_call() {
        let tmpls = ChatTemplates::for_tests(TOOLCALL_TEMPLATE).expect("the fixture must parse");
        let applied = tmpls
            .apply(&ChatTemplateInputs {
                messages: vec![user("what is the weather in Paris?")],
                tools: vec![weather_tool()],
                reasoning_format: "auto".into(),
                ..Default::default()
            })
            .expect("the fixture template + one tool must render");
        assert!(!applied.parser.is_empty(), "no PEG arena came back from templates_apply");

        let generated =
            "<tool_call>\n{\"name\": \"get_weather\", \"arguments\": {\"city\": \"Paris\"}}\n</tool_call>";

        let with_arena = parse(
            generated,
            false,
            applied.format,
            true,
            &applied.parser,
            &applied.generation_prompt,
        )
        .expect("parsing with the arena must not fail");
        let msg = match with_arena {
            ParseOutcome::Parsed(msg) => msg,
            ParseOutcome::NotParseable(err) => panic!("expected a parse, got: {err}"),
        };
        assert_eq!(msg.tool_calls.len(), 1, "no tool call parsed out of {generated:?}: {msg:?}");
        assert_eq!(msg.tool_calls[0].name, "get_weather");
        assert!(
            msg.tool_calls[0].arguments.contains("Paris"),
            "arguments lost: {:?}",
            msg.tool_calls[0]
        );

        // The control: same input, empty arena. If this ever starts producing
        // tool calls, the test above has stopped proving anything.
        let without_arena =
            parse(generated, false, applied.format, true, "", &applied.generation_prompt)
                .expect("an empty arena is not an error, which is the whole problem");
        match without_arena {
            ParseOutcome::Parsed(msg) => assert!(
                msg.tool_calls.is_empty(),
                "the empty-arena control unexpectedly produced tool calls; this test no longer \
                 proves the arena is load-bearing"
            ),
            ParseOutcome::NotParseable(_) => {}
        }
    }
}
