// `pidroid:model`: the fetch an extension's model provider uses to reach its API. `providerFetch(id)` is the global
// `fetch` with `x-pidroid-provider: <id>` set on every request. Egress reads that tag to attribute the hop to the
// provider the extension declared, and decides from the provider's declared origins whether the hop and any key it
// carries may go. The `ext-` check below only catches a typo early: egress is the control. It confines a tagged hop to
// the named provider's origins and sends a key only where that provider's binding allows. PiDroid does not patch the
// global `fetch`; a provider opts in by using this one. Each extension imports its own instance (build-plugin.mjs; Rust's loader for installed ones).

/** The request header egress reads to attribute a hop to an extension provider. */
export const PROVIDER_HEADER = "x-pidroid-provider";

export function bind(ext: string): {
  /** The extension this instance is bound to. */
  readonly ext: string;
  /**
   * A `fetch` that tags every request with provider `id` (a declared extension provider id, `ext-` and a name). A
   * caller-set `x-pidroid-provider` header is replaced. Throws `TypeError` for an id that does not start with `ext-`.
   */
  providerFetch(id: string): typeof fetch;
} {
  return {
    ext,
    providerFetch(id) {
      if (typeof id !== "string" || !id.startsWith("ext-")) {
        throw new TypeError(`providerFetch: provider id must start with "ext-", got ${JSON.stringify(id)}`);
      }
      return (input, init) => {
        // The headers of a `Request` input are the base; `init.headers` replaces them, as `fetch` does.
        const headers = new Headers(init?.headers ?? (input instanceof Request ? input.headers : undefined));
        headers.set(PROVIDER_HEADER, id);
        return globalThis.fetch(input, { ...init, headers });
      };
    },
  };
}
