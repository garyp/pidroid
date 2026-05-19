/**
 * Unit tests for OPFSResourceLoader.getThemes() — Item 3.
 *
 * Mocks both node-fs (for filesystem access) and the pi-coding-agent theme
 * subpath (for loadThemeFromPath) so tests run in Node/vitest without OPFS
 * or the real terminal-color logic.
 */
import { describe, expect, it, beforeEach, vi } from "vitest";

// ---------------------------------------------------------------------------
// In-memory filesystem mock
// ---------------------------------------------------------------------------

const memFs = new Map<string, string | null>();

function resetMemFs(): void {
  memFs.clear();
}

function memMkdir(path: string): void {
  const parts = path.replace(/^\/+/, "").split("/").filter(Boolean);
  for (let i = 1; i <= parts.length; i++) {
    const p = "/" + parts.slice(0, i).join("/");
    if (!memFs.has(p)) memFs.set(p, null);
  }
}

function memWriteFile(path: string, content: string): void {
  const parent = path.substring(0, path.lastIndexOf("/")) || "/";
  memMkdir(parent);
  memFs.set(path, content);
}

vi.mock("../../stubs/node-fs", () => ({
  existsSync: vi.fn((path: string) => memFs.has(path)),
  readFileSync: vi.fn((path: string, _opts?: unknown) => {
    const content = memFs.get(path);
    if (content === undefined || content === null) {
      throw new Error(`ENOENT: no such file or directory, open '${path}'`);
    }
    return content;
  }),
  readdirSync: vi.fn((path: string) => {
    if (!memFs.has(path)) {
      throw new Error(`ENOENT: no such file or directory, scandir '${path}'`);
    }
    const prefix = path.endsWith("/") ? path : path + "/";
    const children = new Set<string>();
    for (const key of memFs.keys()) {
      if (key.startsWith(prefix)) {
        const rest = key.slice(prefix.length);
        const firstSegment = rest.split("/")[0];
        if (firstSegment) children.add(firstSegment);
      }
    }
    return Array.from(children);
  }),
  mkdirSync: vi.fn(),
  writeFileSync: vi.fn(),
  primeSyncHandle: vi.fn().mockResolvedValue(undefined),
  initOPFSStub: vi.fn(),
}));

// ---------------------------------------------------------------------------
// Mock the pi-coding-agent theme subpath.
//
// loadThemeFromPath is imported via @ts-ignore deep path in opfs-resource-loader.ts.
// We mock it here to control its behaviour per test (success vs. throw).
// NOTE: vi.mock factory is hoisted; the mock fn must be created inside the
// factory with vi.fn(). We import the mock below so tests can configure it.
// ---------------------------------------------------------------------------

vi.mock(
  "@earendil-works/pi-coding-agent/dist/modes/interactive/theme/theme.js",
  () => ({ loadThemeFromPath: vi.fn() }),
);

// Import AFTER mocks are established
import { OPFSResourceLoader } from "../opfs-resource-loader";
// @ts-ignore — deep subpath not in package exports map; Vite alias resolves it
import * as themeModule from "@earendil-works/pi-coding-agent/dist/modes/interactive/theme/theme.js";

const mockLoadThemeFromPath = vi.mocked(themeModule.loadThemeFromPath as (...args: unknown[]) => unknown);

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

describe("OPFSResourceLoader.getThemes()", () => {
  beforeEach(() => {
    resetMemFs();
    mockLoadThemeFromPath.mockReset();
  });

  it("returns empty arrays when themes dir is absent", () => {
    const loader = new OPFSResourceLoader("/resources");
    const result = loader.getThemes();
    expect(result.themes).toEqual([]);
    expect(result.diagnostics).toEqual([]);
    expect(mockLoadThemeFromPath).not.toHaveBeenCalled();
  });

  it("returns empty arrays when themes dir exists but has no .json files", () => {
    memMkdir("/resources/themes");
    memWriteFile("/resources/themes/README.md", "# Themes");
    const loader = new OPFSResourceLoader("/resources");
    const result = loader.getThemes();
    expect(result.themes).toEqual([]);
    expect(result.diagnostics).toEqual([]);
    expect(mockLoadThemeFromPath).not.toHaveBeenCalled();
  });

  it("loads a valid theme JSON file and returns the Theme instance", () => {
    const fakeTheme = { name: "my-theme" };
    mockLoadThemeFromPath.mockReturnValue(fakeTheme);
    memMkdir("/resources/themes");
    memWriteFile("/resources/themes/my-theme.json", '{"name":"my-theme"}');

    const loader = new OPFSResourceLoader("/resources");
    const { themes, diagnostics } = loader.getThemes();

    expect(themes).toHaveLength(1);
    expect(themes[0]).toBe(fakeTheme);
    expect(diagnostics).toEqual([]);
    expect(mockLoadThemeFromPath).toHaveBeenCalledWith("/resources/themes/my-theme.json");
  });

  it("emits a diagnostic and skips a file that loadThemeFromPath throws for", () => {
    mockLoadThemeFromPath.mockImplementation(() => {
      throw new Error("Failed to parse theme broken.json: SyntaxError");
    });
    memMkdir("/resources/themes");
    memWriteFile("/resources/themes/broken.json", "{ not valid json");

    const loader = new OPFSResourceLoader("/resources");
    const { themes, diagnostics } = loader.getThemes();

    expect(themes).toHaveLength(0);
    expect(diagnostics).toHaveLength(1);
    expect(diagnostics[0]!.type).toBe("error");
    expect(diagnostics[0]!.path).toBe("/resources/themes/broken.json");
    expect(diagnostics[0]!.message).toContain("broken.json");
  });

  it("loads multiple themes, collecting errors for invalid ones", () => {
    const goodTheme = { name: "good-theme" };
    mockLoadThemeFromPath
      .mockImplementationOnce(() => goodTheme)
      .mockImplementationOnce(() => { throw new Error("bad schema"); });
    memMkdir("/resources/themes");
    memWriteFile("/resources/themes/good.json", '{}');
    memWriteFile("/resources/themes/bad.json", '{}');

    const loader = new OPFSResourceLoader("/resources");
    const { themes, diagnostics } = loader.getThemes();

    expect(themes).toHaveLength(1);
    expect(themes[0]).toBe(goodTheme);
    expect(diagnostics).toHaveLength(1);
    expect(diagnostics[0]!.type).toBe("error");
  });
});
