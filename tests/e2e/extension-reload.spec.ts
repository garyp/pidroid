// Playwright E2E: `/reload` activation (Extension Authoring Security, Phase 4
// Task 6).
//
// Covers the `/reload` slash command end-to-end through the real production
// paths:
//
//   1. Happy path — approve-writing a NEW bundle through the real write tool
//      (LayerDispatcher.writeFile records the pin, same as
//      extension-pin.spec.ts's approve+load case), then running `/reload`
//      IN THE SAME SESSION (no "New session" click) picks the bundle up: its
//      registered command appears in the slash dropdown. This is the
//      differentiator from extension-pin.spec.ts, which needs a session
//      replacement to force a fresh `loadExtensionsAsync()` call — Phase 4
//      Task 2 made `OPFSResourceLoader.reload()` non-empty specifically so
//      the in-place `AgentSession.reload()` (Task 3) sees fresh bundles
//      without any session replacement. Proving "no New session needed" is
//      the whole point of this scenario.
//
//   2. Busy path — the mid-turn guard (spec §17.7): `reload_extensions`
//      returns `{status:"busy"}` and does NOT call `session.reload()` while
//      a turn is in flight. The Editor's textarea is `disabled` while
//      `isStreaming` is true (src/ui/Editor.tsx), so a real user literally
//      cannot type `/reload` mid-turn — the busy guard exists for callers
//      other than the disabled keyboard path (a race, a future automation
//      surface, a queued command). This scenario adapts accordingly: it
//      drives a real in-flight turn via the production `sendPrompt` Pi RPC
//      command (`window.__pidroidTest.sendPrompt`, exercising the actual
//      worker-side `currentSession.isIdle`), waits for the real
//      `data-agent-settled="false"` transition (ChatView reflects
//      `client.isSettled`, driven by real `agent_start`/`agent_settled`
//      wire events — not a synthetic fixture), then calls the production
//      `reload_extensions` RPC directly via `window.__pidroidTest.reloadExtensions`
//      (the exact method ChatView's `/reload` case calls) while that
//      real turn is genuinely busy. A pinned-but-not-yet-loaded bundle
//      (written mid-session before the busy call, so a real reload WOULD
//      pick it up) proves the session was not reloaded: its command is
//      absent immediately after the busy result, then present once the turn
//      settles and `/reload` is retried successfully — a negative-then-
//      positive control, not just "the RPC returned busy".
//
//   3. Refusal path — after a bundle is approve-written and correctly pinned
//      (so it loads cleanly), the pin is tampered mid-session (a direct
//      `pin_extension` invoke with a mismatched hash for the SAME extension
//      name, simulating "content modified after approval" without touching
//      the file). Running `/reload` re-reads the SAME unchanged bundle,
//      recomputes its real hash, finds it no longer matches the (now
//      tampered) pin, and refuses it: the chat message names the extension
//      with "1 skipped", and a `.extension-error-item` appears in
//      Diagnostics. This is a stronger proof than seeding a bad bundle at
//      boot (extension-pin.spec.ts's tamper case) — it shows `/reload`
//      itself re-checking the pin and transitioning a WORKING extension to
//      refused, in one running session, rather than merely persisting a
//      boot-time refusal.
import { test, expect, waitForWorkerBoot } from "./fixtures/setup";

declare global {
  interface Window {
    __TAURI_INTERNALS__?: { invoke(cmd: string, args?: Record<string, unknown>): Promise<unknown> };
  }
}

const EDITOR_PLACEHOLDER = /Type a message/;

async function submitToolUse(
  page: import("@playwright/test").Page,
  toolName: string,
  input: Record<string, unknown>,
): Promise<void> {
  const textarea = page.getByPlaceholder(EDITOR_PLACEHOLDER);
  await textarea.fill(`[MOCK_TOOL_USE:${toolName}:${JSON.stringify(input)}]`);
  await page.keyboard.press("Enter");
}

/** Write+approve a bundle through the real write tool + both approval gates. */
async function approveWriteExtension(
  page: import("@playwright/test").Page,
  path: string,
  content: string,
): Promise<void> {
  await submitToolUse(page, "write", { path, content });

  const gateSheet = page.getByRole("dialog").filter({ hasText: "Approve tool call" });
  await expect(gateSheet).toBeVisible({ timeout: 15_000 });
  await gateSheet.getByRole("button", { name: "Allow once" }).click();

  const approvalSheet = page.getByRole("dialog").filter({ hasText: "Permission required" });
  await expect(approvalSheet).toBeVisible({ timeout: 15_000 });
  await approvalSheet.getByRole("button", { name: "Always for this session" }).click();

  await expect(page.locator('[role="dialog"]')).not.toBeVisible({ timeout: 8_000 });

  const writeCall = page.locator(".msg-tool-call").filter({ hasText: "write" }).last();
  await expect(writeCall).toBeVisible({ timeout: 15_000 });
  await expect(writeCall.locator(".tool-status")).toHaveText("ok", { timeout: 15_000 });

  // Wait for the turn to fully settle (the agent's final echo reply after the
  // tool result) before returning — callers immediately type into the Editor,
  // which is disabled while isStreaming.
  await expect(page.locator(".chat")).toHaveAttribute("data-agent-settled", "true", {
    timeout: 10_000,
  });
}

/** Submit "/reload" via the Send button (not Enter — an exact-match slash
 * command populates the dropdown, and Enter would select the highlighted
 * dropdown item instead of submitting; see slash-command-execution.spec.ts's
 * /clear and /help cases, which use the same Send-button pattern). */
async function runReloadCommand(page: import("@playwright/test").Page): Promise<void> {
  const textarea = page.getByPlaceholder(EDITOR_PLACEHOLDER);
  await textarea.fill("/reload");
  await page.getByRole("button", { name: "Send" }).click();
}

// Declares "register-command" (Phase 3 capability scoping) and registers
// "/greet" — the command whose (dis)appearance in the slash dropdown is the
// real-wire-path witness that /reload's in-place session.reload() picked up
// (or didn't pick up) this bundle.
const GREET_EXTENSION_JS = `
/* @pidroid-manifest {"capabilities":["register-command"]} */
module.exports = function(pi) {
  pi.registerCommand("greet", {
    description: "Greets the user",
    handler: async function() {}
  });
};
`.trim();

const LATE_EXTENSION_JS = `
/* @pidroid-manifest {"capabilities":["register-command"]} */
module.exports = function(pi) {
  pi.registerCommand("late-cmd", {
    description: "Registered by a bundle written mid-turn",
    handler: async function() {}
  });
};
`.trim();

const TAMPERED_EXTENSION_JS = `
/* @pidroid-manifest {"capabilities":["register-command"]} */
module.exports = function(pi) {
  pi.registerCommand("tampered-cmd", {
    description: "Should stop working once its pin is tampered",
    handler: async function() {}
  });
};
`.trim();

test.describe("/reload activation", () => {
  test("happy path: /reload picks up a newly-approved bundle in place, no New session needed", async ({
    page,
  }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    const dir = "/home/user/.pi/resources/extensions";
    await approveWriteExtension(page, `${dir}/greet.js`, GREET_EXTENSION_JS);

    // Confirm the pin was recorded (same assertion style as extension-pin.spec.ts).
    const pinCalls = await page.evaluate(() =>
      window.__pidroidTauriCalls.filter((c) => c.cmd === "pin_extension"),
    );
    expect(pinCalls).toHaveLength(1);
    expect((pinCalls[0]!.args as { name: string }).name).toBe("greet");

    // /greet is NOT yet available — the bundle was written after the running
    // session's extension runner was already built.
    const textarea = page.getByPlaceholder(EDITOR_PLACEHOLDER);
    await textarea.fill("/");
    await expect(page.locator(".slash-dropdown")).toBeVisible({ timeout: 5_000 });
    await expect(
      page.locator(".slash-dropdown-name").filter({ hasText: "/greet" }),
    ).toHaveCount(0);
    await page.keyboard.press("Escape");

    // Run /reload — deliberately NO "Sessions" / "New session" click here:
    // proving the in-place session.reload() path is exactly the point.
    await runReloadCommand(page);

    await expect(page.locator(".msg-assistant").last()).toContainText("Extensions reloaded", {
      timeout: 10_000,
    });
    await expect(page.locator(".msg-assistant").last()).toContainText("✓");

    // /greet is now available, in the SAME session.
    await textarea.fill("/");
    await expect(page.locator(".slash-dropdown")).toBeVisible({ timeout: 5_000 });
    await expect(
      page.locator(".slash-dropdown-name").filter({ hasText: "/greet" }),
    ).toBeVisible({ timeout: 3_000 });

    // No refusal diagnostic for the bundle we just approved.
    await page.keyboard.press("Escape");
    await page.getByRole("button", { name: "Diagnostics" }).click();
    await expect(
      page.locator(".extension-error-item").filter({ hasText: "greet.js" }),
    ).toHaveCount(0);
  });

  test("busy path: /reload refuses to run while a turn is in flight, and does not reload", async ({
    page,
  }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    const dir = "/home/user/.pi/resources/extensions";
    // Pin a bundle mid-session (before the busy turn) — since the running
    // session's extension runner was already built, a REAL reload would pick
    // this up. Its absence-then-presence around the busy call is the proof
    // that the busy guard actually blocked session.reload().
    await approveWriteExtension(page, `${dir}/late.js`, LATE_EXTENSION_JS);

    // Sanity: settled before we start (client.isSettled reflected on .chat).
    await expect(page.locator(".chat")).toHaveAttribute("data-agent-settled", "true", {
      timeout: 5_000,
    });

    // Drive a real in-flight turn via the production `prompt` Pi RPC command
    // (same command ChatView's onSend uses) — NOT through the Editor
    // textarea, which is `disabled` while isStreaming and so cannot be used
    // to race /reload against a real busy turn (see the module docstring).
    // A long echo body (many whitespace-split chunks, each with a real delay
    // in llm-fetch-mock.ts) keeps the turn genuinely in flight for a while.
    const longPrompt = Array.from({ length: 150 }, (_, i) => `word${i}`).join(" ");
    await page.evaluate((p) => {
      void window.__pidroidTest!.sendPrompt(p);
    }, longPrompt);

    // Wait for the real agent_start transition — proves a turn is genuinely
    // in flight (currentSession.isIdle should now be false) before racing
    // /reload against it.
    await expect(page.locator(".chat")).toHaveAttribute("data-agent-settled", "false", {
      timeout: 5_000,
    });

    // Call the production reload_extensions RPC directly while busy (see the
    // module docstring for why: the Editor can't submit /reload here).
    const result = await page.evaluate(() => window.__pidroidTest!.reloadExtensions());
    expect(result).toEqual({ status: "busy" });

    // Session NOT reloaded: /late-cmd still absent immediately after the busy result.
    const textarea = page.getByPlaceholder(EDITOR_PLACEHOLDER);
    // The textarea is still disabled (turn in flight) — assert via getCommands
    // instead of the dropdown, which needs an enabled textarea to open.
    const commandsWhileBusy = await page.evaluate(() => window.__pidroidTest!.getCommands());
    expect(commandsWhileBusy.some((c) => c.name === "/late-cmd")).toBe(false);

    // Let the turn settle back to idle.
    await expect(page.locator(".chat")).toHaveAttribute("data-agent-settled", "true", {
      timeout: 20_000,
    });

    // Now /reload (idle) succeeds and picks up the bundle — closing the
    // negative-then-positive control: the earlier busy result specifically
    // blocked the reload, it wasn't some unrelated failure to load "late.js".
    await runReloadCommand(page);
    await expect(page.locator(".msg-assistant").last()).toContainText("✓ Extensions reloaded.", {
      timeout: 10_000,
    });

    await textarea.fill("/");
    await expect(page.locator(".slash-dropdown")).toBeVisible({ timeout: 5_000 });
    await expect(
      page.locator(".slash-dropdown-name").filter({ hasText: "/late-cmd" }),
    ).toBeVisible({ timeout: 3_000 });
  });

  test("refusal path: tampering a bundle's pin mid-session causes /reload to skip it and surface a diagnostic", async ({
    page,
  }) => {
    await page.goto("/");
    await waitForWorkerBoot(page);

    const dir = "/home/user/.pi/resources/extensions";
    await approveWriteExtension(page, `${dir}/tampered.js`, TAMPERED_EXTENSION_JS);

    // Pick up the (correctly-pinned) bundle first — this only re-confirms
    // it loads cleanly BEFORE tampering; not asserted further, kept minimal.
    await runReloadCommand(page);
    await expect(page.locator(".msg-assistant").last()).toContainText("✓ Extensions reloaded.", {
      timeout: 10_000,
    });

    // Tamper the pin: re-pin the SAME extension name with a hash that does
    // NOT match the (unchanged) file content — simulating "content modified
    // since approval" without touching the file itself. Mirrors
    // extension-pin.spec.ts's tamper case, but done mid-session via a direct
    // pin_extension invoke (the mock's last-write-wins Map), not a reboot.
    await page.evaluate(async () => {
      await window.__TAURI_INTERNALS__!.invoke("pin_extension", {
        name: "tampered",
        hash: "0".repeat(64),
        capabilities: [],
        approvedAtMs: Date.now(),
      });
    });

    // /reload re-reads the SAME file, recomputes its real hash, and refuses
    // it because the (tampered) pin no longer matches.
    await runReloadCommand(page);

    const reloadMessage = page.locator(".msg-assistant").last();
    await expect(reloadMessage).toContainText("1 skipped", { timeout: 10_000 });
    await expect(reloadMessage).toContainText("tampered.js");
    await expect(reloadMessage).toContainText(/not approved/i);

    // The command must no longer be available.
    const textarea = page.getByPlaceholder(EDITOR_PLACEHOLDER);
    await textarea.fill("/");
    await expect(page.locator(".slash-dropdown")).toBeVisible({ timeout: 5_000 });
    await expect(
      page.locator(".slash-dropdown-name").filter({ hasText: "/tampered-cmd" }),
    ).toHaveCount(0);
    await page.keyboard.press("Escape");

    // A diagnostic names the extension.
    await page.getByRole("button", { name: "Diagnostics" }).click();
    const errorItem = page.locator(".extension-error-item").filter({ hasText: "tampered.js" });
    await expect(errorItem).toBeVisible({ timeout: 5_000 });
    await errorItem.click();
    const text = await errorItem.textContent();
    expect(text).toMatch(/not approved/i);
  });
});
