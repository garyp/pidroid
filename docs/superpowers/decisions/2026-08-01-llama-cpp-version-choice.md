# llama-cpp-2 version choice: current crate + our own `common_chat_*` shim

Date: 2026-08-01 · Branch: `claude/local-llm-llama-cpp` · Task 4 of the llama.cpp on-device runtime
plan (`.superpowers/sdd/2026-07-31-local-llm-llama-cpp/`). A spike — no production code landed.

---

> **AMENDED 2026-08-01 (Task 6, fix round 2).** §3, §7 T5-C and §8 assert that `n_rs_seq` makes
> Qwen3.5 KV-prefix reuse across turns possible, and flag that claim as unverified. It has now been
> measured, and it does not hold. **The verdict below is unchanged and stands on independent
> grounds** — see [§10, the amendment](#10-amendment-2026-08-01--what-task-6-measured-about-n_rs_seq),
> which is authoritative wherever it contradicts §3/§7/§8.

## Verdict

**Take the current crate (`=0.1.153` for both `llama-cpp-2` and `llama-cpp-sys-2`) and carry our own
`extern "C"` shim over `common_chat_*`.** Do **not** pin `0.1.146`.

Three independent findings, each sufficient on its own:

1. **The shim links — on both targets, in both a bin and a cdylib.** Host and
   `aarch64-linux-android` both resolved `common_chat_templates_init` /
   `common_chat_templates_apply` / `common_chat_parse` out of `libllama-common.a` from a downstream
   crate, and the host binary *ran* the full render-with-tools → parse round trip.
2. **There is no replacement API, and there will not be one.** Not in 0.1.153, not merged-but-
   unreleased on `main`, and not in upstream llama.cpp. The crate maintainers considered
   reinstating it (PR #1048) and explicitly declined. So the shim is not being chosen *over* a
   newer API — there is no newer API to choose.
3. **Pinning 0.1.146 would break a stated requirement of Task 6.** Prefix/KV reuse across turns is
   *impossible* for Qwen3.5 on 0.1.146 — `llama_memory_recurrent::seq_rm` returns `false`
   unconditionally for any partial truncation, and the hybrid wrapper propagates the failure. Two
   of the five models Task 1 locked are Qwen3.5. See §3.

Option ranking: the spec's prior ranking (**shim > pin 0.1.146 > Rust-native**) is **preserved**,
and the gap between first and second place is much wider than the spec assumed. See §4.

---

## 1. Step 0 — is there a replacement API in the current crate?

**No.** Verified first-hand, against the extracted crates and the live repos, not from the spec.

### 1.1 Nothing newer than 0.1.153 has been published

`https://crates.io/api/v1/crates/llama-cpp-2` and `.../llama-cpp-sys-2`, fetched 2026-08-01:

| crate | `max_version` = `newest_version` = `max_stable_version` | published |
|---|---|---|
| `llama-cpp-2` | **0.1.153** | 2026-07-28T16:06:59Z |
| `llama-cpp-sys-2` | **0.1.153** | 2026-07-28T16:06:56Z |

Task 1's reading stands; nothing has landed since.

### 1.2 The published 0.1.153 facade has no chat-template-with-tools and no parser

Extracted `llama-cpp-2-0.1.153.crate` and read `src/` directly.

Full module list — note the absence of `openai.rs`, which 0.1.146 has:

```
context.rs  context/{kv_cache,params,params/get_set,session}.rs  gguf/  grammar/  lib.rs
llama_backend.rs  llama_batch.rs  llguidance_sampler.rs  log.rs  model.rs  model/params*
mtmd.rs  sampling.rs  speculative.rs  timing.rs  token.rs  token/*  token_type.rs
```

`grep -rn` over that `src/`:

| pattern | hits | what they are |
|---|---|---|
| `oaicompat` | **0** | — |
| `ChatParse` | **0** | — |
| `\btool\b`/`tools` | **2** | `lib.rs:11` (a doc link to a deleted example), `llguidance_sampler.rs:77` (a code comment) |
| `chat_template` | 26 | all in `model.rs` — `LlamaChatTemplate` (`model.rs:46`), `LlamaModel::chat_template` (`model.rs:718`), `LlamaModel::apply_chat_template` (`model.rs:919`) |

The one survivor, in full (`llama-cpp-2-0.1.153/src/model.rs:919-924`):

```rust
pub fn apply_chat_template(
    &self,
    tmpl: &LlamaChatTemplate,
    chat: &[LlamaChatMessage],
    add_ass: bool,
) -> Result<String, ApplyChatTemplateError>
```

`LlamaChatMessage` is role + content. **There is no parameter through which a tool list could
travel.** The spec's claim is confirmed exactly.

### 1.3 The sys crate's C surface has no chat/tool entry point either

`llama-cpp-sys-2-0.1.153` root contains `wrapper.h`, `wrapper_common.{h,cpp}`, `wrapper_mtmd.h`,
`wrapper_utils.h`. `wrapper_oai.{h,cpp}` — present in 0.1.146 — are **gone**.

Every `extern "C"` function in `wrapper_common.h` (0.1.153), complete:

```
llama_rs_json_schema_to_grammar          llama_rs_sampler_init_grammar
llama_rs_sampler_init_grammar_lazy       llama_rs_sampler_init_grammar_lazy_patterns
llama_rs_sampler_accept                  llama_rs_fit_params
llama_rs_memory_breakdown_print          llama_rs_mtp_speculative_{init,free,begin,process,draft,accept}
llama_rs_string_free
```

Nothing touching chat templates, tools, or parsing. So it cannot be re-wrapped from the outside
via the sys crate's own FFI — which is what makes an *own* shim the question.

### 1.4 Nothing merged-but-unreleased on `main` either

`https://github.com/utilityai/llama-cpp-rs`, `main` branch, listed via the GitHub contents API on
2026-08-01:

- `llama-cpp-2/src/` — same module list as the 0.1.153 release. No `openai.rs`, no chat/tool module.
- `llama-cpp-sys-2/` — `wrapper.h`, `wrapper_common.cpp`, `wrapper_common.h`, `wrapper_mtmd.h`,
  `wrapper_utils.h`. No `wrapper_oai.*`.

The commits after `be94e483 Bump version to 0.1.153` are dependabot bumps, a GGML env-var
forwarding build fix (`9492e06d`), and llguidance TokEnv work (`de0cf47a`, `b48ce80b`). **A git
dependency on a specific rev would buy nothing.**

### 1.5 Reinstating it was proposed and rejected — this is the decisive datum

**PR #1048, "feat: reintroduce api for tool use templating"**
(`https://github.com/utilityai/llama-cpp-rs/pull/1048`), opened by `vigsterkr` 2026-06-17,
**closed unmerged** 2026-06-22.

> **AsbjornOlling** (2026-06-19): "My thinking is that the goal of llama-cpp-rs is to be 'dead
> simple, very close to raw bindings'. I think adding hundreds (or thousands) of lines of C++ is
> contrary to the goal … Handling chat templates, json parsing, tool call parsing and stuff like
> that is in my opinion best done in rust, outside of llama.cpp."

> **MarcusDunn** (2026-06-19): "I think tool calling can be handled in rust as @AsbjornOlling
> described much better than going though bindings to llama.cpp. … my instinct is not to merge
> this."

This settles the forward-looking half of the question: **the API is not coming back upstream of
us.** Anyone who wants `common_chat_*` from Rust has to carry the FFI themselves. That is exactly
what we are proposing to do, and PR #1048 is prior art we can read for the shape.

### 1.6 The removal was deliberate, not collateral — the spec is wrong about this

The spec says `fed596a`'s removal "reads as collateral rather than deprecation … no stated
rationale or replacement." That is not correct, and the correction matters because it kills any
hope of the API returning.

`fed596a43989fb0e5b9cc2471d18b6c9e41a6fc` (2026-06-08, 22 files, +33/−4281) is the squash of
**PR #1037** (`https://github.com/utilityai/llama-cpp-rs/pull/1037`, merged 2026-06-12), whose body
argues the removal at length:

> "A third approach (implemented by this PR) is to **remove all of the openai-api-compatibility
> stuff.** … It's far simpler to maintain going forward, it fits better with the scope of this
> project (to be direct low-level bindings of the libllama.a API), and it lets us remove ~1000
> lines of C++ code from this repo."

The proximate trigger is also recorded there, and it is a real constraint for our shim: upstream
llama.cpp **moved `common_chat_msg_diff_to_json_oaicompat()` out of `common` and into `server`**,
so the crate could no longer link it without building llama-server. Confirmed by grep — the symbol
is declared at `llama-cpp-sys-2-0.1.146/llama.cpp/common/chat.h:265` and has **0 hits** anywhere in
0.1.153's `common/`. Our shim must not depend on it (§5.3).

### 1.7 Upstream llama.cpp has not re-exposed a C API for `common_chat_*`

This was the one path that would have outranked our own shim, per the project owner's instruction.
It does not exist.

`https://raw.githubusercontent.com/ggml-org/llama.cpp/master/common/chat.h` (fetched 2026-08-01,
389 lines): no `extern "C"` anywhere; the header includes `<string>`, `<vector>`, `<map>`,
`<chrono>`, `nlohmann/json_fwd.hpp`, `jinja/*.h`, and every entry point takes or returns
`std::string` / `std::vector` / `std::unique_ptr`. It is a C++-only header by construction. Same
for `common/` at master generally — the directory listing has no C-facing shim header.

The only chat-related C API in `include/llama.h` at master is unchanged from what we already have:

```
:631   LLAMA_API const char * llama_model_chat_template(const struct llama_model * model, const char * name);
:1206  LLAMA_API int32_t llama_chat_apply_template(const char * tmpl,
                                                  const struct llama_chat_message * chat,
                                                  size_t n_msg, bool add_ass, char * buf, int32_t length);
:1215  LLAMA_API int32_t llama_chat_builtin_templates(const char ** output, size_t len);
```

`llama_chat_message` is `{ const char * role; const char * content; }`. **No tools.** There is
nothing better to wrap than what we would write ourselves.

### 1.8 The C++ engine is still fully built — which is what makes the shim possible

`llama-cpp-sys-2-0.1.153/llama.cpp/common/CMakeLists.txt` puts all of it in the `llama-common`
target: `chat.cpp`, `chat-auto-parser-generator.cpp`, `chat-auto-parser-helpers.cpp`,
`chat-diff-analyzer.cpp`, `chat-peg-parser.cpp`. `build.rs:611-618` sets `LLAMA_BUILD_COMMON=ON`
whenever the `common` cargo feature is on, and `common` is in `default` for **both**
`llama-cpp-sys-2` (`default = ["common"]`) and `llama-cpp-2`
(`default = ["openmp", "android-shared-stdcxx", "common"]`). `build.rs:1218` then emits
`cargo:rustc-link-lib=<kind>=llama-common`.

Measured on the host build: `libllama-common.a` is 13,815,260 bytes and defines **547**
`common_chat_*` symbols, including all three we need:

```
T common_chat_templates_init(llama_model const*, std::string const&, std::string const&, std::string const&)
T common_chat_templates_apply(common_chat_templates const*, common_chat_templates_inputs const&)
T common_chat_parse(std::string const&, bool, common_chat_parser_params const&)
```

And the JSON marshalling helpers `wrapper_oai.cpp` leaned on all survive in
`0.1.153/llama.cpp/common/chat.h`:

| helper | 0.1.153 |
|---|---|
| `common_chat_msg::to_json_oaicompat` | `chat.h:90` |
| `common_chat_tool_choice_parse_oaicompat` | `chat.h:287` |
| `common_chat_msgs_parse_oaicompat` | `chat.h:292` |
| `common_chat_tools_parse_oaicompat` | `chat.h:294` |
| `common_chat_msgs_to_json_oaicompat` | `chat.h:299` |
| `common_chat_tools_to_json_oaicompat` | `chat.h:301` |
| `common_chat_msg_diff::compute_diffs` | `chat.h:137` |
| `common_peg_arena::save()` / `::load()` | `peg-parser.h:331-332` |
| `common_chat_msg_diff_to_json_oaicompat` | **GONE** (was `0.1.146/…/chat.h:265`) |

**Step 0 verdict: no replacement API exists — released, unreleased, or upstream. Proceed to the
link test.**

---

## 2. The link test — PASS on both targets

Scratch crate under the session scratchpad (`linktest/`), never inside the repo, never in
`src-tauri/Cargo.toml`'s workspace (`[workspace]` table added to detach it).

```toml
[dependencies]
llama-cpp-2 = "=0.1.153"
llama-cpp-sys-2 = "=0.1.153"
[build-dependencies]
cc = "1"
```

`shim.cpp` deliberately exercises **all three** entry points the real shim needs, not just one — a
single `templates_init` would not prove that the jinja engine, the PEG auto-parser and nlohmann
also link:

```cpp
#include "chat.h"
extern "C" int pidroid_chat_smoke() {
    common_chat_templates_ptr tmpls = common_chat_templates_init(nullptr, "chatml");
    if (!tmpls) return -1;
    common_chat_templates_inputs inputs;
    common_chat_msg user; user.role = "user"; user.content = "hi";
    inputs.messages.push_back(user);
    inputs.add_generation_prompt = true;
    common_chat_tool tool;
    tool.name = "get_weather"; tool.description = "get the weather";
    tool.parameters = R"({"type":"object","properties":{"city":{"type":"string"}}})";
    inputs.tools.push_back(tool);
    common_chat_params params = common_chat_templates_apply(tmpls.get(), inputs);
    common_chat_parser_params pp(params);
    common_chat_msg parsed = common_chat_parse("hello", /*is_partial=*/false, pp);
    return (int)(params.prompt.size() > 0) + (int)(parsed.role.size() > 0);
}
```

### 2.1 Host — PASS, and it runs

`cargo build` (x86_64-unknown-linux-gnu, rustc 1.95.0, cmake 4.4.0, gcc, libclang 22.1.8):

```
   Compiling llama-cpp-sys-2 v0.1.153
warning: pidroid-linktest@0.0.0: DEPVAR DEP_LLAMA_ROOT=…/target/debug/build/llama-cpp-sys-2-f87d5826e4075505/out
warning: pidroid-linktest@0.0.0: LLAMA_SRC /home/gary/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/llama-cpp-sys-2-0.1.153/llama.cpp
warning: pidroid-linktest@0.0.0: …/common/jinja/runtime.h:614:20: warning: 'std::string jinja::render_string_parts(const value_string&)' defined but not used [-Wunused-function]
warning: pidroid-linktest@0.0.0: …/common/jinja/lexer.h:49:20: warning: 'std::string jinja::type_to_string(token::type)' defined but not used [-Wunused-function]
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 54.09s
```

Two `-Wunused-function` warnings from llama.cpp's own headers. **No link errors.** Cold build
including the full CMake llama.cpp compile: **54.09 s on 24 cores.**

Then it was executed, which the brief did not ask for and which is stronger evidence than a link:

```
$ ./target/debug/linktest
pidroid_chat_smoke -> 2
true
```

`2` means `params.prompt` was non-empty **and** `parsed.role` was non-empty — the chatml template
rendered with a tool in `inputs.tools`, and `common_chat_parse` came back with a message. The
render-with-tools → parse round trip works from a downstream crate at runtime, not just at link
time.

### 2.2 `aarch64-linux-android` — PASS

`source scripts/android-env.sh && cargo build --target aarch64-linux-android`, NDK
28.0.13004108, `ANDROID_NDK_ROOT=/home/gary/Android/Sdk/ndk/28.0.13004108`:

```
   Compiling llama-cpp-sys-2 v0.1.153
warning: pidroid-linktest@0.0.0: DEPVAR DEP_LLAMA_ROOT=…/target/aarch64-linux-android/debug/build/llama-cpp-sys-2-009875f39e03d5d9/out
warning: pidroid-linktest@0.0.0: LLAMA_SRC /home/gary/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/llama-cpp-sys-2-0.1.153/llama.cpp
warning: pidroid-linktest@0.0.0: …/common/jinja/lexer.h:49:20: warning: unused function 'type_to_string' [-Wunused-function]
warning: pidroid-linktest@0.0.0: …/common/jinja/runtime.h:614:20: warning: unused function 'render_string_parts' [-Wunused-function]
warning: pidroid-linktest@0.0.0: 2 warnings generated.
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 47.89s
```

The linked artifact:

```
$ file target/aarch64-linux-android/debug/linktest
ELF 64-bit LSB pie executable, ARM aarch64, … interpreter /system/bin/linker64,
for Android 28, built by NDK r28 (13004108), with debug_info, not stripped

$ llvm-readelf -d … | grep NEEDED
  [libc++_shared.so]  [libdl.so]  [libm.so]  [libc.so]

$ llvm-nm -C --defined-only … | grep -c common_chat_
1254

$ llvm-nm -C --defined-only … | grep -E 'pidroid_chat_smoke|common_chat_templates_(init|apply)\(|common_chat_parse\('
00000000001c8cf8 T common_chat_parse(std::__ndk1::basic_string<…> const&, bool, common_chat_parser_params const&)
00000000001b8a58 T common_chat_templates_init(llama_model const*, std::__ndk1::basic_string<…> const&, …)
00000000001b6298 T common_chat_templates_apply(common_chat_templates const*, common_chat_templates_inputs const&)
00000000000f1410 T pidroid_chat_smoke
```

`for Android 28` matches this branch's `ANDROID_MIN_SDK=28`, so the API-28-vs-minSdk-24 hazard the
build spike flagged (§6 item 2) does **not** apply here. `libc++_shared.so` in `DT_NEEDED` matches
the spike's finding — cargo-mobile2 will auto-package it.

Runtime on-device was **not** verified (no emulator run in this spike); Task 6 Step 8 covers it.

### 2.3 cdylib — PASS, with one trap worth recording

`libpidroid_lib.so` is a **cdylib**, so a bin link is not the shipping shape. Repeated with
`crate-type = ["cdylib", "rlib"]`, release profile, `aarch64-linux-android`:

```
libpidroid_linktest.so   4,882,296 bytes
undefined common_chat_* : 0
defined   common_chat_* : 916
defined   ggml*         : 314        defined llama_* : 10
DT_NEEDED: libc++_shared.so libdl.so libm.so libc.so
exported : T pidroid_linktest_entry
```

**The trap** — the first cdylib attempt "succeeded" while leaving four `common_chat_*` symbols
**undefined**:

```
U common_chat_parse(…)             U common_chat_templates_free(common_chat_templates*)
U common_chat_templates_init(…)    U common_chat_templates_apply(…)
```

Cause: that `lib.rs` referenced only the shim, never `llama_cpp_2`. rustc therefore dropped the
`llama-cpp-2` / `llama-cpp-sys-2` rlibs from the cdylib link line, and with them the
`cargo:rustc-link-lib=static=llama-common` flag — the `.so` was 487 KB instead of 4.88 MB.
**rustc does not pass `-Wl,--no-undefined` for a cdylib, so this is silent**; it would surface only
as a `dlopen` failure on device.

This is not a llama.cpp problem, but it *is* a live hazard for Task 5, whose shim will sit in a
plugin crate that may plausibly not reference `llama_cpp_2` from the same compilation unit. **Task 5
should assert `llvm-nm -C --undefined-only libpidroid_lib.so | grep -c common_chat_` is `0`** as a
build-time or CI check, or make the shim module's Rust side hold a real `llama_cpp_2` reference.

### 2.4 Two build-integration facts Task 5 needs

**`llama-cpp-sys-2` does not emit an include path.** It declares `links = "llama"`
(`Cargo.toml:17`), so `DEP_LLAMA_*` reaches downstream build scripts, but the only variable
actually set is `DEP_LLAMA_ROOT` (from the `cmake` crate's `cargo:root=`), pointing at the sys
crate's `OUT_DIR`. That directory's `include/` holds only `ggml*.h`, `gguf.h`, `llama.h`,
`llama-cpp.h` — **`common/chat.h` is not installed anywhere under it** (`find … -name chat.h`
returns nothing).

So Task 5's `build.rs` must locate the vendored source itself. The spike globbed the registry:

```
$CARGO_HOME/registry/src/<index>/llama-cpp-sys-2-0.1.153/llama.cpp
```

and passed `-I` for `<llama.cpp>`, `<llama.cpp>/common`, `<llama.cpp>/include`,
`<llama.cpp>/ggml/include`, `<llama.cpp>/vendor` — mirroring exactly what
`llama-cpp-sys-2/build.rs:571-583` does for its own `wrapper_common.cpp`. That works, and it is
**why the version must be pinned with `=`**: the glob is version-literal, and it is a second
independent reason the two crates must not drift.

**Prerequisites were already present on this machine and needed no install:** `cmake 4.4.0`,
`/usr/lib64/libclang.so.22.1.8`. Task 5 Step 8 still has to add both to
`scripts/setup-android-env.sh` for the bare remote sandbox — nothing beyond `cmake` and a
libclang runtime was required.

---

## 3. The Qwen3.5 recurrent-rollback finding — verified, and it is a hard blocker on 0.1.146

> **Amended — read §10 with this section.** Everything below about what 0.1.146 *cannot* do is
> correct and unchanged. What did not survive contact with Task 6 is the implied corollary that
> 0.1.153 therefore *delivers* cross-turn prefix reuse for Qwen3.5. It does not, for reasons that
> have nothing to do with the crate version. This does not change the verdict.

Task 1 flagged this. Verified independently here, and the conclusion is stronger than "prefix reuse
would be worse": on 0.1.146 it is **impossible**, by an explicit `return false`.

### 3.1 The counts reproduce

```
$ grep -rn "n_rs_seq" llama-cpp-sys-2-0.1.146/llama.cpp/ | wc -l      →  0
$ grep -rn "n_rs_seq" llama-cpp-sys-2-0.1.153/llama.cpp/ | wc -l      → 46
$ grep -rn "supports_rs_rollback" 0.1.146/llama.cpp/     | wc -l      →  0
```

`0.1.153/llama.cpp/src/llama-arch.cpp:895`:

```cpp
bool llm_arch_supports_rs_rollback(const llm_arch & arch) {
    switch (arch) {
        case LLM_ARCH_QWEN35:
        case LLM_ARCH_QWEN35MOE:
            return true;
        default:
            return false;
    }
}
```

`0.1.153/llama.cpp/include/llama.h:341`:
`uint32_t n_rs_seq;  // number of recurrent-state snapshots per seq for rollback (0 = no rollback) [EXPERIMENTAL]`

### 3.2 What actually differs at the point of use — the decisive diff

Both versions implement the same function; only 0.1.153 has a success path.

**0.1.146**, `src/llama-memory-recurrent.cpp:143` — partial truncation is unconditionally rejected:

```cpp
// models like Mamba or RWKV can't have a state partially erased at the end
// of the sequence because their state isn't preserved for previous tokens
...
// partial intersection is invalid if it includes the final pos
if (0 < p0 && p0 <= cell.pos && p1 > cell.pos) {
    return false;
}
```

**0.1.153**, same function, same branch — bounded rollback via snapshots:

```cpp
// partial rollback via per-token snapshot index (bounded by n_rs_seq)
if (0 < p0 && p0 <= cell.pos && p1 > cell.pos) {
    const llama_pos rollback = cell.pos - (p0 - 1);
    if (rollback >= 1 && rollback <= (llama_pos) n_rs_seq) {
        set_rs_idx(seq_id, (uint32_t) rollback);
        cell.pos = p0 - 1;
        return true;
    }
    return false;
}
```

And the hybrid wrapper (`src/llama-memory-hybrid.cpp`, both versions) propagates the recurrent
failure and leaves the attention cache untouched:

```cpp
bool llama_memory_hybrid::seq_rm(llama_seq_id seq_id, llama_pos p0, llama_pos p1) {
    // Try removing from the recurrent cache first since it may fail. If it does
    // fail, the cache will not have been mutated.
    if (!mem_recr->seq_rm(seq_id, p0, p1)) {
        return false;
    }
    return mem_attn->seq_rm(seq_id, p0, p1);
}
```

Qwen3.5 is hybrid (`llm_arch_is_hybrid()` returns true for `QWEN35`/`QWEN35MOE` in both versions),
so it goes through this path.

### 3.3 What that costs, concretely

Task 6's prefix reuse computes `keep = append_only_prefix_len(prev_tokens, new_tokens)` and then
must discard everything the cache holds past `keep` — the previous turn's *generated* tokens plus
the template's turn-closing tokens, which are never a prefix of the next prompt. That is
`llama_memory_seq_rm(mem, seq, keep, -1)` with `keep > 0`: precisely the branch above.

**On 0.1.146, for a Qwen3.5 model, that call returns `false` for every `keep > 0`.** The only call
that can succeed is a full clear (`p0 == 0`), i.e. reprocess the whole prompt every turn.

> **This is a plan-level finding, stated explicitly as requested: pinning `=0.1.146` would make
> Task 6 Step 8's acceptance criterion (4) — "a second turn in the same conversation reuses the KV
> prefix (log `keep` and check it is non-zero)" — unsatisfiable for `qwen3.5-0.8b` and
> `qwen3.5-9b`, two of the five models Task 1 locked.** It would still pass for `smollm2-135m`
> (plain `llama` arch) and the Gemma 4 entries, so a green Step 8 run on the SmolLM test model
> would *hide* the failure. Any 0.1.146 world would have to either drop both Qwen entries or
> weaken criterion (4) to "non-Qwen models only".

### 3.4 …and one thing 0.1.153 does *not* give us for free

The rollback is **bounded by `n_rs_seq`, which defaults to `0`** (`llama-context.cpp:3358`), and is
silently clamped back to `0` for unsupported architectures with only a `LLAMA_LOG_DEBUG`
(`llama-context.cpp:55-58`). So:

- Task 5 must call `LlamaContextParams::with_n_rs_seq(n)` — the facade does expose it,
  `llama-cpp-2-0.1.153/src/context/params/get_set.rs:137`. Without it, Qwen3.5 prefix reuse fails
  on 0.1.153 too, just for a different reason.
- `n` bounds the rollback *distance in tokens*, so it must cover the longest tail we ever discard
  (the previous turn's generated tokens + turn-closing template tokens). Each snapshot costs
  recurrent-state memory per sequence; this is a sizing decision, not a "set it high" knob.
- The knob is marked `[EXPERIMENTAL]` upstream. Task 6 Step 8 should log
  `llama_n_rs_seq(ctx)` alongside `keep` so a silent clamp is visible in the report rather than
  showing up as `keep == 0`.

None of this changes the decision — it is strictly better than "no mechanism exists" — but it is
work Task 5/6 must do deliberately, and neither the spec nor the plan mentions it today.

---

## 4. Decision, with the ranking re-derived

The spec's ranking was **shim > pin 0.1.146 > Rust-native**. The evidence **preserves** it and
widens the first-to-second gap substantially.

**1. Current crate + our own shim — CHOSEN.**
The one thing that was unverified (does a downstream `cc` shim link `common_chat_*`?) is now
verified on both targets, in both a bin and a cdylib, and *executed* on the host. We get the
autoparser, the PEG tool-call machinery, upstream security/bug fixes, the Gemma-4 and Qwen3.5
regression fixtures, `n_rs_seq` rollback, and `src/speculative.rs` becomes reachable later
(out of v1 scope — do not implement). Cost: a shim we own, ~350 lines of C++ plus ~200 of Rust
(§5.3), sitting in our repo where we control it. PR #1048 tells us nobody upstream will maintain
this for us, in either version — so the maintenance burden is identical whether we pin or not, and
pinning adds a frozen llama.cpp on top.

**2. Pin `=0.1.146` — REJECTED, and worse than the spec thought.**
The spec priced this at "8 architectures + speculative decoding + no upstream fixes". The real
price adds **no KV/prefix reuse for either Qwen3.5 model** (§3), which is a stated Task 6
acceptance criterion, and is a permanent dead end: 0.1.146 is the last release with the API and
the maintainers have declined to restore it, so the pin can never be lifted by waiting.

**3. Rust-native (`minijinja` + `llguidance` + own parser) — still last, unchanged.**
Constraint is the easy half; knowing each model family's tool-call convention is the hard half,
and that is exactly what `chat-auto-parser-*.cpp` derives. Worth noting for honesty that the crate
maintainers argue for *this* option (§1.5), and AsbjornOlling's benchmarks claim minijinja is
faster than llama.cpp's jinja and llguidance faster than GBNF. Those are performance arguments;
ours is a correctness/coverage argument, and it is the binding one for a tool-driven agent.
We adopt the llguidance half of their advice anyway (below), so the disagreement narrows to
templating and parsing.

**Unchanged from the brief, independent of the above: adopt `llguidance` for constrained
decoding.** `llguidance_sampler` is present in both versions and enforces JSON Schema directly, so
a tool's parameter schema needs no GBNF conversion step. Build the `TokEnv` **once per model** and
reuse the `Arc`-backed handle — never per request or per grammar.

---

## 5. Exactly what Task 5's `Cargo.toml` should say

### 5.1 The block

```toml
# llama.cpp engine. Pinned at 0.1.153 (current as of 2026-08-01) — the FIRST
# release we can use, not the last: 0.1.146 is a dead end.
#
# The OpenAI-compat tool-calling FFI was deleted in fed596a (2026-06-08,
# PR #1037), so this crate cannot pass tools into a chat template or parse tool
# calls back out. We supply that ourselves: `shim/chat_shim.cpp` compiles against
# llama.cpp's own `common/chat.h` and links `common_chat_*` out of
# libllama-common.a, which the `common` feature (default, both crates) still
# builds. Verified to link and run on host AND aarch64-linux-android — see
# docs/superpowers/decisions/2026-08-01-llama-cpp-version-choice.md §2.
#
# Do NOT "fix" this by pinning 0.1.146 to get the old API back. 0.1.146 lacks
# `n_rs_seq` / recurrent-state rollback, which makes KV-prefix reuse across turns
# IMPOSSIBLE for Qwen3.5 (llama_memory_recurrent::seq_rm returns false for any
# partial truncation) — and two of our five catalog models are Qwen3.5. See §3.
# Upstream declined to restore the API (PR #1048, closed unmerged), so the pin
# could never be lifted by waiting.
#
# BOTH pinned with `=`: llama-cpp-2 declares llama-cpp-sys-2 with a caret, so a
# skew resolves sys 0.1.153 against an older facade — 22 compile errors, after
# ~3.5 min of wasted CMake, because the sys crate builds before the facade fails.
# See docs/superpowers/decisions/2026-07-31-llama-cpp-android-build-spike.md §6.
# The `=` pin is doubly load-bearing here: build.rs locates the vendored headers
# by a version-literal path under $CARGO_HOME/registry/src.
#
# Default features (`openmp`, `android-shared-stdcxx`, `common`) are correct on
# Android: build.rs skips openmp there, `common` is what compiles chat.cpp and the
# PEG autoparser, and android-shared-stdcxx makes CMake use ANDROID_STL=c++_shared
# and emit `cargo:rustc-link-lib=c++_shared` — which is in turn what makes
# cargo_mobile2 auto-package libc++_shared.so into jniLibs.
[target.'cfg(any(target_os = "android", target_os = "linux", target_os = "macos", target_os = "windows"))'.dependencies]
llama-cpp-2 = "=0.1.153"
llama-cpp-sys-2 = "=0.1.153"
self_cell = "1"

[target.'cfg(any(target_os = "android", target_os = "linux", target_os = "macos", target_os = "windows"))'.build-dependencies]
cc = "1"
```

Task 5 Step 2's verification command changes accordingly — the `--precise 0.1.146` is obsolete:

```
cd src-tauri && source ../scripts/android-env.sh && time cargo check --target aarch64-linux-android
```

Budget ~2.5 min for the cold CMake stage on a 4-core CI runner (48–54 s measured on 24 cores).

### 5.2 `build.rs` sketch (the part that is not obvious)

```rust
// llama-cpp-sys-2 emits no `cargo:include=`; DEP_LLAMA_ROOT is its OUT_DIR and
// contains only include/ggml*.h + llama.h — NOT common/chat.h. Locate the
// vendored tree in the registry. Version-literal on purpose: it must fail loudly
// if the `=` pin above is ever relaxed.
let src = find_registry_src("llama-cpp-sys-2-0.1.153")?.join("llama.cpp");
cc::Build::new()
    .cpp(true)
    .file("shim/chat_shim.cpp")
    .include(&src)                       // mirrors llama-cpp-sys-2/build.rs:571-583
    .include(src.join("common"))
    .include(src.join("include"))
    .include(src.join("ggml/include"))
    .include(src.join("vendor"))         // nlohmann/json
    .flag_if_supported("-std=c++17")
    .pic(true)
    .compile("pidroid_chat_shim");
```

### 5.3 Shim surface sketch and size

Reference shape: `llama-cpp-sys-2-0.1.146/wrapper_oai.{h,cpp}` at `fed596a` — 151 + 902 = **1053
lines**. We need materially less, because ~40% of that file is marshalling `common_chat_msg` /
`common_chat_tool` arrays into hand-rolled C structs (`init_chat_msg`, `dup_content_parts`,
`fill_chat_msg`, `to_common_chat_msg`, `llama_rs_chat_*_free_oaicompat`, `random_string`,
`ends_with`, `detect_thinking_forced_open` — `wrapper_oai.cpp:18-249`). **We do not need the C
structs at all: JSON string in, JSON string out**, using the `*_parse_oaicompat` /
`*_to_json_oaicompat` helpers that survive in 0.1.153 (§1.8), with `serde_json` on the Rust side.

Proposed surface — 6 `extern "C"` functions:

```c
// All char* out-params are heap strings owned by the caller; free with pidroid_chat_string_free.
// Return 0 on success, non-zero on error (message in *out_err).

int  pidroid_chat_templates_init(const struct llama_model * model,
                                 const char * template_override,   // "" = use the model's
                                 void ** out_tmpls, char ** out_err);
void pidroid_chat_templates_free(void * tmpls);

// Render WITH tools. inputs_json carries messages/tools/tool_choice/json_schema/
// add_generation_prompt/enable_thinking/chat_template_kwargs. Result JSON carries
// prompt, grammar, grammar_lazy, grammar_triggers, preserved_tokens,
// additional_stops, chat_format, generation_prompt, parser (peg arena, save()).
int  pidroid_chat_templates_apply(const void * tmpls, const char * inputs_json,
                                  char ** out_result_json, char ** out_err);

// Text -> structured message. parser_data is the `parser` string from apply();
// rebuilt with common_peg_arena::load(), exactly as wrapper_oai.cpp:474 did.
int  pidroid_chat_parse(const char * input, bool is_partial, int chat_format,
                        bool parse_tool_calls, const char * parser_data,
                        const char * generation_prompt,
                        char ** out_msg_json, char ** out_err);

// Streaming: previous msg JSON + new msg JSON -> delta array, via
// common_chat_msg_diff::compute_diffs (chat.h:137).
int  pidroid_chat_compute_diffs(const char * prev_msg_json, const char * new_msg_json,
                                char ** out_diffs_json, char ** out_err);

void pidroid_chat_string_free(char * ptr);
```

Notes that shape the estimate:

- **`common_chat_msg_diff_to_json_oaicompat` is gone** (§1.6) — that is precisely why the crate
  dropped the API. We must serialize `common_chat_msg_diff` ourselves: it is a 4-field struct
  (`chat.h:131`), ~25 lines of nlohmann. Cheap, and arguably better — our wire type is `LlmEvent`,
  not an OpenAI SSE delta, so we are free to emit our own shape.
- **`common_chat_parser_params(const common_chat_params &)`** (`chat.h:239`) copies only `format`
  and `generation_prompt` — it does **not** carry the PEG arena. The `parser` string must be
  round-tripped through `common_peg_arena::save()` / `::load()` (`peg-parser.h:331-332`, identical
  in both versions), which is what `wrapper_oai.cpp:474` and `:556` already do. Do not skip this;
  without it every parse falls back to content-only.
- Wrap every function body in `try { … } catch (const std::exception & e)` — the C++ throws, and an
  exception crossing the FFI boundary is UB. `wrapper_oai.cpp` does this throughout.

**Estimate: ~300–400 lines of C++ (`chat_shim.cpp`) + ~150–250 lines of Rust** (`extern "C"`
declarations, `CString`/`CStr` marshalling, serde types for the inputs/result/msg/diff JSON, an
RAII handle for `tmpls`). Roughly one third of `wrapper_oai.cpp`, because the C-struct half is
replaced by serde.

---

## 6. Plan and spec text this contradicts

Six edits. The first four are the version flip; the last two are factual corrections.

### 6.1 `docs/superpowers/plans/2026-07-31-local-llm-llama-cpp.md:9` — Tech Stack

Replace `` `llama-cpp-2` 0.1.146, `llama-cpp-sys-2` 0.1.146 `` with
`` `llama-cpp-2` 0.1.153, `llama-cpp-sys-2` 0.1.153 + our own `common_chat_*` C++ shim ``.

### 6.2 `…/plans/…:16` — Global Constraints, first bullet

The whole bullet is written as "default = pin 0.1.146, unless the spike succeeds". The spike
succeeded, so it should now read as decided, not conditional:

> - **Crate version, decided by Task 4:** pin **both** crates with `=` at **`0.1.153`** and carry
>   our own `extern "C"` shim over `common_chat_*` — verified to link and run on host and
>   `aarch64-linux-android`. `0.1.146` (the last release with the deleted tool-calling FFI) is
>   **rejected**: it has no `n_rs_seq` recurrent-state rollback, which makes KV-prefix reuse across
>   turns impossible for both Qwen3.5 catalog entries and would make Task 6 Step 8's criterion (4)
>   unsatisfiable. **The facade does not pin the sys crate** and a skew is a hard compile error
>   after ~3.5 min of wasted CMake, so pin both. See
>   `../decisions/2026-08-01-llama-cpp-version-choice.md`.

Delete the sentence "0.1.149+ have no tool support at all" or qualify it: true of the *crate's*
API, false of the vendored C++, which is the whole basis of the decision.

### 6.3 `…/plans/…:678-697` — Task 5 Step 1's `Cargo.toml` block

Replace wholesale with §5.1. Every line of the existing comment ("0.1.146 is the NEWEST release
that still has…", "This is a deliberate dead-end pin, NOT a version to bump", "Read the spec's
'Version pinning: 0.1.146, and why not the latest' before changing either number") now argues for
the wrong conclusion and must go.

### 6.4 `…/plans/…:706` — Task 5 Step 2's command

`cargo update -p llama-cpp-sys-2 --precise 0.1.146 &&` is obsolete; both crates are `=`-pinned in
`Cargo.toml` now. Drop it.

### 6.5 `docs/superpowers/specs/2026-07-31-local-llm-llama-cpp-design.md:402-508` — "Version pinning: 0.1.146, and why not the latest"

Retitle to **"Version pinning: 0.1.153 plus our own shim"** and invert the conclusion. Specific
sentences that are now wrong:

- `:423-424` — "We pin **`llama-cpp-2 = "=0.1.146"`** — the newest release that still has the API —
  and `llama-cpp-sys-2 = "=0.1.146"` alongside it". **Wrong conclusion.** Replace with the 0.1.153
  pin. (The *reason* given for pinning both — facade/sys skew — remains correct and should stay.)
- `:428-437` — "What 0.1.146 costs us" is now a rejected-option cost list, and is **incomplete**:
  add the Qwen3.5 recurrent-rollback item (§3), which is more consequential than the two items
  already listed.
- `:439-453` — "Is there a replacement API in the newer versions? **Partially, and the missing part
  is the important part.**" The technical content is confirmed correct, but the section should be
  re-anchored on the *first-hand* evidence in §1 and must add PR #1048 (§1.5): the answer is not
  merely "no replacement today" but "no replacement, ever, upstream of us — it was proposed and
  declined."
- `:490-494` — "The removal itself reads as collateral rather than deprecation … with the commit
  message 'remove openai-compatible api functionality' and no stated rationale or replacement. It
  looks like dropping an example OpenAI server, with the wrapper going along with it — not a
  judgement that the API was wrong." **This is factually wrong.** `fed596a` is the squash of
  PR #1037, which argues the removal explicitly as scope reduction and names the trigger
  (`common_chat_msg_diff_to_json_oaicompat` moving from `common` into `server`). Replace with §1.6.
  The correction does not change the decision — it removes a *bad* reason for it ("they'll probably
  bring it back") and replaces it with the real one ("nobody will, so we own this either way").
- `:500-503` — "**This is unverified in one specific way**: whether a downstream crate's
  `cc`-compiled shim can link `common_chat_*` symbols out of `llama-cpp-sys-2`'s build." **Now
  verified.** Replace with a pointer to §2 of this document.
- `:505-508` — the "Decision rule for Task 4" conditional should become a statement of what was
  decided, pointing here.

### 6.6 Five implementation traps neither document carries

Task 4 surfaced five failure modes that no plan or spec text covers today, four of which surface
only on a device. Rather than scatter them through the plan, they are written up once as **§7,
addressed to the task each binds** (T5-A…T5-D for Task 5, T6-E for Task 6). The plan's Global
Constraints bullet and Task 5 Step 1 both link there.

---

## 7. Binding instructions for Tasks 5 and 6 — five traps, each addressed to a task

These are not observations. Each one is a defect that compiles cleanly, passes a host `cargo check`,
and fails later — three of them only on a device. Each is written as an instruction to the task it
binds. **If you are implementing Task 5 or Task 6, read this section before writing code.**

### T5-A — assert the cdylib has no dangling `common_chat_*` symbols · **Task 5**

**Trap.** `libpidroid_lib.so` is a cdylib. If the Rust side of the shim module does not itself
reference `llama_cpp_2`, rustc drops the `llama-cpp-2`/`llama-cpp-sys-2` rlibs from the cdylib link
line — and with them the `cargo:rustc-link-lib=static=llama-common` flag emitted by the sys build
script. The link then **succeeds silently** with `common_chat_*` undefined, because rustc passes no
`-Wl,--no-undefined` for cdylibs. It surfaces only as a `dlopen` failure on device, at model-load
time, far from the cause.

Observed here: the first cdylib probe produced a 487 KB `.so` with exactly four undefined symbols
(`common_chat_parse`, `common_chat_templates_{init,apply,free}`) and exit status 0. The correct
build is 4.88 MB with zero.

**Do.** Both of:
1. Keep a real `llama_cpp_2` reference in the same crate as the shim's `extern "C"` block (the
   engine code will have one naturally — do not "clean it up" if the shim module looks
   self-contained).
2. Add an assertion that fails the build/CI rather than the device:
   ```
   llvm-nm -C --undefined-only <libpidroid_lib.so> | grep -c common_chat_    # must be 0
   ```
   Wire it into whatever step already inspects the built `.so`; a green unit suite proves nothing
   here.

### T5-B — `llama-cpp-sys-2` emits no include path; the glob is why the `=` pin is load-bearing · **Task 5**

**Trap.** The sys crate declares `links = "llama"`, which makes it *look* like `DEP_LLAMA_INCLUDE`
should exist. It does not. The only variable set is `DEP_LLAMA_ROOT` (the `cmake` crate's
`cargo:root=`, i.e. the sys `OUT_DIR`), whose `include/` contains only `ggml*.h`, `gguf.h`,
`llama.h`, `llama-cpp.h`. **`common/chat.h` is installed nowhere under it** — `find $DEP_LLAMA_ROOT
-name chat.h` returns nothing.

**Do.** Locate the vendored tree in the registry from `build.rs` (§5.2), mirroring the include set
`llama-cpp-sys-2/build.rs:571-583` uses for its own `wrapper_common.cpp`. Make the version literal —
`llama-cpp-sys-2-0.1.153` — and let it **fail loudly** if absent. That is deliberate: it is the
second independent reason both crates must be `=`-pinned, and it converts a silently-wrong build
into a build error if anyone relaxes the pin.

### T5-C — set `n_rs_seq`, or Qwen3.5 prefix reuse is inert on 0.1.153 too · **Task 5 (set it), Task 6 (log it)**

> **Superseded by §10.** Task 5 did set it (to 2) and Task 6 did log it. The logging is what showed
> the premise of this trap to be wrong: prefix reuse is inert on 0.1.153 *whatever* `n_rs_seq` is,
> because the reuse strategy never requests a rollback. The constant is now **0**. The instruction
> to log the value alongside `keep` remains good advice and is still implemented.

**Trap.** Choosing 0.1.153 makes recurrent-state rollback *possible*, not *enabled*.
`n_rs_seq` defaults to `0` (`llama-context.cpp:3358`), and `0` means no rollback at all — the same
observable behaviour as 0.1.146. Worse, when the arch does not support rollback it is clamped back
to `0` with only a `LLAMA_LOG_DEBUG` (`llama-context.cpp:55-58`), so a misconfiguration and a
genuine "reuse doesn't work" are indistinguishable from the outside.

**Do.**
- **Task 5:** call `LlamaContextParams::with_n_rs_seq(n)`
  (`llama-cpp-2-0.1.153/src/context/params/get_set.rs:137`) when constructing the context. `n`
  bounds the rollback **distance in tokens** and must cover the longest tail ever discarded — the
  previous turn's generated tokens plus the template's turn-closing tokens. Each snapshot costs
  recurrent-state memory per sequence, so size it, do not max it. The knob is marked
  `[EXPERIMENTAL]` upstream.
- **Task 6:** log `llama_n_rs_seq(ctx)` alongside `keep` in Step 8's report, so a silent clamp is
  visible as a clamp rather than as `keep == 0`.

### T5-D — two shim landmines that degrade silently, not loudly · **Task 5**

1. **`common_chat_msg_diff_to_json_oaicompat` is gone from `common`** (moved into `server`
   upstream — the very change that triggered PR #1037). Present at `0.1.146/…/chat.h:265`, **0 hits**
   anywhere in 0.1.153's `common/`. Do not plan around it. Serialize `common_chat_msg_diff`
   yourself: 4 fields (`chat.h:131`), ~25 lines of nlohmann. This is arguably better — our wire type
   is `LlmEvent`, not an OpenAI SSE delta, so we are free to emit our own shape.
2. **`common_chat_parser_params(const common_chat_params &)` does not carry the PEG arena.** The
   converting constructor (`chat.h:239`) copies only `format` and `generation_prompt`. The parser
   itself must be round-tripped as a string through `common_peg_arena::save()` / `::load()`
   (`peg-parser.h:331-332`, identical in both versions) — exactly what `wrapper_oai.cpp:474` and
   `:556` did. **Skip this and every parse silently degrades to content-only**: no exception, no
   error, just tool calls that never appear. If Task 6 Step 8's criterion (3) fails, check this
   first before concluding the spec's tool-calling premise is wrong.

### T6-E — do not accept a green Step 8 that only ran the test model · **Task 6**

Criterion (4) ("second turn reuses the KV prefix, `keep` non-zero") behaves differently by
architecture. `smollm2-135m` is plain `llama` and the Gemma 4 entries are not hybrid-recurrent, so
all three would pass on a build where Qwen3.5 reuse is completely broken. **Run criterion (4) on a
Qwen3.5 entry**, or state explicitly in the task report that it was not exercised there.

---

## 8. What was not verified

- **Runtime on Android.** The aarch64 artifacts were linked and symbol-inspected, not executed —
  no emulator run in this spike. `pidroid_chat_smoke` was executed on the **host** only. Task 6
  Step 8 remains the on-device gate.
- ~~**Whether Qwen3.5 prefix reuse actually works end to end on 0.1.153.**~~ **Measured by Task 6 —
  it does not.** See §10. The mechanism exists and is correct; nothing asks it for anything. This
  did not cost us the decision, only the 57.8 MiB the constant was reserving.
- **The shim itself.** §5.3 is a sketch. Only the three-entry-point smoke path was compiled.
- APK size delta at 0.1.153 (the build spike measured 0.1.144: +3.14 MiB stripped arm64 code plus
  8.9 MiB `libc++_shared.so`). The shim adds `chat.cpp` + the jinja engine + the PEG autoparser to
  the retained set, which `--gc-sections` would otherwise have dropped; the release cdylib here was
  4.88 MiB total, but that probe does not load a model, so it is not comparable to the spike's
  numbers.

## 9. Sources opened

- `https://crates.io/api/v1/crates/llama-cpp-2`, `.../llama-cpp-sys-2`
- `https://static.crates.io/crates/llama-cpp-{2,sys-2}/llama-cpp-{2,sys-2}-0.1.{146,153}.crate` — all four extracted and read
- `https://github.com/utilityai/llama-cpp-rs` — `main` contents of `llama-cpp-2/src` and `llama-cpp-sys-2`, commit list since 0.1.153
- `https://github.com/utilityai/llama-cpp-rs/pull/1048` — reintroduce tool-use templating (closed unmerged) + comments
- `https://github.com/utilityai/llama-cpp-rs/pull/1037` — the removal, with rationale
- `https://github.com/utilityai/llama-cpp-rs/commit/fed596a43989fb0e5b9cc2471d18b6c9e41a6fc`
- `https://raw.githubusercontent.com/ggml-org/llama.cpp/master/common/chat.h`
- `https://raw.githubusercontent.com/ggml-org/llama.cpp/master/include/llama.h`
- `https://api.github.com/repos/ggml-org/llama.cpp/contents/common`

---

## 10. Amendment 2026-08-01 — what Task 6 measured about `n_rs_seq`

Added after Task 6 landed and was reviewed. This section is authoritative wherever it contradicts
§3, §7 T5-C or §8; those sections are left in place because this is a decision record, not a wiki.

Evidence: `.superpowers/sdd/2026-07-31-local-llm-llama-cpp/task-6-report.md` §4.4 and its fix
rounds. All figures are from real runs against `Qwen3.5-0.8B-Q4_K_M` (sha256-pinned per the model
catalog decision) on the host, through the production engine.

### 10.1 The measurement

With `N_RS_SEQ = 2`, i.e. the value §7 T5-C asked for:

| what | observed |
|---|---|
| `general.architecture` | `qwen35` |
| llama.cpp's own `llama_context: n_rs_seq` line | `2` — **not clamped**, so the knob genuinely applied |
| `llama_memory_recurrent: CPU RS buffer size` | **57.80 MiB** = 3 × 19.27 MiB, matching the `1 + n_rs_seq` formula exactly |
| `llama_memory_seq_rm`, rollback ≤ 2 tokens | `true` |
| `llama_memory_seq_rm`, rollback ≥ 3 tokens | `false` (graceful — the caller reprocesses) |
| `keep` on a second conversational turn | **0**, on every attempt |

So: the mechanism is present, unclamped, and behaves exactly as designed — and prefix reuse still
never happens. Two independent reasons, either sufficient.

### 10.2 Reason one — the reuse strategy never asks for a rollback

`llama::stream_decode::append_only_prefix_len` is **append-only**: it returns `0` or the entire
cached length, and nothing between. So `reuse_kv_prefix` only ever asks `llama_memory_seq_rm` to
remove an empty range (`[len, ∞)`) or to clear everything. Neither is a rollback. `n_rs_seq` is
unreachable **by construction**, for every model and every prompt — not just for Qwen3.5.

This is not a defect in the append-only choice. It reuses whole or not at all, and "not at all" is
a full reprocess, which is always correct. A longest-common-prefix strategy would request
rollbacks — which brings us to the second reason it would not help.

### 10.3 Reason two — the required rollback is unaffordable anyway

Qwen3.5's chat template appends `<think>\n\n</think>\n\n` to the **generation prompt**, and does not
reproduce it when it later re-renders that same turn as *history*. Rendered, turn 1 and turn 2:

```
turn 1: …<|im_start|>assistant\n<think>\n\n</think>\n\n
turn 2: …<|im_start|>assistant\nHello!<|im_end|>\n<|im_start|>user\n…<|im_start|>assistant\n<think>\n\n</think>\n\n
```

Turn 2 diverges from the cache at the point where turn 1's generation prompt ended. The rollback
needed is the empty-think block (~5 tokens) **plus every token the model generated**. For a 64-token
turn that is `n_rs_seq ≈ 69`, which at 19.27 MiB a snapshot is **~1.2 GB on the 0.8B** and ~3.5 GB on
the 9B. With thinking *on* the divergence is at least as large, because the template drops
`reasoning_content` from history too.

There is no affordable setting of this knob that makes cross-turn reuse work for this template.

### 10.4 What `n_rs_seq` is actually for — and why the constant is now 0

The framing in §3/§7 T5-C — that `n_rs_seq` is the prefix-reuse enabler — is wrong about the
mechanism's purpose. Upstream has exactly one in-tree consumer, and it is **speculative decoding**:

```cpp
// common/common.h:364
uint32_t need_n_rs_seq() const {
    bool needs_rs_seq = std::any_of(types.begin(), types.end(), [&](auto t) {
        return t == COMMON_SPECULATIVE_TYPE_DRAFT_MTP;
    });
    return needs_rs_seq ? draft.n_max : 0u;
}
```

MTP drafts N tokens, the target model verifies, and the rejected tail is rolled back — free on an
attention cache, snapshot-backed on a recurrent one. `draft.n_max` defaults to **3**
(`common.h:303`).

That makes the old value of `2` wrong for both purposes at once: unreachable for prefix reuse, and
smaller than the MTP default it would have to cover. And MTP is not reachable on this runtime
regardless — v1 scope excludes speculative decoding and `LlamaCppEngine::load` ignores
`LoadModelRequest.speculative_decoding` accordingly.

**`N_RS_SEQ` is therefore `0`** as of Task 6 fix round 2. Measured effect on the 0.8B:
`CPU RS buffer size` **57.80 MiB → 19.27 MiB**, a 38.53 MiB saving; ~100 MiB on the 9B by the same
ratio. Non-recurrent entries (SmolLM2, Gemma 4) were never charged for it either way.

**When MTP lands on this runtime, derive the value from the load request** — the drafted-token count
for that request, exactly as `need_n_rs_seq()` derives it from `draft.n_max`. Do not restore a
hardcoded constant: too small silently disables MTP rollback, too large charges every Qwen3.5 load
for a depth it never uses. `Context::new` is the place to plumb it through, next to `context_size`
and `n_threads`. The constant's doc comment in `src/llama/context.rs` says the same thing.

### 10.5 This does **not** overturn the 0.1.153-over-0.1.146 decision

Stated plainly so it is not re-litigated:

- §3's *factual* claim about 0.1.146 is unchanged and was never in doubt: on 0.1.146
  `llama_memory_recurrent::seq_rm` returns `false` for **any** partial truncation, so that version
  cannot roll back at all, at any setting, forever.
- 0.1.146 also lacks the tool-calling FFI that Task 6 depends on — and upstream declined to restore
  it (PR #1048), so waiting was never an option. The shim that replaces it is landed, tested, and
  working (structured tool calls verified end to end on Qwen3.5).
- What this amendment removes is a *benefit* that was claimed for 0.1.153, not a *cost* of it.
  0.1.153 is still strictly better than 0.1.146 on every axis that was actually measured.

The Verdict at the top of this document stands. Findings 1 and 2 of it are untouched; finding 3
should now be read as "0.1.146 forecloses recurrent rollback permanently, which forecloses any
future MTP support on the Qwen3.5 entries" rather than as a claim about Task 6's prefix reuse.
