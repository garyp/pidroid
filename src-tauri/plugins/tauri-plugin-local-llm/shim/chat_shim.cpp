// Implementation of the C surface declared in chat_shim.h. Read that file
// first — it carries the rationale, the JSON shapes, and the two landmines
// (T5-D) that make a naive implementation degrade silently.

#include "chat_shim.h"

#include "chat.h"
#include "peg-parser.h"

#include "nlohmann/json.hpp"

#include <cstdlib>
#include <cstring>
#include <exception>
#include <string>
#include <vector>

namespace {

// Every entry point runs its body through this. A C++ exception unwinding
// across the `extern "C"` boundary is undefined behaviour, and llama.cpp's
// chat/jinja/PEG code throws freely (bad templates, malformed JSON, unsupported
// tool schemas). The deleted `wrapper_oai.cpp` wrapped every function the same
// way.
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

// `malloc`, not `new[]`: `pidroid_chat_string_free` is a plain `std::free`, so
// the Rust side never has to know which C++ allocator ran. Returns NULL on OOM,
// which every caller treats as "no message available" rather than as a second
// failure mode.
char * dup_str(const std::string & s) {
    char * out = static_cast<char *>(std::malloc(s.size() + 1));
    if (out != nullptr) {
        std::memcpy(out, s.c_str(), s.size() + 1);
    }
    return out;
}

void set_err(char ** out_err, const std::string & message) {
    if (out_err != nullptr) {
        *out_err = dup_str(message);
    }
}

// The `guarded` variant every real entry point uses: clears `*out_err` up
// front, runs the body, and turns any escaping exception into a return code
// plus a message. `on_error` is a parameter rather than a constant so
// `pidroid_chat_parse` can report PIDROID_CHAT_ERR_PARSE — "does not parse
// yet", which is normal mid-stream — instead of a hard failure.
template <typename Fn>
int guarded_out(char ** out_err, int on_error, Fn && fn) {
    if (out_err != nullptr) {
        *out_err = nullptr;
    }
    try {
        return fn();
    } catch (const std::exception & e) {
        set_err(out_err, e.what());
        return on_error;
    } catch (...) {
        set_err(out_err, "unknown C++ exception in the chat shim");
        return on_error;
    }
}

// ---------------------------------------------------------------------------
// JSON <-> common_chat_* marshalling.
//
// Hand-written rather than routed through `*_oaicompat`, for one reason that
// matters: `pidroid_chat_parse`'s output is fed straight back into
// `pidroid_chat_compute_diffs` as `prev_msg_json` on the next token. If the
// round trip were lossy in ANY field, `compute_diffs` would see a message that
// differs from the one it actually produced and would emit deltas the model
// never generated (or, for `tool_calls`, throw "Invalid diff: now finding less
// tool calls"). Symmetry here is a correctness requirement, not tidiness.
// ---------------------------------------------------------------------------

std::string get_str(const json & j, const char * key) {
    if (!j.is_object()) {
        return std::string();
    }
    auto it = j.find(key);
    if (it == j.end() || it->is_null()) {
        return std::string();
    }
    return it->get<std::string>();
}

bool get_bool(const json & j, const char * key, bool fallback) {
    if (!j.is_object()) {
        return fallback;
    }
    auto it = j.find(key);
    if (it == j.end() || it->is_null()) {
        return fallback;
    }
    return it->get<bool>();
}

common_chat_msg msg_from_json(const json & j) {
    common_chat_msg msg;
    msg.role              = get_str(j, "role");
    msg.content           = get_str(j, "content");
    msg.reasoning_content = get_str(j, "reasoning_content");
    msg.tool_name         = get_str(j, "tool_name");
    msg.tool_call_id      = get_str(j, "tool_call_id");

    auto parts = j.find("content_parts");
    if (parts != j.end() && parts->is_array()) {
        for (const auto & part : *parts) {
            common_chat_msg_content_part p;
            p.type = get_str(part, "type");
            p.text = get_str(part, "text");
            msg.content_parts.push_back(p);
        }
    }

    auto calls = j.find("tool_calls");
    if (calls != j.end() && calls->is_array()) {
        for (const auto & call : *calls) {
            common_chat_tool_call tc;
            tc.name      = get_str(call, "name");
            tc.arguments = get_str(call, "arguments");
            tc.id        = get_str(call, "id");
            msg.tool_calls.push_back(tc);
        }
    }
    return msg;
}

json tool_call_to_json(const common_chat_tool_call & tc) {
    return json{ { "name", tc.name }, { "arguments", tc.arguments }, { "id", tc.id } };
}

json msg_to_json(const common_chat_msg & msg) {
    json parts = json::array();
    for (const auto & p : msg.content_parts) {
        parts.push_back(json{ { "type", p.type }, { "text", p.text } });
    }
    json calls = json::array();
    for (const auto & tc : msg.tool_calls) {
        calls.push_back(tool_call_to_json(tc));
    }
    return json{
        { "role",              msg.role              },
        { "content",           msg.content           },
        { "content_parts",     parts                 },
        { "tool_calls",        calls                 },
        { "reasoning_content", msg.reasoning_content },
        { "tool_name",         msg.tool_name         },
        { "tool_call_id",      msg.tool_call_id      },
    };
}

common_chat_format format_from_int(int value) {
    if (value < 0 || value >= COMMON_CHAT_FORMAT_COUNT) {
        throw std::runtime_error("chat_format " + std::to_string(value) + " is out of range");
    }
    return static_cast<common_chat_format>(value);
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
        // that `common_chat_parse` links and returns a message — but the real
        // path in `pidroid_chat_parse` below DOES round-trip the arena through
        // `common_peg_arena::load()`, or every parse would silently degrade to
        // content-only.
        common_chat_parser_params parser_params(params);

        common_chat_msg parsed = common_chat_parse("hello", /*is_partial=*/false, parser_params);

        return static_cast<int>(!params.prompt.empty()) + static_cast<int>(!parsed.role.empty());
    }, -2);
}

extern "C" int pidroid_chat_templates_init(const struct llama_model * model,
                                           const char *               template_override,
                                           void **                    out_tmpls,
                                           char **                    out_err) {
    return guarded_out(out_err, PIDROID_CHAT_ERR_FAILED, [&]() -> int {
        if (out_tmpls == nullptr) {
            set_err(out_err, "out_tmpls must not be NULL");
            return PIDROID_CHAT_ERR_FAILED;
        }
        const std::string override_src =
            template_override == nullptr ? std::string() : std::string(template_override);

        // Not defensive politeness: with model == NULL, chat.cpp reads no vocab
        // and both `bos_token` and `eos_token` render as empty strings in the
        // Jinja template, which corrupts the prompt in a way nothing downstream
        // reports. `common_chat_templates_init` itself only GGML_ASSERTs on a
        // NULL model when there is no template override to fall back on, so
        // without this check the degraded case is the *silent* one. The
        // override-only path stays reachable for the model-free unit tests
        // (`ChatTemplates::for_tests`) and is documented as such in
        // chat_shim.h; production always passes the real model.
        if (model == nullptr && override_src.empty()) {
            set_err(out_err,
                    "model must not be NULL without a template_override — a NULL model silently "
                    "loses the vocab's BOS/EOS tokens (see chat_shim.h)");
            return PIDROID_CHAT_ERR_FAILED;
        }
        common_chat_templates_ptr tmpls = common_chat_templates_init(model, override_src);
        if (!tmpls) {
            set_err(out_err, "common_chat_templates_init returned NULL");
            return PIDROID_CHAT_ERR_FAILED;
        }
        // Ownership moves to the caller, who must call
        // pidroid_chat_templates_free exactly once.
        *out_tmpls = static_cast<void *>(tmpls.release());
        return PIDROID_CHAT_OK;
    });
}

extern "C" void pidroid_chat_templates_free(void * tmpls) {
    if (tmpls != nullptr) {
        common_chat_templates_free(static_cast<common_chat_templates *>(tmpls));
    }
}

extern "C" int pidroid_chat_templates_apply(const void * tmpls,
                                            const char * inputs_json,
                                            char **      out_result_json,
                                            char **      out_err) {
    return guarded_out(out_err, PIDROID_CHAT_ERR_FAILED, [&]() -> int {
        if (tmpls == nullptr || inputs_json == nullptr || out_result_json == nullptr) {
            set_err(out_err, "tmpls, inputs_json and out_result_json must not be NULL");
            return PIDROID_CHAT_ERR_FAILED;
        }

        const json j = json::parse(inputs_json);

        common_chat_templates_inputs inputs;
        auto messages = j.find("messages");
        if (messages != j.end() && messages->is_array()) {
            for (const auto & m : *messages) {
                inputs.messages.push_back(msg_from_json(m));
            }
        }
        auto tools = j.find("tools");
        if (tools != j.end() && tools->is_array()) {
            for (const auto & t : *tools) {
                common_chat_tool tool;
                tool.name        = get_str(t, "name");
                tool.description = get_str(t, "description");
                tool.parameters  = get_str(t, "parameters");
                inputs.tools.push_back(tool);
            }
        }

        inputs.grammar     = get_str(j, "grammar");
        inputs.json_schema = get_str(j, "json_schema");

        const std::string tool_choice = get_str(j, "tool_choice");
        if (!tool_choice.empty()) {
            inputs.tool_choice = common_chat_tool_choice_parse_oaicompat(tool_choice);
        }

        // Defaults chosen to match `common_chat_templates_inputs`'s own, so an
        // absent key never means something different from an absent field.
        inputs.add_generation_prompt = get_bool(j, "add_generation_prompt", true);
        inputs.use_jinja             = get_bool(j, "use_jinja", true);
        inputs.parallel_tool_calls   = get_bool(j, "parallel_tool_calls", false);
        inputs.enable_thinking       = get_bool(j, "enable_thinking", true);
        inputs.add_bos               = get_bool(j, "add_bos", false);
        inputs.add_eos               = get_bool(j, "add_eos", false);
        inputs.force_pure_content    = get_bool(j, "force_pure_content", false);

        // The single most consequential line in this function. `reasoning_format`
        // is what decides, at TEMPLATE-APPLY time, whether the generated PEG
        // parser separates reasoning out into `msg.reasoning_content` or leaves
        // it inline in `msg.content` (chat.cpp:964 and friends:
        // `extract_reasoning = inputs.reasoning_format != COMMON_REASONING_FORMAT_NONE`).
        // The struct default is NONE, and NONE means every `<think>` block lands
        // in the answer text. `common_chat_parser_params::reasoning_format` at
        // parse time does NOT fix that up — `common_chat_peg_parse` never reads
        // it — so it has to be right here or not at all.
        const std::string reasoning_format = get_str(j, "reasoning_format");
        if (!reasoning_format.empty()) {
            inputs.reasoning_format = common_reasoning_format_from_name(reasoning_format);
        }

        auto kwargs = j.find("chat_template_kwargs");
        if (kwargs != j.end() && kwargs->is_object()) {
            for (auto it = kwargs->begin(); it != kwargs->end(); ++it) {
                // Values are pre-serialized JSON *text*: chat.cpp does
                // `json::parse(el.second)` on them, so a bare string here would
                // have to arrive already quoted.
                inputs.chat_template_kwargs[it.key()] = it.value().get<std::string>();
            }
        }

        const common_chat_params params = common_chat_templates_apply(
            static_cast<const common_chat_templates *>(tmpls), inputs);

        json triggers = json::array();
        for (const auto & trigger : params.grammar_triggers) {
            triggers.push_back(json{
                { "type",  static_cast<int>(trigger.type) },
                { "value", trigger.value                  },
                { "token", trigger.token                  },
            });
        }

        const json result = json{
            { "prompt",             params.prompt                   },
            { "grammar",            params.grammar                  },
            { "grammar_lazy",       params.grammar_lazy             },
            { "generation_prompt",  params.generation_prompt        },
            { "format",             static_cast<int>(params.format) },
            { "supports_thinking",  params.supports_thinking        },
            { "thinking_start_tag", params.thinking_start_tag       },
            { "thinking_end_tag",   params.thinking_end_tag         },
            { "grammar_triggers",   triggers                        },
            { "preserved_tokens",   params.preserved_tokens         },
            { "additional_stops",   params.additional_stops         },
            // LANDMINE 2 (T5-D): the PEG arena, `common_peg_arena::save()`d by
            // chat.cpp. `pidroid_chat_parse` must get this back or every parse
            // falls through to the "no parser definition detected, assuming pure
            // content parser" branch of common_chat_peg_parse — with no error of
            // any kind, just tool calls that never appear.
            { "parser",             params.parser                   },
        };

        *out_result_json = dup_str(result.dump());
        if (*out_result_json == nullptr) {
            set_err(out_err, "out of memory serializing the chat template result");
            return PIDROID_CHAT_ERR_FAILED;
        }
        return PIDROID_CHAT_OK;
    });
}

extern "C" int pidroid_chat_parse(const char * input,
                                  bool         is_partial,
                                  int          chat_format,
                                  bool         parse_tool_calls,
                                  const char * parser_data,
                                  const char * generation_prompt,
                                  char **      out_msg_json,
                                  char **      out_err) {
    // _FAILED is the outer default, and PIDROID_CHAT_ERR_PARSE is scoped to the
    // one call that can legitimately fail: `common_chat_peg_parse` THROWS when
    // the input does not parse and no partial AST was captured, and mid-stream
    // that is the normal state of affairs for the first few tokens of a turn.
    // The Rust caller responds to _PARSE by keeping its previous message and
    // carrying on, so a fault that is NOT a parse failure — an out-of-range
    // chat_format, a corrupt PEG arena, an nlohmann error — must not borrow
    // that code, or a real defect becomes an entire turn that silently emits
    // nothing.
    return guarded_out(out_err, PIDROID_CHAT_ERR_FAILED, [&]() -> int {
        if (input == nullptr || out_msg_json == nullptr) {
            set_err(out_err, "input and out_msg_json must not be NULL");
            return PIDROID_CHAT_ERR_FAILED;
        }

        common_chat_parser_params params;
        params.format            = format_from_int(chat_format);
        params.parse_tool_calls  = parse_tool_calls;
        params.generation_prompt =
            generation_prompt == nullptr ? std::string() : std::string(generation_prompt);

        // LANDMINE 2 (T5-D). `common_chat_parser_params`'s converting
        // constructor from `common_chat_params` (chat.h:239) copies ONLY
        // `format` and `generation_prompt` — the arena is a separate field and
        // is not carried. Without this `load`, `common_chat_peg_parse` sees an
        // empty arena, substitutes `p.content(p.rest())`, and returns the whole
        // turn as plain content: no exception, no error, no tool calls, ever.
        if (parser_data != nullptr && parser_data[0] != '\0') {
            params.parser.load(parser_data);
        }

        common_chat_msg msg;
        try {
            msg = common_chat_parse(std::string(input), is_partial, params);
        } catch (const std::exception & e) {
            // The narrow arm: this input does not parse (yet). Everything
            // before and after this try block still reports _FAILED via
            // `guarded_out`.
            set_err(out_err, e.what());
            return PIDROID_CHAT_ERR_PARSE;
        }

        *out_msg_json = dup_str(msg_to_json(msg).dump());
        if (*out_msg_json == nullptr) {
            set_err(out_err, "out of memory serializing the parsed message");
            return PIDROID_CHAT_ERR_FAILED;
        }
        return PIDROID_CHAT_OK;
    });
}

extern "C" int pidroid_chat_compute_diffs(const char * prev_msg_json,
                                          const char * new_msg_json,
                                          char **      out_diffs_json,
                                          char **      out_err) {
    return guarded_out(out_err, PIDROID_CHAT_ERR_FAILED, [&]() -> int {
        if (prev_msg_json == nullptr || new_msg_json == nullptr || out_diffs_json == nullptr) {
            set_err(out_err, "prev_msg_json, new_msg_json and out_diffs_json must not be NULL");
            return PIDROID_CHAT_ERR_FAILED;
        }

        const common_chat_msg prev = msg_from_json(json::parse(prev_msg_json));
        const common_chat_msg next = msg_from_json(json::parse(new_msg_json));

        // LANDMINE 1 (T5-D): `common_chat_msg_diff_to_json_oaicompat` is gone
        // from `common` (it moved into llama.cpp's server, which is the change
        // that triggered the crate dropping the API). There is no drop-in, so
        // the four fields of chat.h:131 are serialized by hand below. That is
        // arguably an improvement: our wire type is `LlmEvent`, not an OpenAI
        // SSE delta, so nothing forces us into that shape.
        json diffs = json::array();
        for (const auto & diff : common_chat_msg_diff::compute_diffs(prev, next)) {
            diffs.push_back(json{
                { "reasoning_content_delta", diff.reasoning_content_delta },
                { "content_delta",           diff.content_delta           },
                // npos is the "no tool call in this diff" sentinel; -1 is its
                // JSON spelling (SIZE_MAX does not survive a JS-side reader).
                { "tool_call_index",
                  diff.tool_call_index == std::string::npos
                      ? json(-1)
                      : json(static_cast<long long>(diff.tool_call_index)) },
                { "tool_call_delta", tool_call_to_json(diff.tool_call_delta) },
            });
        }

        *out_diffs_json = dup_str(diffs.dump());
        if (*out_diffs_json == nullptr) {
            set_err(out_err, "out of memory serializing the chat diffs");
            return PIDROID_CHAT_ERR_FAILED;
        }
        return PIDROID_CHAT_OK;
    });
}

// Pairs with `std::malloc` in `dup_str` — every out-param in this file is
// allocated there, so the Rust side can free every string through this one
// function without knowing which C++ allocator produced it.
extern "C" void pidroid_chat_string_free(char * ptr) {
    std::free(ptr);
}
