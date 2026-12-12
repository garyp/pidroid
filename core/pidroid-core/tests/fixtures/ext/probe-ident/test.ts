import { ProbeIdent } from "./index.ts";

export function run(): void {
  if (ProbeIdent.name !== "probe-ident") throw new Error(`unexpected name ${ProbeIdent.name}`);
}
