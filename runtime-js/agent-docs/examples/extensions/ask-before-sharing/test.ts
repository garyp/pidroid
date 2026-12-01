import { AskBeforeSharing } from "./index.ts";

export function run(): void {
  if (AskBeforeSharing.name !== "ask-before-sharing") throw new Error(`unexpected name ${AskBeforeSharing.name}`);
}
