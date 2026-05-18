import { test, expect, waitForWorkerBoot } from "./fixtures/setup";

test("Stronghold persist failure surfaces a dismissible banner", async ({ page }) => {
  await page.goto("/");
  await waitForWorkerBoot(page);

  // Why the test seam is used here:
  //
  // The worker's onPersistError fires only when StrongholdAuthStorageBackend
  // calls setCredential (i.e. when AuthStorage.set/remove/logout mutates state
  // inside the worker). There is no Pi RPC command that triggers an
  // AuthStorage mutation — the only real-world trigger is an OAuth token
  // refresh, which cannot be driven from a Playwright test.
  //
  // The worker → onPersistError → notifyCredentialPersistFailed → server.emit
  // → client subscriber pipeline is verified end-to-end by the unit test in
  // tests/pi-rpc-credential-notify.test.ts. This E2E test focuses solely on
  // the UI layer: that CredentialFailureBanner subscribes to the client event,
  // renders the alert, and dismisses correctly.
  await page.evaluate(() => {
    window.__pidroidTest!.fireCredentialPersistFailed("Stronghold write rejected (test-injected failure)");
  });

  // The banner should appear with the failure message.
  await expect(page.getByRole("alert")).toContainText(/credentials not saved/i, {
    timeout: 5_000,
  });

  // Dismiss the banner.
  await page.getByRole("button", { name: "Dismiss" }).click();

  // The banner should be gone.
  await expect(page.getByRole("alert")).toHaveCount(0);
});
