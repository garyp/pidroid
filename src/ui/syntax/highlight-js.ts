// Tiny, dependency-free JavaScript tokenizer for syntax-highlighting the
// `javascript` tool's code preview in the chat.
//
// Why hand-rolled instead of a library (Prism/Shiki/hljs): the app runs under
// a strict CSP inside an Android WebView, ships no highlighting dependency, and
// only needs to colour one language in a read-only preview. A single-pass
// scanner that emits React-friendly tokens keeps the bundle small and avoids
// any `eval`/`innerHTML` path. It is deliberately best-effort: it never throws
// on malformed input — worst case a token is mis-coloured, never dropped, so
// concatenating the token values always reproduces the input verbatim.

export type SyntaxTokenType =
  | "keyword"
  | "string"
  | "comment"
  | "number"
  | "regex"
  | "function"
  | "punctuation"
  | "plain";

export interface SyntaxToken {
  type: SyntaxTokenType;
  value: string;
}

// Reserved words + common contextual keywords. `true`/`false`/`null`/etc. are
// included so literals read as keywords, matching most editor themes.
const KEYWORDS = new Set([
  "async", "await", "break", "case", "catch", "class", "const", "continue",
  "debugger", "default", "delete", "do", "else", "export", "extends", "false",
  "finally", "for", "from", "function", "get", "if", "import", "in", "instanceof",
  "let", "new", "null", "of", "return", "set", "static", "super", "switch",
  "this", "throw", "true", "try", "typeof", "undefined", "var", "void", "while",
  "with", "yield", "as", "NaN", "Infinity",
]);

const isIdStart = (c: string): boolean =>
  (c >= "a" && c <= "z") || (c >= "A" && c <= "Z") || c === "_" || c === "$";
const isIdPart = (c: string): boolean => isIdStart(c) || (c >= "0" && c <= "9");
const isDigit = (c: string): boolean => c >= "0" && c <= "9";
const isSpace = (c: string): boolean => c === " " || c === "\t" || c === "\n" || c === "\r" || c === "\f" || c === "\v";

// A `/` begins a regex literal (not division) when the previous significant
// token is one after which a value is expected: nothing, a keyword, or an
// operator/opening bracket — but not after a value (identifier, number, string,
// regex) or a closing `)`/`]`/`}`, where `/` is division.
function regexAllowed(prev: SyntaxToken | null): boolean {
  if (!prev) return true;
  if (prev.type === "keyword") return true;
  if (prev.type === "punctuation") return !(prev.value === ")" || prev.value === "]" || prev.value === "}");
  return false;
}

/**
 * Split JavaScript source into coloured tokens. Whitespace and unrecognised
 * characters become `plain` tokens; `tokens.map(t => t.value).join("")` always
 * equals the original `source`.
 */
export function tokenizeJs(source: string): SyntaxToken[] {
  const tokens: SyntaxToken[] = [];
  const n = source.length;
  let i = 0;
  // Last non-whitespace, non-comment token — drives regex/division disambiguation.
  let prevSignificant: SyntaxToken | null = null;

  const emit = (type: SyntaxTokenType, value: string): void => {
    tokens.push({ type, value });
    if (type !== "comment") prevSignificant = { type, value };
  };

  while (i < n) {
    const c = source[i];

    // Whitespace run (does not affect regex disambiguation).
    if (isSpace(c)) {
      let j = i + 1;
      while (j < n && isSpace(source[j])) j++;
      tokens.push({ type: "plain", value: source.slice(i, j) });
      i = j;
      continue;
    }

    // Comments.
    if (c === "/" && source[i + 1] === "/") {
      let j = i + 2;
      while (j < n && source[j] !== "\n") j++;
      emit("comment", source.slice(i, j));
      i = j;
      continue;
    }
    if (c === "/" && source[i + 1] === "*") {
      let j = i + 2;
      while (j < n && !(source[j] === "*" && source[j + 1] === "/")) j++;
      j = j < n ? j + 2 : n; // include closing */ when present
      emit("comment", source.slice(i, j));
      i = j;
      continue;
    }

    // Regex literal.
    if (c === "/" && regexAllowed(prevSignificant)) {
      let j = i + 1;
      let inClass = false;
      let closed = false;
      while (j < n) {
        const ch = source[j];
        if (ch === "\\") {
          j += 2;
          continue;
        }
        if (ch === "\n") break; // unterminated
        if (ch === "[") inClass = true;
        else if (ch === "]") inClass = false;
        else if (ch === "/" && !inClass) {
          j++;
          closed = true;
          break;
        }
        j++;
      }
      if (closed) {
        while (j < n && isIdPart(source[j])) j++; // flags
        emit("regex", source.slice(i, j));
        i = j;
        continue;
      }
      // Not actually a regex (no closing slash) — fall through to punctuation.
    }

    // String literals (single/double quote).
    if (c === '"' || c === "'") {
      let j = i + 1;
      while (j < n) {
        const ch = source[j];
        if (ch === "\\") {
          j += 2;
          continue;
        }
        if (ch === c || ch === "\n") {
          if (ch === c) j++;
          break;
        }
        j++;
      }
      emit("string", source.slice(i, j));
      i = j;
      continue;
    }

    // Template literal — whole span (including any ${…}) treated as a string.
    if (c === "`") {
      let j = i + 1;
      while (j < n) {
        const ch = source[j];
        if (ch === "\\") {
          j += 2;
          continue;
        }
        if (ch === "`") {
          j++;
          break;
        }
        j++;
      }
      emit("string", source.slice(i, j));
      i = j;
      continue;
    }

    // Numbers (decimal, hex/binary/octal, exponent, bigint, leading-dot).
    if (isDigit(c) || (c === "." && isDigit(source[i + 1] ?? ""))) {
      let j = i;
      if (c === "0" && (source[j + 1] === "x" || source[j + 1] === "X" ||
        source[j + 1] === "b" || source[j + 1] === "B" ||
        source[j + 1] === "o" || source[j + 1] === "O")) {
        j += 2;
        while (j < n && (isIdPart(source[j]) )) j++;
      } else {
        while (j < n && (isDigit(source[j]) || source[j] === "_")) j++;
        if (source[j] === ".") {
          j++;
          while (j < n && (isDigit(source[j]) || source[j] === "_")) j++;
        }
        if (source[j] === "e" || source[j] === "E") {
          j++;
          if (source[j] === "+" || source[j] === "-") j++;
          while (j < n && isDigit(source[j])) j++;
        }
        if (source[j] === "n") j++; // bigint
      }
      emit("number", source.slice(i, j));
      i = j;
      continue;
    }

    // Identifiers / keywords / function calls.
    if (isIdStart(c)) {
      let j = i + 1;
      while (j < n && isIdPart(source[j])) j++;
      const word = source.slice(i, j);
      if (KEYWORDS.has(word)) {
        emit("keyword", word);
      } else {
        // Function call if the next non-space char is "(".
        let k = j;
        while (k < n && isSpace(source[k])) k++;
        emit(source[k] === "(" ? "function" : "plain", word);
      }
      i = j;
      continue;
    }

    // Anything else: a single punctuation/operator character.
    emit("punctuation", c);
    i += 1;
  }

  return tokens;
}
