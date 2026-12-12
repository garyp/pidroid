// A fake Rust host table for tests. `src/host.ts` takes `globalThis.__host` off the global as it loads, so a test
// installs this delegating table before importing a bundle that contains it, then swaps the functions behind it.
let table = {};

/** Sets `globalThis.__host` to a table that delegates to the one `useHost` set; call it before each bundle import. */
export function installFakeHost() {
  globalThis.__host = new Proxy({}, { get: (_t, name) => table[name] });
}

/** The host functions, by name, that the installed table answers from now on. */
export function useHost(functions) {
  table = functions;
}
