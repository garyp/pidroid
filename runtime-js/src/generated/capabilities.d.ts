/* Generated from core/schema/capabilities.schema.json by `npm run gen:types`. Do not edit. */

/**
 * A capability an extension asks for, with the parameters of one use (spec §6.3, §7.3). Each variant's description is its approval-card template: {field} is replaced by that field's value; of alternatives separated by " | ", the first whose fields are all given is used.
 */
export type CapabilityRequest =
  FsRequest | NetRequest | SecretRequest | DbRequest | SurfaceRequest | DeviceRequest | ModelRequest | McpRequest;
/**
 * A VFS mount.
 */
export type Mount = "/files" | "/inbox" | "/workspace" | "/extensions" | "/shared";
/**
 * A file access.
 */
export type FsOp = "read" | "write";
/**
 * A device action.
 */
export type DeviceOp = "share" | "intents.open" | "notify.post";

/**
 * {op} files at {path}
 */
export interface FsRequest {
  kind: "fs";
  mount: Mount;
  op: FsOp;
  path: string;
}
/**
 * Make a {method} request to {url} | Connect to {origin}
 */
export interface NetRequest {
  kind: "net";
  origin: string;
  method?: string;
  url?: string;
}
/**
 * Use the secret {name} in requests to its own origins
 */
export interface SecretRequest {
  kind: "secret";
  name: string;
}
/**
 * Store data in the {namespace} database
 */
export interface DbRequest {
  kind: "db";
  namespace: string;
}
/**
 * Update its surface
 */
export interface SurfaceRequest {
  kind: "surface";
}
/**
 * Use the device action {op}
 */
export interface DeviceRequest {
  kind: "device";
  op: DeviceOp;
  args?: {
    [k: string]: unknown;
  };
}
/**
 * Send requests to the model provider {provider}
 */
export interface ModelRequest {
  kind: "model";
  provider: string;
}
/**
 * Call the tool {tool} on the MCP server {server}
 */
export interface McpRequest {
  kind: "mcp";
  server: string;
  tool: string;
}
