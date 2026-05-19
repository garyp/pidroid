// src/agent/wasi-process-table.ts
//
// Minimal ProcessState stub for Phase 3c/T1. T2 will flesh this out with
// full fd table, chdir support, and env mutation.
//
// Contract: tool-worker/entry.ts must call setProcessState() before any
// extended syscall is dispatched; getProcessState() throws if it hasn't.

// T2 will flesh this out. T1 ships a minimal type to satisfy compilation.
export interface ProcessState {
  pid: number;
  cwd: string;
  env: Map<string, string>;
}

let _processState: ProcessState | null = null;

export function setProcessState(state: ProcessState): void {
  _processState = state;
}

export function getProcessState(): ProcessState {
  if (!_processState) {
    throw new Error(
      "ProcessState not initialized — tool-worker entry must call setProcessState before any extended syscall",
    );
  }
  return _processState;
}
