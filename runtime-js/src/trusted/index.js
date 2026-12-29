// The trusted side's bundle: it runs in a process of its own (Android's isolated `:trusted` service), separate from the
// agent's runtime, and answers pings. `core/runtime/build.rs` compiles it to bytecode that ships inside the runtime's
// library, with generated filler after it so the loaded code has a realistic size.

/** The reply to a ping: its payload, unchanged. */
export function ping(payload) {
  return payload;
}
