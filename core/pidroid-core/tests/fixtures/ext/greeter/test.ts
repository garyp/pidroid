import { Greeter } from "./index.ts";

export function run(): void {
  if (Greeter.name !== "greeter") throw new Error(`unexpected name ${Greeter.name}`);
}
