// Connections to the configured HTTP MCP servers (plan 2e Task 5, decisions 5, 9 and 15), ported from pi-coding-agent
// 1.8.0 `dist/extensions/mcp/runtime.js` (`McpServerConnection`) for Streamable HTTP only: no stdio, no OAuth flow, no
// roots, no `subscriptions/listen` and no server-to-client GET stream (`openGetStream: false`), so the tools are listed
// on each (re)connect. The transport's `fetch` is PiDroid's call-naming fetch over the global one, which is Rust's egress:
// Rust checks every request body and puts the server's token in its header (Task 4). Nothing here is a security check.
//
// A server the user signed in to (`auth: "oauth"`, Phase 5 Task 11) gets pi-mcp's `AuthProvider` hook
// (`PM/auth-provider.d.ts`), which upstream's `createMcpAuthProvider` fills with the tokens themselves
// (`PMO/auth-provider.js` L59–L66). PiDroid's holds none: `token()` resolves `undefined`, so the entry's placeholder
// header stays (`buildHeaders`, `PM/transports/streamable-http.js` L372–L383), and on a 401 (or a 403
// `insufficient_scope`) `onUnauthorized` asks Rust (`mcp_unauthorized`), which decides from the answer egress read
// itself whether to renew. The transport then retries the request once (`authorizedFetch`, L343–L366).
import {
  McpAuthRequiredError,
  McpClient,
  McpHttpError,
  McpSessionExpiredError,
  StreamableHttpTransport,
  type AuthProvider,
  type CallToolResult,
  type McpFetch,
  type Tool,
  type UnauthorizedContext,
} from "@earendil-works/pi-mcp";
import pkg from "./package.json";

/**
 * A configured server, as Rust hands it to the runtime; `headers` carry the token's placeholder, never the token.
 * `askAlways` ("Ask before every tool") and `localNetwork` are display and replay hints only: Rust's egress enforces
 * both. Any change of the entry replaces the server's connection (index.ts `apply`).
 */
export type McpServerEntry = {
  name: string;
  url: string;
  description: string;
  headers: Record<string, string>;
  askAlways: boolean;
  localNetwork: boolean;
  /** Which kind of server this is; a missing value means `"http"`. */
  kind?: "http" | "anytype";
  /**
   * The server's state lives in one MCP session (Anytype's `find` handles), so an expired session is never retried
   * on a new one. A missing value means `false`.
   */
  sessionScoped?: boolean;
  /** Bumped by Rust on every reinstall: a same-URL reinstall changes the entry, so it replaces the connection. */
  install?: number;
  /** `"oauth"`: the user signed in to the server, whose 401s Rust handles (`mcp_unauthorized`). */
  auth?: "oauth";
};

/** Rust's answer to a 401 of a signed-in server (`mcp_unauthorized`): retry once, or the user must sign in (`text`). */
export type UnauthorizedAnswer = { retry: boolean; text?: string };

/** Asks Rust about a 401 of server `server` (index.ts: host function `mcp_unauthorized`). */
export type AskUnauthorized = (server: string) => Promise<UnauthorizedAnswer>;

/** The server needs the user to sign in; the message is Rust's text for the agent. */
export class McpSignInNeededError extends Error {
  constructor(message: string) {
    super(message);
    this.name = "McpSignInNeededError";
  }
}

/**
 * The `AuthProvider` of signed-in server `server`: no token (Rust's egress puts it in the placeholder's place), and a
 * 401 asks Rust. `{retry: true}` lets the transport retry once; `{retry: false, text}` throws `McpSignInNeededError`
 * with the text, which `signedOut` is told first. With no `text` the request fails as it would without the hook.
 */
export function createAuthProvider(server: string, ask: AskUnauthorized, signedOut: (text: string) => void = () => {}): AuthProvider {
  return {
    token: async () => undefined,
    async onUnauthorized(context: UnauthorizedContext): Promise<void> {
      const answer = await ask(server);
      if (answer.retry === true) return;
      if (typeof answer.text === "string" && answer.text !== "") {
        signedOut(answer.text);
        throw new McpSignInNeededError(answer.text);
      }
      const status = context.response.status;
      if (status === 401) throw new McpAuthRequiredError(context.response);
      throw new McpHttpError(status, `MCP server refused the request: HTTP ${status}`);
    },
  };
}

/** The error of a call on a session-scoped server whose session expired (Copy: "Agent, session restarted"). */
export const SESSION_RESTARTED =
  "The Anytype connection restarted, so the numbers from earlier find results no longer work. Run find again, or use full object ids.";

/**
 * The error of a call on the Anytype server whose connection was removed while it ran or before it started (Copy,
 * "Agent, not connected", in the `Reconnecting` state: Rust's `AnytypeState::agent_text`). Rust removes the server when
 * its link leaves `Ready` (a revoke, a port move, a lost listener), which closes the connection; the agent is told this,
 * never pi-mcp's "MCP connection closed" (final review I1).
 */
export const ANYTYPE_NOT_CONNECTED =
  "Anytype is not connected: Reconnecting… Ask the user to check Settings → MCP servers.";

/** Timeout of each request (upstream `DEFAULT_TIMEOUT_SECONDS`, `runtime.js` L19). */
export const REQUEST_TIMEOUT_MS = 60_000;
/** Timeout of `initialize` (or `server/discover`): a server that does not answer it is down. */
export const CONNECT_TIMEOUT_MS = 15_000;
/** Delays between attempts to connect after a transient error (upstream `CONNECT_RETRY_DELAYS_MS`, `runtime.js` L22). */
export const CONNECT_RETRY_DELAYS_MS = [250, 1000];
/** Largest JSON-RPC message read from a server (pi-mcp's default is 16 MiB, `transports/transport.js` L2). */
export const MAX_MESSAGE_BYTES = 4 * 1024 * 1024;

export type McpConnectionState = "connecting" | "connected" | "failed" | "closed";

/** The server is not connected, and connecting failed or the connection is closed; `reason` says why. */
export class McpNotConnectedError extends Error {
  constructor(
    message: string,
    readonly reason: string,
    /** The message is the whole text the agent gets (the sign-in text): no "is not connected" prefix. */
    readonly standalone = false,
  ) {
    super(message);
  }
}

function errorMessage(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

/**
 * Network failures and overloaded or restarting servers, which are worth another attempt. Upstream `isTransientError`,
 * pi-coding-agent 1.8.0 `runtime.js` L38–43.
 */
function isTransientError(error: unknown): boolean {
  if (error instanceof McpHttpError) {
    return error.status === 408 || error.status === 429 || (error.status >= 500 && error.status !== 501);
  }
  return error instanceof TypeError;
}

/** Resolves after `ms`, or at once when `signal` aborts. */
function sleep(ms: number, signal: AbortSignal): Promise<void> {
  return new Promise(resolve => {
    if (signal.aborted) return resolve();
    const done = () => {
      clearTimeout(timer);
      signal.removeEventListener("abort", done);
      resolve();
    };
    const timer = setTimeout(done, ms);
    signal.addEventListener("abort", done, { once: true });
  });
}

/** One configured server. Reconnects lazily when a call finds the connection gone (upstream `McpServerConnection`). */
export class McpConnection {
  state: McpConnectionState = "connecting";
  /** Why the last connect failed, while `state` is `failed`. */
  error?: string;
  /** The tools of the last `tools/list`. */
  tools: Tool[] = [];
  /** Server instructions from `initialize`, trimmed; unset when empty. */
  instructions?: string;
  private client?: McpClient;
  private opening?: Promise<McpClient>;
  /** Aborted by `close()`; cancels a connect in progress, including the wait between retries. */
  private readonly shutdown = new AbortController();
  /** Rust's sign-in text, once a 401 of this signed-in server needs the user (`mcp_unauthorized`). */
  private signInText?: string;
  /** The last `mcp_unauthorized` asked, while a call may still be waiting for its answer. */
  private asking?: Promise<unknown>;

  /** `mcp_unauthorized` asked once a call found the connection closed with no answer pending (`callTool`). */
  private askedAfterClose?: Promise<unknown>;

  /** `unauthorized` asks Rust about a 401; it is used only for an entry with `auth: "oauth"` that is not Anytype's. */
  constructor(
    readonly entry: McpServerEntry,
    private readonly fetch: McpFetch,
    private readonly onChange: (c: McpConnection) => void,
    private readonly unauthorized?: AskUnauthorized,
  ) {}

  /** Whether this is a signed-in server whose 401s (and 403 `insufficient_scope`) ask Rust; never Anytype's. */
  private get asksRust(): boolean {
    return this.entry.auth === "oauth" && this.entry.kind !== "anytype" && this.unauthorized !== undefined;
  }

  /** The transport's `AuthProvider`: only a signed-in server's (the Anytype amendment: never Anytype's). */
  private authProvider(): AuthProvider | undefined {
    if (!this.asksRust || this.unauthorized === undefined) return undefined;
    const unauthorized = this.unauthorized;
    const ask: AskUnauthorized = server => {
      const answer = unauthorized(server);
      this.asking = answer;
      return answer;
    };
    return createAuthProvider(this.entry.name, ask, text => {
      this.signInText = text;
    });
  }

  private get closed(): boolean {
    return this.shutdown.signal.aborted;
  }

  /** Connects, or waits for the connect in progress; rejects with the reason when it fails. */
  async connect(): Promise<void> {
    await this.getClient();
  }

  /**
   * Calls tool `name`, reconnecting first when the connection is gone. Upstream `callTool` and `withClient`,
   * pi-coding-agent 1.8.0 `runtime.js` L189–191 and L207–237: a 404 for an expired session is retried once on a new
   * session (the server did not run it); other errors, transient ones included, are not retried, since the tool may
   * have run. A failed reconnect is an `McpNotConnectedError`.
   */
  async callTool(
    name: string,
    args: Record<string, unknown>,
    opts: { signal: AbortSignal; onProgress?: (text: string) => void },
  ): Promise<CallToolResult> {
    try {
      return await this.callToolOn(name, args, opts);
    } catch (error) {
      // The Anytype server's connection was removed (its link left `Ready`): the agent gets the Copy.
      if (this.entry.kind === "anytype" && this.closed) {
        throw new McpNotConnectedError(ANYTYPE_NOT_CONNECTED, "closed");
      }
      // Rust drops a server that needs a sign-in (`mcpChanged`), which may close the connection under the call before
      // Rust's answer arrives: the agent gets the sign-in text either way.
      if (this.closed && this.asking !== undefined) await this.asking.catch(() => undefined);
      // Or before the transport asked at all: egress marks a 403 `insufficient_scope` itself, so Rust's nudge can
      // close the connection before the 403 reaches `onUnauthorized` (review I1). Rust answers from its own record. An
      // earlier ask on this connection (a 401 Rust renewed) does not count: the line above waited for any pending one.
      if (this.closed && this.signInText === undefined) await this.askAfterClose();
      if (this.signInText !== undefined && (error instanceof McpSignInNeededError || this.closed)) {
        throw new McpSignInNeededError(this.signInText);
      }
      throw error;
    }
  }

  /** Asks `mcp_unauthorized` once for this closed connection; a `{retry: false, text}` answer sets the sign-in text. */
  private askAfterClose(): Promise<unknown> {
    if (!this.asksRust || this.unauthorized === undefined) return Promise.resolve();
    const unauthorized = this.unauthorized;
    this.askedAfterClose ??= unauthorized(this.entry.name).then(
      answer => {
        if (answer.retry !== true && typeof answer.text === "string" && answer.text !== "") this.signInText = answer.text;
      },
      () => undefined,
    );
    return this.askedAfterClose;
  }

  private async callToolOn(
    name: string,
    args: Record<string, unknown>,
    opts: { signal: AbortSignal; onProgress?: (text: string) => void },
  ): Promise<CallToolResult> {
    for (let attempt = 1; ; attempt++) {
      const client = await this.getClient();
      try {
        return await client.callTool(name, args, {
          signal: opts.signal,
          timeoutMs: REQUEST_TIMEOUT_MS,
          // pi-coding-agent 1.8.0 `tools.js` L92–95: the progress text shown.
          onProgress: progress => {
            const total = progress.total === undefined ? "" : `/${progress.total}`;
            opts.onProgress?.(progress.message ?? `Progress ${progress.progress}${total}`);
          },
        });
      } catch (error) {
        if (error instanceof McpSessionExpiredError && this.entry.sessionScoped === true) {
          // Handles from the old session mean nothing on a new one: detach it so the next call opens a new session.
          if (this.client === client) this.client = undefined;
          throw new Error(SESSION_RESTARTED);
        }
        if (error instanceof McpSessionExpiredError && attempt === 1) {
          // The old client is detached but not closed: closing would fail its other in-flight calls, which instead
          // get the same 404 and retry the same way (upstream L223–228).
          if (this.client === client) this.client = undefined;
          continue;
        }
        throw error;
      }
    }
  }

  /** Closes the connection for good; resolves once no transport is open, one still connecting included. */
  async close(): Promise<void> {
    // Upstream `close`, `runtime.js` L435–445.
    this.shutdown.abort();
    this.state = "closed";
    this.changed();
    const client = this.client;
    this.client = undefined;
    await Promise.all([client?.close().catch(() => undefined), this.opening?.catch(() => undefined)]);
  }

  /** Upstream `getClient`, `runtime.js` L179–188. */
  private getClient(): Promise<McpClient> {
    if (this.closed) {
      return Promise.reject(new McpNotConnectedError(`MCP server "${this.entry.name}" is not connected: closed`, "closed"));
    }
    if (this.client?.connectionState === "connected") return Promise.resolve(this.client);
    this.opening ??= this.open().finally(() => {
      this.opening = undefined;
    });
    return this.opening;
  }

  private changed(): void {
    this.onChange(this);
  }

  /**
   * Connects, retrying transient errors on `CONNECT_RETRY_DELAYS_MS`. Upstream `open`, pi-coding-agent 1.8.0
   * `runtime.js` L271–308, without its restart of stdio servers on the stateless revision.
   */
  private async open(): Promise<McpClient> {
    this.state = "connecting";
    this.changed();
    for (let attempt = 0; ; ) {
      try {
        return await this.connectOnce();
      } catch (error) {
        const delay = CONNECT_RETRY_DELAYS_MS[attempt++];
        if (this.closed || delay === undefined || !isTransientError(error)) throw this.connectFailed(error);
        await sleep(delay, this.shutdown.signal);
        if (this.closed) throw this.connectFailed(error);
      }
    }
  }

  /**
   * One attempt: `initialize`, then `tools/list` when the server offers tools. Upstream `connectOnce`, pi-coding-agent
   * 1.8.0 `runtime.js` L309–369 (client options L311–320; tools only with the capability L340–341), with PiDroid's
   * client identity (decision 15) and no roots, log level or `list_changed` handling (decision 9).
   */
  private async connectOnce(): Promise<McpClient> {
    const client = new McpClient({
      name: "pidroid",
      version: pkg.version,
      requestTimeoutMs: REQUEST_TIMEOUT_MS,
      connectTimeoutMs: CONNECT_TIMEOUT_MS,
    });
    // Closing the client fails its pending requests and closes the transport. Memoized, as upstream.
    let closing: Promise<void> | undefined;
    const closeClient = () => {
      closing ??= client.close().catch(() => undefined);
      return closing;
    };
    this.shutdown.signal.addEventListener("abort", closeClient, { once: true });
    try {
      const authProvider = this.authProvider();
      const transport = new StreamableHttpTransport({
        url: this.entry.url,
        headers: this.entry.headers,
        fetch: this.fetch,
        openGetStream: false,
        maxMessageBytes: MAX_MESSAGE_BYTES,
        ...(authProvider === undefined ? {} : { authProvider }),
      });
      await client.connect(transport);
      client.onClose(() => this.handleClientClose(client));
      const tools = client.serverCapabilities?.tools ? await client.listTools() : [];
      if (this.closed) throw new Error("shut down while connecting");
      if (client.connectionState !== "connected") throw new Error("connection closed during setup");
      this.client = client;
      this.tools = tools;
      this.instructions = client.instructions?.trim() || undefined;
      this.state = "connected";
      this.error = undefined;
      this.changed();
      return client;
    } catch (error) {
      await closeClient();
      throw error;
    } finally {
      this.shutdown.signal.removeEventListener("abort", closeClient);
    }
  }

  /**
   * Upstream `connectFailed`, `runtime.js` L370–379, without its sign-in flow: a server that needs the user to sign in
   * fails with Rust's text alone (`mcp_unauthorized`), which the status and the tool error carry.
   */
  private connectFailed(error: unknown): McpNotConnectedError {
    this.state = this.closed ? "closed" : "failed";
    const signIn = error instanceof McpSignInNeededError ? error.message : this.signInText;
    this.error = signIn ?? errorMessage(error);
    this.changed();
    if (signIn !== undefined) return new McpNotConnectedError(signIn, signIn, true);
    return new McpNotConnectedError(`MCP server "${this.entry.name}" failed to connect: ${this.error}`, this.error);
  }

  /**
   * The transport closed. The next call reconnects; until then the status shows why. Upstream `handleClientClose`,
   * `runtime.js` L381–389, whose `disconnected` state is `failed` here.
   */
  private handleClientClose(client: McpClient): void {
    if (this.client !== client || this.closed) return;
    this.client = undefined;
    this.state = "failed";
    this.error = "Connection closed";
    this.changed();
  }
}
