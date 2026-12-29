// The trusted side's bundle: it runs in a process of its own (Android's isolated `:trusted` service), separate from the
// agent's runtime, and answers pings. `core/runtime/build.rs` compiles it to bytecode that ships inside the runtime's
// library. Builds that start the process put generated filler after it, so the loaded code has a realistic size.

/** scripts/release-check.sh finds the bundle in the release's library by this string. */
export const bundleMarker = "pidroid-trusted-bundle";

/** The reply to a ping: its payload, unchanged. */
export function ping(payload) {
  return payload;
}
