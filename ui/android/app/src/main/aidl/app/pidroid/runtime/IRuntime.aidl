// The JS runtime's isolated process (Phase 4): RuntimeService implements it, RuntimeClient binds
// it. Task 1 has only the lifecycle probe; Task 7 adds
// `void serve(in ParcelFileDescriptor input, in ParcelFileDescriptor output, int kind)`.
package app.pidroid.runtime;

interface IRuntime {
    /**
     * `"<pid> <oom_score_adj>"`: the child's own pid and its `/proc/self/oom_score_adj`, for the
     * lifecycle self-test (M5). Self-reported by the child, so test evidence only: nothing kills
     * or signals by this pid (preflight F11).
     */
    String probe();
}
