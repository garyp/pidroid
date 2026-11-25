// Stubs with the final (Task 8) signatures; bodies arrive in later tasks.
const nyi = (): never => {
  throw new Error("not implemented");
};

export async function boot(_cfg: { dbName: string; modelId: string }): Promise<void> {
  nyi();
}
export async function submit(_text: string, _requestId: string): Promise<void> {
  nyi();
}
export async function resume(): Promise<void> {
  nyi();
}
export async function transcript(): Promise<{ role: "user" | "assistant"; text: string }[]> {
  return nyi();
}
export async function restartCount(): Promise<number> {
  return nyi();
}
