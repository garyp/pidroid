// `pidroid:model`: the fetch an extension's model provider uses to reach its API. `providerFetch(id)` is the global
// `fetch` with `x-pidroid-provider: <id>` set on every request. Egress reads that tag to attribute the hop to the
// provider the extension declared, and decides from the provider's declared origins whether the hop and any key it
// carries may go. The `ext-` check below only catches a typo early: egress is the control. It confines a tagged hop to
// the named provider's origins and sends a key only where that provider's binding allows. PiDroid does not patch the
// global `fetch`; a provider opts in by using this one. Each extension imports its own instance (build-plugin.mjs; Rust's loader for installed ones).

/** The request header egress reads to attribute a hop to an extension provider. */
export const PROVIDER_HEADER = "x-pidroid-provider";

/** Where `providerKey` reads a placeholder: the runtime's provider set (`setKeyLookup`), nothing until it is set. */
let keyLookup: (ext: string, id: string) => string | undefined = () => undefined;

/** Points `providerKey` at the runtime's provider set (harness-adapter, at boot). */
export function setKeyLookup(lookup: (ext: string, id: string) => string | undefined): void {
  keyLookup = lookup;
}

function checkId(fn: string, id: unknown): asserts id is string {
  if (typeof id !== "string" || !id.startsWith("ext-")) {
    throw new TypeError(`${fn}: provider id must start with "ext-", got ${JSON.stringify(id)}`);
  }
}

export function bind(ext: string): {
  /** The extension this instance is bound to. */
  readonly ext: string;
  /**
   * A `fetch` that tags every request with provider `id` (a declared extension provider id, `ext-` and a name). A
   * caller-set `x-pidroid-provider` header is replaced. Throws `TypeError` for an id that does not start with `ext-`.
   */
  providerFetch(id: string): typeof fetch;
  /**
   * Provider `id`'s key placeholder (`pidroid-secret:provider-<id>`) while its key is stored and this extension declares
   * `id`; `undefined` otherwise. With a key stored, egress refuses a request that names the provider by its tag alone on
   * an origin its key may go to, so a request there that pi-ai does not make (a model list, an attestation) puts this in
   * the key's header. Throws `TypeError` for an id that does not start with `ext-`.
   */
  providerKey(id: string): string | undefined;
} {
  return {
    ext,
    providerFetch(id) {
      checkId("providerFetch", id);
      return (input, init) => {
        // The headers of a `Request` input are the base; `init.headers` replaces them, as `fetch` does.
        const headers = new Headers(init?.headers ?? (input instanceof Request ? input.headers : undefined));
        headers.set(PROVIDER_HEADER, id);
        return globalThis.fetch(input, { ...init, headers });
      };
    },
    providerKey(id) {
      checkId("providerKey", id);
      return keyLookup(ext, id);
    },
  };
}
