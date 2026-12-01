import { AskBeforeSharing } from "./ask-before-sharing.ts";

export function run(): void {
  if (AskBeforeSharing.name !== "ask-before-sharing") throw new Error(`unexpected name ${AskBeforeSharing.name}`);
}
