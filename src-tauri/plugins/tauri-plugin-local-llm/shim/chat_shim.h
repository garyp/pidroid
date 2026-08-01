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
// Task 5 (this one) landed only the build plumbing plus a proof-of-linkage
// entry point. Task 6 grows it into the real surface. The planned shape, from
// the decision doc §5.3, is:
//
//     int  pidroid_chat_templates_init(const struct llama_model * model,
//                                      const char * template_override,
//                                      void ** out_tmpls, char ** out_err);
//     void pidroid_chat_templates_free(void * tmpls);
//     int  pidroid_chat_templates_apply(const void * tmpls, const char * inputs_json,
//                                       char ** out_result_json, char ** out_err);
//     int  pidroid_chat_parse(const char * input, bool is_partial, int chat_format,
//                             bool parse_tool_calls, const char * parser_data,
//                             const char * generation_prompt,
//                             char ** out_msg_json, char ** out_err);
//     int  pidroid_chat_compute_diffs(const char * prev_msg_json, const char * new_msg_json,
//                                     char ** out_diffs_json, char ** out_err);
//
// JSON string in, JSON string out — no hand-rolled C structs, which is what
// makes this roughly a third the size of the deleted `wrapper_oai.cpp`. The
// ownership rule for every `char **` out-param is already fixed by
// `pidroid_chat_string_free` below, so Task 6 does not get to invent a second
// convention.
//
// TWO LANDMINES TASK 6 MUST NOT STEP ON (decision doc §7 T5-D):
//
//  1. `common_chat_msg_diff_to_json_oaicompat` is GONE from `common` — it moved
//     into llama.cpp's `server`, which is the very change that triggered the
//     crate's removal of the API. Serialize `common_chat_msg_diff` (4 fields,
//     chat.h:131) yourself. Our wire type is `LlmEvent`, not an OpenAI SSE
//     delta, so this is arguably an improvement.
//
//  2. `common_chat_parser_params(const common_chat_params &)` (chat.h:239)
//     copies only `format` and `generation_prompt`. It does NOT carry the PEG
//     arena, which is a separate `parser` field. That arena must be round-
//     tripped as a string through `common_peg_arena::save()` / `::load()`
//     (peg-parser.h:331-332) — exactly what the deleted `wrapper_oai.cpp:474`
//     and `:556` did. Skip it and every parse silently degrades to
//     content-only: no exception, no error, just tool calls that never appear.

#ifndef PIDROID_CHAT_SHIM_H
#define PIDROID_CHAT_SHIM_H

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

// Frees a string returned through any `char **` out-param of this shim.
// Allocated with `malloc` on the C++ side so the Rust side never has to know
// which allocator ran. Unused until Task 6 adds the first out-param; declared
// now so the ownership convention is fixed before there are three of them.
void pidroid_chat_string_free(char * ptr);

#ifdef __cplusplus
}
#endif

#endif  // PIDROID_CHAT_SHIM_H
