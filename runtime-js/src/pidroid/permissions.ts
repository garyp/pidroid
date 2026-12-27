// `pidroid:permissions`: what an extension's `export const permissions` builds its requests with.
import { fsFolderRequest, fsRequest, namedRequest, netRequest } from "../approvals.ts";

export function bind(ext: string): {
  /** The extension this instance is bound to. */
  readonly ext: string;
  netRequest: typeof netRequest;
  fsRequest: typeof fsRequest;
  fsFolderRequest: typeof fsFolderRequest;
  namedRequest: typeof namedRequest;
} {
  return { ext, netRequest, fsRequest, fsFolderRequest, namedRequest };
}
