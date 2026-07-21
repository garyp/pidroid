import { describe, it, expect } from "vitest";
import { extractToolResultImages, extractHistoryImages } from "../src/ui/tool-result-images";

describe("extractToolResultImages (live result shape)", () => {
  it("returns image parts from result.content", () => {
    const result = {
      content: [
        { type: "text", text: "here is your chart" },
        { type: "image", data: "AAAA", mimeType: "image/png" },
      ],
    };
    expect(extractToolResultImages(result)).toEqual([{ data: "AAAA", mimeType: "image/png" }]);
  });

  it("returns undefined when there are no image parts", () => {
    expect(extractToolResultImages({ content: [{ type: "text", text: "x" }] })).toBeUndefined();
  });

  it("returns undefined for non-object / missing content", () => {
    expect(extractToolResultImages(undefined)).toBeUndefined();
    expect(extractToolResultImages("nope")).toBeUndefined();
    expect(extractToolResultImages({})).toBeUndefined();
  });

  it("drops parts whose mimeType is not image/* (e.g. text/html)", () => {
    const result = {
      content: [
        { type: "image", data: "safe", mimeType: "image/png" },
        { type: "image", data: "<script>", mimeType: "text/html" },
      ],
    };
    expect(extractToolResultImages(result)).toEqual([{ data: "safe", mimeType: "image/png" }]);
  });

  it("skips malformed image parts (missing data/mimeType)", () => {
    const result = {
      content: [
        { type: "image", data: "ok", mimeType: "image/png" },
        { type: "image", data: 123, mimeType: "image/png" },
        { type: "image", data: "nomime" },
      ],
    };
    expect(extractToolResultImages(result)).toEqual([{ data: "ok", mimeType: "image/png" }]);
  });

  it("returns multiple images preserving order", () => {
    const result = {
      content: [
        { type: "image", data: "one", mimeType: "image/png" },
        { type: "text", text: "between" },
        { type: "image", data: "two", mimeType: "image/jpeg" },
      ],
    };
    expect(extractToolResultImages(result)).toEqual([
      { data: "one", mimeType: "image/png" },
      { data: "two", mimeType: "image/jpeg" },
    ]);
  });
});

describe("extractHistoryImages (persisted toolResult content)", () => {
  it("returns image parts from an array content", () => {
    const content = [
      { type: "text", text: "note" },
      { type: "image", data: "BBBB", mimeType: "image/png" },
    ];
    expect(extractHistoryImages(content)).toEqual([{ data: "BBBB", mimeType: "image/png" }]);
  });

  it("returns undefined for a plain string content (text-only result)", () => {
    expect(extractHistoryImages("just text")).toBeUndefined();
  });

  it("returns undefined when array has no image parts", () => {
    expect(extractHistoryImages([{ type: "text", text: "x" }])).toBeUndefined();
  });
});
