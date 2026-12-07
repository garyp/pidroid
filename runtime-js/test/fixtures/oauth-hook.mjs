// A Node module hook that records every import specifier the process resolves, one per line, into the file named by
// PIDROID_RESOLVE_LOG. Use: `node --import ./test/fixtures/oauth-hook.mjs script.mjs`. The hook runs on its own thread
// (`module.register`), so it appends synchronously to a file the test reads back.
import { register } from "node:module";
import { isMainThread } from "node:worker_threads";
import { appendFileSync } from "node:fs";

if (isMainThread) register(import.meta.url);

export async function resolve(specifier, context, next) {
  if (process.env.PIDROID_RESOLVE_LOG) appendFileSync(process.env.PIDROID_RESOLVE_LOG, `${specifier} <- ${context.parentURL}\n`);
  return next(specifier, context);
}
