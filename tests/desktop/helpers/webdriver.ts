/**
 * Minimal W3C WebDriver client — just the endpoints the desktop suite needs.
 *
 * WHY HAND-ROLLED RATHER THAN WebdriverIO/selenium-webdriver: the desktop
 * harness needs six endpoints (new session, find element, click, send keys,
 * element text, execute script) plus session teardown. WebdriverIO pulls in
 * ~90 transitive packages and its own runner/config layer, which would sit
 * awkwardly beside this repo's vitest-driven Android suite (the harness this
 * one deliberately mirrors — see tests/android/helpers/emulator.ts, which is
 * likewise a hand-rolled adb/CDP client rather than a framework). Node 24's
 * global `fetch` covers the whole protocol surface here, so the suite adds
 * ZERO npm dependencies.
 *
 * Protocol reference: https://w3c.github.io/webdriver/. Every response is
 * `{"value": ...}`; errors come back with a non-2xx status and
 * `{"value":{"error","message","stacktrace"}}`.
 */

/** W3C's element-identifier key — a fixed magic string, not a UUID. */
const ELEMENT_KEY = "element-6066-11e4-a52e-4f735466cecf";

export interface WebDriverError extends Error {
  /** W3C error code, e.g. "no such element", "javascript error". */
  code?: string;
}

function driverError(status: number, body: unknown): WebDriverError {
  const value = (body as { value?: { error?: string; message?: string } } | undefined)?.value;
  const err = new Error(
    `WebDriver ${status}: ${value?.error ?? "unknown error"} — ${value?.message ?? JSON.stringify(body)}`,
  ) as WebDriverError;
  err.code = value?.error;
  return err;
}

/** An element handle. Opaque; only meaningful to the session that made it. */
export interface ElementHandle {
  readonly id: string;
}

/**
 * Per-request ceiling. Comfortably above WebKitWebDriver's own 30 s script
 * timeout (so a slow `execute/async` still comes back as a WebDriver `script
 * timeout` error naming the script, not as a client-side abort) and far below
 * vitest's 900 s `testTimeout`.
 *
 * The point is that a WEDGED driver — no response at all, which no WebDriver
 * timeout covers — surfaces in a minute instead of parking the run until
 * vitest's own timeout. Same failure shape as the invoke-rejection hang the
 * spec's `FatalWaitError` fixes, one layer down.
 */
const REQUEST_TIMEOUT_MS = 60_000;

/** New-session launches the app binary and waits for it to attach, so it gets
 * its own, larger budget. */
const NEW_SESSION_TIMEOUT_MS = 180_000;

async function driverFetch(url: string, init: RequestInit, timeoutMs: number): Promise<Response> {
  try {
    return await fetch(url, { ...init, signal: AbortSignal.timeout(timeoutMs) });
  } catch (err) {
    if (err instanceof Error && (err.name === "TimeoutError" || err.name === "AbortError")) {
      throw new Error(
        `WebDriver request to ${url} got no response within ${timeoutMs}ms — the driver ` +
          `(tauri-driver / WebKitWebDriver) or the app is wedged.`,
      );
    }
    throw err;
  }
}

export class WebDriverSession {
  private constructor(
    readonly baseUrl: string,
    readonly sessionId: string,
  ) {}

  /**
   * Opens a session. `capabilities` is the `alwaysMatch` object — for
   * tauri-driver that means `{"tauri:options": {application: "<binary>"}}`,
   * which it rewrites into `webkitgtk:browserOptions` before forwarding to
   * WebKitWebDriver (see tauri-driver's server.rs `map_capabilities`).
   */
  static async create(
    baseUrl: string,
    capabilities: Record<string, unknown>,
  ): Promise<WebDriverSession> {
    const res = await driverFetch(
      `${baseUrl}/session`,
      {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ capabilities: { alwaysMatch: capabilities } }),
      },
      NEW_SESSION_TIMEOUT_MS,
    );
    const body: unknown = await res.json();
    if (!res.ok) throw driverError(res.status, body);
    const sessionId = (body as { value: { sessionId?: string } }).value?.sessionId;
    if (typeof sessionId !== "string") {
      throw new Error(`WebDriver new-session returned no sessionId: ${JSON.stringify(body)}`);
    }
    return new WebDriverSession(baseUrl, sessionId);
  }

  private async request<T>(method: string, path: string, body?: unknown): Promise<T> {
    const res = await driverFetch(
      `${this.baseUrl}/session/${this.sessionId}${path}`,
      {
        method,
        headers: { "content-type": "application/json" },
        body: body === undefined ? undefined : JSON.stringify(body),
      },
      REQUEST_TIMEOUT_MS,
    );
    const json: unknown = await res.json().catch(() => undefined);
    if (!res.ok) throw driverError(res.status, json);
    return (json as { value: T }).value;
  }

  /** Current top-level URL. Works even when the frame handle is stale. */
  url(): Promise<string> {
    return this.request<string>("GET", "/url");
  }

  /** Navigates the top-level browsing context. */
  navigate(url: string): Promise<void> {
    return this.request<void>("POST", "/url", { url });
  }

  /** Reloads the top-level document. */
  refresh(): Promise<void> {
    return this.request<void>("POST", "/refresh", {});
  }

  /**
   * Re-targets the session at the top-level browsing context.
   *
   * WebKitWebDriver hands out a session while the app is still on
   * `about:blank`; the moment wry navigates to `tauri://localhost`, every
   * script call fails with `no such frame` ("Callback was not called before
   * the unload event") and KEEPS failing — the session stays pinned to the
   * dead frame. Switching to the null frame is what unsticks it.
   */
  switchToTopFrame(): Promise<void> {
    return this.request<void>("POST", "/frame", { id: null });
  }

  /**
   * Runs `script` in the page and returns its (JSON-serializable) result.
   * `script` is a function BODY, per the spec — write `return ...`.
   */
  execute<T = unknown>(script: string, args: unknown[] = []): Promise<T> {
    return this.withFrameRecovery(() => this.request<T>("POST", "/execute/sync", { script, args }));
  }

  /**
   * Runs `script` with a completion callback appended to `args` (the spec's
   * async form). Needed for anything that awaits — notably
   * `__TAURI_INTERNALS__.invoke`, whose result is a promise.
   */
  executeAsync<T = unknown>(script: string, args: unknown[] = []): Promise<T> {
    return this.withFrameRecovery(() => this.request<T>("POST", "/execute/async", { script, args }));
  }

  /** One automatic `switchToTopFrame()` retry — see its doc comment. */
  private async withFrameRecovery<T>(op: () => Promise<T>): Promise<T> {
    try {
      return await op();
    } catch (err) {
      if ((err as WebDriverError).code !== "no such frame") throw err;
      await this.switchToTopFrame();
      return await op();
    }
  }

  async findElement(css: string): Promise<ElementHandle> {
    const value = await this.request<Record<string, string>>("POST", "/element", {
      using: "css selector",
      value: css,
    });
    return { id: value[ELEMENT_KEY] };
  }

  /** `null` instead of throwing when the selector matches nothing. */
  async findElementOrNull(css: string): Promise<ElementHandle | null> {
    try {
      return await this.findElement(css);
    } catch (err) {
      if ((err as WebDriverError).code === "no such element") return null;
      throw err;
    }
  }

  click(el: ElementHandle): Promise<void> {
    return this.request<void>("POST", `/element/${el.id}/click`, {});
  }

  /** Real key events — this is why the suite drives a browser at all. */
  sendKeys(el: ElementHandle, text: string): Promise<void> {
    return this.request<void>("POST", `/element/${el.id}/value`, { text });
  }

  elementText(el: ElementHandle): Promise<string> {
    return this.request<string>("GET", `/element/${el.id}/text`);
  }

  async close(): Promise<void> {
    // Best-effort: a crashed app leaves the session unusable, and failing
    // teardown would mask the real assertion failure.
    try {
      await this.request<void>("DELETE", "");
    } catch {
      /* ignore */
    }
  }
}

/**
 * Thrown from a `waitFor` probe to abort the wait immediately instead of
 * retrying until the deadline. For conditions that can never become true —
 * e.g. the operation being waited on has already failed — where retrying just
 * converts a failure into a timeout minutes later.
 */
export class FatalWaitError extends Error {
  override readonly name = "FatalWaitError";
}

/** Polls `probe` until it returns a truthy value or `timeoutMs` elapses. */
export async function waitFor<T>(
  probe: () => Promise<T>,
  description: string,
  timeoutMs: number,
  intervalMs = 250,
): Promise<NonNullable<T>> {
  const deadline = Date.now() + timeoutMs;
  let lastError: unknown;
  for (;;) {
    try {
      const value = await probe();
      if (value) return value as NonNullable<T>;
      lastError = undefined;
    } catch (err) {
      if (err instanceof FatalWaitError) throw err;
      lastError = err;
    }
    if (Date.now() >= deadline) {
      throw new Error(
        `timed out after ${timeoutMs}ms waiting for ${description}` +
          (lastError ? ` (last error: ${String(lastError)})` : ""),
      );
    }
    await new Promise((r) => setTimeout(r, intervalMs));
  }
}
