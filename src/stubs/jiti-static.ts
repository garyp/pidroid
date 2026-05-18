// Stub for jiti/static — exports the symbols pi-coding-agent's bundler needs.
// PiDroid doesn't use the actual package in Phase 4a; calls throw clearly.

const notAvailable = (name: string): ((...args: unknown[]) => never) =>
  (..._args: unknown[]): never => {
    throw new Error(`jiti/static.${name} is not available in PiDroid's WebView runtime`);
  };

export const createJiti = notAvailable("createJiti");

export default { createJiti };
