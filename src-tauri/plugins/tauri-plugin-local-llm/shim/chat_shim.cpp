// Implementation of the C surface declared in chat_shim.h. Read that file
// first — it carries the rationale, the planned Task 6 surface, and the two
// landmines (T5-D) that make a naive implementation degrade silently.

#include "chat_shim.h"

#include "chat.h"

#include <cstdlib>
#include <exception>
#include <string>

namespace {

// Every entry point runs its body through this. A C++ exception unwinding
// across the `extern "C"` boundary is undefined behaviour, and llama.cpp's
// chat/jinja/PEG code throws freely (bad templates, malformed JSON, unsupported
// tool schemas). The deleted `wrapper_oai.cpp` wrapped every function the same
// way; Task 6's entry points must keep doing so, and should additionally write
// `e.what()` into their `char ** out_err`.
template <typename Fn>
int guarded(Fn && fn, int on_error) {
    try {
        return fn();
    } catch (const std::exception &) {
        return on_error;
    } catch (...) {
        return on_error;
    }
}

}  // namespace

extern "C" int pidroid_chat_smoke(void) {
    return guarded([]() -> int {
        // No model: "chatml" is a built-in template, so this exercises the jinja
        // engine without needing a GGUF on disk.
        common_chat_templates_ptr tmpls = common_chat_templates_init(nullptr, "chatml");
        if (!tmpls) {
            return -1;
        }

        common_chat_templates_inputs inputs;

        common_chat_msg user;
        user.role    = "user";
        user.content = "hi";
        inputs.messages.push_back(user);
        inputs.add_generation_prompt = true;

        // A tool is the whole point: `LlamaModel::apply_chat_template` in the
        // Rust facade has no parameter a tool list could travel through, which
        // is why this shim exists at all.
        common_chat_tool tool;
        tool.name        = "get_weather";
        tool.description = "get the weather";
        tool.parameters  = R"({"type":"object","properties":{"city":{"type":"string"}}})";
        inputs.tools.push_back(tool);

        common_chat_params params = common_chat_templates_apply(tmpls.get(), inputs);

        // NOTE (T5-D landmine 2): this converting constructor copies only
        // `format` and `generation_prompt`. It does NOT copy `params.parser`,
        // the PEG arena. That is harmless here — the smoke check only asserts
        // that `common_chat_parse` links and returns a message — but Task 6 MUST
        // round-trip the arena through `common_peg_arena::save()` / `::load()`
        // or every parse silently degrades to content-only.
        common_chat_parser_params parser_params(params);

        common_chat_msg parsed = common_chat_parse("hello", /*is_partial=*/false, parser_params);

        return static_cast<int>(!params.prompt.empty()) + static_cast<int>(!parsed.role.empty());
    }, -2);
}

// Pairs with `std::malloc` — Task 6's out-params must allocate with malloc, not
// `new[]`, so the Rust side can free every string through this one function
// without knowing which C++ allocator produced it.
extern "C" void pidroid_chat_string_free(char * ptr) {
    std::free(ptr);
}
