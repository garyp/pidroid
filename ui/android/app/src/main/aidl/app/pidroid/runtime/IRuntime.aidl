// The JS runtime's isolated process (Phase 4): RuntimeService implements it, RuntimeClient binds
// it. Frames move through pipes, never in a Parcel.
package app.pidroid.runtime;

interface IRuntime {
    /**
     * `"<pid> <oom_score_adj>"`: the child's own pid and its `/proc/self/oom_score_adj`, for the
     * lifecycle self-test (M5) and the pid `RuntimeClient.spawn` hands Rust. Self-reported by
     * the child, so test evidence only: nothing kills or signals by this pid (preflight F11).
     */
    String probe();

    /**
     * Starts serving one child of `kind` (0: a sandbox job, Rust's `ChildKind::Sandbox`; 1: the
     * agent's runtime, `ChildKind::Runtime`): reads
     * frames from `input` and writes frames to `output`, on a thread of its own, and returns at
     * once. The process exits when the job or the runtime ends, at the end of `input` and on a bad frame. A
     * second call throws.
     */
    void serve(in ParcelFileDescriptor input, in ParcelFileDescriptor output, int kind);

    /**
     * The child's own PSS in KiB (`Debug.getPss()`), for the split's perf record (Phase 4 Task 11,
     * M4): the main process cannot read an isolated process's memory. Self-reported by the child,
     * so a hostile number: nothing decides anything by it.
     */
    long memory();
}
