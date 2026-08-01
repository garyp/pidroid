// C surface over llama.cpp's C++-only `common_chat_*` API.
//
// WHY THIS FILE EXISTS
//
// `llama-cpp-2` deleted its OpenAI-compat tool-calling FFI in fed596a
// (PR #1037, 2026-06-08) and upstream declined to restore it (PR #1048, closed
// unmerged). llama.cpp's own `common/chat.h` is C++-only by construction —
// every entry point takes or returns `std::string` / `std::vector` /
// `std::unique_ptr`. So anyone who wants chat templates WITH TOOLS, or tool-call
// parsing, from Rust has to carry this FFI themselves. We do.
//
// The C++ engine is still fully built: `common`'s CMake target compiles
// chat.cpp, the jinja engine, and the PEG autoparser into `libllama-common.a`,
// and `llama-cpp-sys-2`'s default `common` feature keeps that on. All we add is
// the `extern "C"` seam.
//
// See docs/superpowers/decisions/2026-08-01-llama-cpp-version-choice.md.
//
// STATE OF THIS FILE
//
// Task 5 landed the build plumbing plus the proof-of-linkage entry point.
// Task 6 grew it into the real surface, declared below, unchanged in shape
// from the decision doc §5.3 sketch.
//
// JSON string in, JSON string out — no hand-rolled C structs, which is what
// makes this roughly a third the size of the deleted `wrapper_oai.cpp`. The
// ownership rule for every `char **` out-param is fixed by
// `pidroid_chat_string_free` below and there is exactly one convention.
//
// TWO LANDMINES (decision doc §7 T5-D), both handled in chat_shim.cpp:
//
//  1. `common_chat_msg_diff_to_json_oaicompat` is GONE from `common` — it moved
//     into llama.cpp's `server`, which is the very change that triggered the
//     crate's removal of the API. `pidroid_chat_compute_diffs` serializes
//     `common_chat_msg_diff` (4 fields, chat.h:131) itself. Our wire type is
//     `LlmEvent`, not an OpenAI SSE delta, so this is arguably an improvement.
//
//  2. `common_chat_parser_params(const common_chat_params &)` (chat.h:239)
//     copies only `format` and `generation_prompt`. It does NOT carry the PEG
//     arena, which is a separate `parser` field. That arena is round-tripped
//     as a string through `common_peg_arena::save()` / `::load()`
//     (peg-parser.h:331-332) — exactly what the deleted `wrapper_oai.cpp:474`
//     and `:556` did. Skip it and every parse silently degrades to
//     content-only: no exception, no error, just tool calls that never appear.
//     `pidroid_chat_templates_apply` returns the arena as the result JSON's
//     `parser` field, and `pidroid_chat_parse` takes it back as `parser_data`.
//
// JSON SHAPES (all snake_case, mirroring the C++ field names one-for-one so
// there is no translation table to get wrong; the Rust mirror types live in
// src/llama/chat_shim.rs):
//
//   msg          {role, content, content_parts[{type,text}],
//                 tool_calls[{name,arguments,id}], reasoning_content,
//                 tool_name, tool_call_id}                       (common_chat_msg)
//   tool         {name, description, parameters}                 (common_chat_tool)
//   inputs       {messages[msg], tools[tool], tool_choice, json_schema, grammar,
//                 add_generation_prompt, use_jinja, parallel_tool_calls,
//                 reasoning_format, enable_thinking, chat_template_kwargs{},
//                 add_bos, add_eos}                (common_chat_templates_inputs)
//   result       {prompt, grammar, grammar_lazy, generation_prompt, format,
//                 supports_thinking, thinking_start_tag, thinking_end_tag,
//                 grammar_triggers[{type,value,token}], preserved_tokens[],
//                 additional_stops[], parser}                 (common_chat_params)
//   diff         {reasoning_content_delta, content_delta, tool_call_index,
//                 tool_call_delta{name,arguments,id}}      (common_chat_msg_diff)
//
// `msg` is deliberately NOT `common_chat_msg::to_json_oaicompat()`: that shape
// is lossy in both directions for our purposes (it drops `reasoning_content`
// into an OpenAI-specific slot and has no symmetric parser here), and both
// `pidroid_chat_parse`'s output and `pidroid_chat_compute_diffs`'s two inputs
// have to round-trip through it byte-for-byte or the streaming diff invents
// deltas that were never generated.
//
// `tool_call_index` is `-1` for `std::string::npos` (chat.h:133's sentinel),
// because JSON has no way to spell SIZE_MAX that survives a JS-side reader.

#ifndef PIDROID_CHAT_SHIM_H
#define PIDROID_CHAT_SHIM_H

#ifndef __cplusplus
#include <stdbool.h>
#endif

#ifdef __cplusplus
extern "C" {
#endif

// Proof of linkage, and the runtime canary for trap T5-A.
//
// Runs the full render-with-tools -> parse round trip against `common_chat_*`:
// `common_chat_templates_init` -> `common_chat_templates_apply` (with a tool in
// `inputs.tools`) -> `common_chat_parse`. Touching all three is deliberate — a
// bare `templates_init` would not prove the jinja engine, the PEG autoparser
// and nlohmann all linked too.
//
// Returns 2 on success (rendered prompt non-empty AND parsed role non-empty),
// a negative value on failure. Never throws: a C++ exception crossing the FFI
// boundary is UB, so every entry point in this file swallows into a return code.
//
// Called once per process from Rust (`llama::chat_shim::verify_linkage`). That
// call is not decoration: `libpidroid_lib.so` is a cdylib, rustc passes no
// `-Wl,--no-undefined` for cdylibs, and a link that drops the llama rlibs
// succeeds silently with `common_chat_*` undefined — surfacing only as a
// `dlopen` failure on device. A real call site keeps the shim in the link line;
// scripts/check-llama-shim-symbols.sh asserts the result.
int pidroid_chat_smoke(void);

// ---------------------------------------------------------------------------
// The real surface.
//
// Every function returns 0 on success and non-zero on failure. On failure
// `*out_err` is set to a malloc'd message (or left NULL if even the allocation
// failed) and every other out-param is left untouched. On success `*out_err` is
// set to NULL. Every `char **` out-param is owned by the caller and must be
// released with `pidroid_chat_string_free`.
//
// Distinct non-zero codes exist only where the caller has to branch:
// `pidroid_chat_parse` returns PIDROID_CHAT_ERR_PARSE for "this text does not
// parse (yet)" as opposed to PIDROID_CHAT_ERR_FAILED for a real fault, because
// mid-stream a half-written tool call legitimately fails to parse and the
// decode loop must keep going rather than abort the turn. _PARSE is therefore
// scoped to the `common_chat_parse` call itself and to nothing else: an
// out-of-range chat_format, a corrupt PEG arena or a JSON error are _FAILED,
// because the caller reacts to _PARSE by carrying on and would otherwise turn a
// real defect into a turn that silently emits nothing.
// ---------------------------------------------------------------------------

#define PIDROID_CHAT_OK          0
#define PIDROID_CHAT_ERR_FAILED  1
#define PIDROID_CHAT_ERR_PARSE   2

// Parses the model's Jinja chat template(s) once. Expensive (a full lex +
// parse), so the handle is held for the lifetime of the loaded model, not
// rebuilt per turn.
//
// `model` must be the real `llama_model *` in production. Passing NULL plus a
// template string compiles and runs, and silently loses the model's BOS/EOS
// tokens (chat.cpp's `common_chat_templates_init` only reads them off the vocab
// when `model` is non-null) — templates that interpolate `bos_token`/
// `eos_token` then render them as empty strings and the prompt is subtly wrong.
// NULL is therefore rejected outright unless `template_override` is non-empty,
// which is the model-free unit-test path (`ChatTemplates::for_tests`) and
// nothing else. `template_override` may be NULL or "" to use the model's own
// template.
int pidroid_chat_templates_init(const struct llama_model * model,
                                const char * template_override,
                                void ** out_tmpls, char ** out_err);

void pidroid_chat_templates_free(void * tmpls);

// Renders one turn. See the JSON shapes above; `inputs_json` is `inputs`,
// `*out_result_json` is `result`.
//
// This is the entry point the whole shim exists for: `LlamaModel::
// apply_chat_template` in the Rust facade has no parameter a tool list could
// travel through, so without this there is no way to put tool declarations in
// front of the model at all.
int pidroid_chat_templates_apply(const void * tmpls, const char * inputs_json,
                                 char ** out_result_json, char ** out_err);

// Text -> structured message. `parser_data` is the `parser` field from
// `pidroid_chat_templates_apply`'s result; it is NOT optional (landmine 2).
// `generation_prompt` is likewise from that result.
//
// `is_partial` should be true for every mid-stream call and false for the final
// one, which is what lets the parser settle a trailing partial tool call.
int pidroid_chat_parse(const char * input, bool is_partial, int chat_format,
                       bool parse_tool_calls, const char * parser_data,
                       const char * generation_prompt,
                       char ** out_msg_json, char ** out_err);

// Streaming deltas: previous msg JSON + new msg JSON -> array of `diff`, via
// `common_chat_msg_diff::compute_diffs` (chat.h:137).
int pidroid_chat_compute_diffs(const char * prev_msg_json, const char * new_msg_json,
                               char ** out_diffs_json, char ** out_err);

// Frees a string returned through any `char **` out-param of this shim.
// Allocated with `malloc` on the C++ side so the Rust side never has to know
// which allocator ran.
void pidroid_chat_string_free(char * ptr);

#ifdef __cplusplus
}
#endif

#endif  // PIDROID_CHAT_SHIM_H
