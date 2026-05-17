export async function lock(
  _path: string,
  _opts?: unknown,
): Promise<() => Promise<void>> {
  return () => Promise.resolve();
}

export async function unlock(_path: string): Promise<void> {}

export function lockSync(_path: string, _opts?: unknown): () => void {
  return () => {};
}

export function unlockSync(_path: string): void {}

export async function check(_path: string, _opts?: unknown): Promise<boolean> {
  return false;
}

export function checkSync(_path: string, _opts?: unknown): boolean {
  return false;
}

export default { lock, unlock, lockSync, unlockSync, check, checkSync };
