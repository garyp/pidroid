// `pidroid:permissions`: what an extension's `export const permissions` builds its requests with.
import { extRequest, fsFolderRequest, fsRequest, netRequest, type PermissionCard, type Request } from "../approvals.ts";

export function bind(ext: string): {
  /** The extension this instance is bound to. */
  readonly ext: string;
  netRequest: typeof netRequest;
  fsRequest: typeof fsRequest;
  fsFolderRequest: typeof fsFolderRequest;
  /** A request for a permission of this extension's own, on `path` below `/ext/<extension>` (`../approvals.ts`). */
  extRequest(verb: "read" | "write" | "call", path: string[], card: PermissionCard, net?: { method: string; url: string }): Request;
} {
  return { ext, netRequest, fsRequest, fsFolderRequest, extRequest: (verb, path, card, net) => extRequest(ext, verb, path, card, net) };
}
