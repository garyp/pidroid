import { describe, it, expect } from "vitest";
import { tokenizeJs, type SyntaxTokenType } from "../src/ui/syntax/highlight-js";

// Helper: collect the concatenated values of every token of a given type.
function valuesOf(src: string, type: SyntaxTokenType): string[] {
  return tokenizeJs(src)
    .filter((t) => t.type === type)
    .map((t) => t.value);
}

describe("tokenizeJs", () => {
  it("round-trips: joining token values reproduces the source verbatim", () => {
    const samples = [
      "const x = 1;",
      "await fs.writeFile('/a', `b${c}d`); // trailing comment",
      "/* block */ function f(a, b) { return a / b; }",
      "const re = /ab+c/gi; const y = a /b/ c;",
      "0xFF + 0b1010 + 1_000 + 3.14e-2 + 42n",
      "unterminated 'string and `template and /* comment",
      "", // empty
      "\n\t  \n", // whitespace only
    ];
    for (const s of samples) {
      expect(tokenizeJs(s).map((t) => t.value).join("")).toBe(s);
    }
  });

  it("classifies keywords, including literals", () => {
    const kw = valuesOf("const await return if else true false null undefined", "keyword");
    expect(kw).toEqual([
      "const", "await", "return", "if", "else", "true", "false", "null", "undefined",
    ]);
  });

  it("does not treat a plain identifier as a keyword", () => {
    const tokens = tokenizeJs("constant returned");
    expect(tokens.filter((t) => t.type === "keyword")).toEqual([]);
    expect(tokens.filter((t) => t.type === "plain").map((t) => t.value)).toContain("constant");
  });

  it("marks an identifier followed by ( as a function call", () => {
    const fns = valuesOf("foo(); obj.bar (x); notcall + 1;", "function");
    expect(fns).toEqual(["foo", "bar"]);
    // The identifier not followed by '(' stays plain.
    expect(valuesOf("notcall + 1;", "function")).toEqual([]);
  });

  it("tokenizes single, double, and template strings as one string token each", () => {
    expect(valuesOf(`'a' + "b" + \`c\``, "string")).toEqual(["'a'", '"b"', "`c`"]);
  });

  it("keeps escaped quotes inside strings", () => {
    expect(valuesOf(`'a\\'b'`, "string")).toEqual([`'a\\'b'`]);
  });

  it("treats template interpolation as part of the string span", () => {
    expect(valuesOf("`x${y + z}w`", "string")).toEqual(["`x${y + z}w`"]);
  });

  it("recognizes line and block comments", () => {
    expect(valuesOf("a // line\nb", "comment")).toEqual(["// line"]);
    expect(valuesOf("a /* block */ b", "comment")).toEqual(["/* block */"]);
  });

  it("recognizes numeric forms", () => {
    expect(valuesOf("0xFF 0b1010 0o17 1_000 3.14 1e10 42n .5", "number")).toEqual([
      "0xFF", "0b1010", "0o17", "1_000", "3.14", "1e10", "42n", ".5",
    ]);
  });

  it("distinguishes a regex literal from division", () => {
    // After `=`, `/` begins a regex.
    expect(valuesOf("const re = /ab+c/gi;", "regex")).toEqual(["/ab+c/gi"]);
    // Between two identifiers, `/` is division (a punctuation token), not regex.
    expect(valuesOf("const y = a / b;", "regex")).toEqual([]);
    expect(tokenizeJs("a / b").some((t) => t.type === "punctuation" && t.value === "/")).toBe(true);
  });

  it("handles a character class containing a slash inside a regex", () => {
    expect(valuesOf("x = /[/]/;", "regex")).toEqual(["/[/]/"]);
  });

  it("does not throw and colours nothing wrong on an unterminated regex", () => {
    // No closing slash on the line → treated as division punctuation, not regex.
    expect(() => tokenizeJs("x = /abc\n")).not.toThrow();
    expect(valuesOf("x = /abc\n", "regex")).toEqual([]);
  });
});
