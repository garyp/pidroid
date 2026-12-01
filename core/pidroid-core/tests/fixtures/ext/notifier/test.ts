import { Notifier } from "./index.ts";

export function run(): void {
  if (Notifier.name !== "notifier") throw new Error(`unexpected name ${Notifier.name}`);
}
