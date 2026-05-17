import { describe, expect, it } from "vitest";
import { parseNeedsApproval } from "../src/lib/needs-approval";

describe("parseNeedsApproval", () => {
  it("parses a well-formed error string", () => {
    const parsed = parseNeedsApproval("NeedsApproval:tokABCDEF:write_extensions:extensions/foo.ts");
    expect(parsed).toEqual({
      token: "tokABCDEF",
      action: "write_extensions",
      target: "extensions/foo.ts",
    });
  });

  it("returns null for unrelated errors", () => {
    expect(parseNeedsApproval("path escapes sandbox: ../etc/passwd")).toBeNull();
    expect(parseNeedsApproval("")).toBeNull();
  });

  it("survives Tauri's '...: msg' double-prefix that may appear", () => {
    expect(
      parseNeedsApproval("command failed: NeedsApproval:tokABCDEF:write_settings:settings.json"),
    ).toEqual({
      token: "tokABCDEF",
      action: "write_settings",
      target: "settings.json",
    });
  });

  it("permits targets that contain colons", () => {
    expect(
      parseNeedsApproval("NeedsApproval:t1:fs_write:weird:path:with:colons"),
    ).toEqual({
      token: "t1",
      action: "fs_write",
      target: "weird:path:with:colons",
    });
  });
});
