// HTML to plain text for the `web-fetch` built-in (plan 1d Task 8), with html-to-text 10.0.1 (MIT): `compile()` with
// `{ wordwrap: false, selectors: [{ selector: "img", format: "skip" }] }`, once, as its README advises for converting
// many documents. It runs under QuickJS on untrusted pages, inside 2 s CPU slices (F15), so before html-to-text sees
// the page:
//
// 1. Size: only the first `MAX_HTML_CHARS` (512 Ki UTF-16 units, as html-to-text's own `limits.maxInputLength`
//    counts) are converted; the text then ends with `HTML_CUT`.
// 2. Nesting: htmlparser2 10.1.0, which html-to-text parses with, keeps its open-element stack with `unshift` and
//    closes with `indexOf` (`dist/esm/Parser.js`), so nested tags cost time quadratic in the depth (in Node, 512 KiB of
//    unclosed `<div>x` takes over 2 s to parse), and html-to-text's walk recurses once per level. html-to-text's
//    `limits.maxDepth` bounds only its walk, not the parse. So the page is first rewritten so that no element nests
//    deeper than `MAX_DEPTH` (browsers cap their parsers' tree depth too; Chromium at 512).
// 3. Time: even linear, html-to-text costs about 1 to 4 s of QuickJS CPU per 512 KiB on a desktop (more on a phone),
//    depending on the markup. So the page is converted in pieces of about `CHUNK_CHARS`: `HtmlTextPieces` does one
//    bounded step per `next()`, and the caller lets a timer turn pass between steps, so each runs in its own slice.
//
// The rewrite runs htmlparser2's own `Tokenizer`, a linear state machine and the one its parse uses, so tags,
// attributes, comments and raw text split exactly as they will in the parse. It keeps its own stack, never applying
// htmlparser2's implied closes (`openImpliesClose` only ever pops the top), and writes every close tag itself, for the
// element on top of its stack. So htmlparser2's stack, parsing the rewritten page, always holds a subsequence of this
// one, and its depth never exceeds `MAX_DEPTH`. Opens past `MAX_DEPTH` are dropped (with the text of a dropped raw-text
// element such as `<script>`), close tags that match nothing open are dropped, and so are comments, CDATA, declarations
// and processing instructions, which html-to-text never prints. Text outside raw-text elements has its `<` escaped, so
// it cannot become markup in the parse. A piece ends by closing every open element and the next starts by reopening
// them (by name only), so each piece is a complete document.
import { compile } from "html-to-text";
import { Parser, Tokenizer } from "htmlparser2";

/** The most HTML converted (F15): 512 Ki UTF-16 units. */
export const MAX_HTML_CHARS = 512 * 1024;
/** The deepest element nesting kept. */
export const MAX_DEPTH = 256;
/**
 * HTML converted per piece, about: a piece ends at the first close tag past this, or at the first tag or space in text
 * past twice this.
 */
export const CHUNK_CHARS = 16 * 1024;
/** Page read per tokenizer step. */
const WRITE_CHARS = 16 * 1024;
/** The note after text converted from a cut page. */
export const HTML_CUT = "[HTML cut at 512 KiB]";
/** The note after text converted from a page nested deeper than `MAX_DEPTH`. */
export const NESTING_CUT = `[HTML nested deeper than ${MAX_DEPTH} levels; the deeper tags were dropped]`;

/** Elements whose content htmlparser2's tokenizer reads as raw text, up to their own close tag. */
const RAW_TEXT = new Set(["script", "style", "title", "textarea", "xmp"]);

/** Asks htmlparser2 which elements are void, so the list cannot drift from the parser's (`Parser.isVoidElement`). */
class VoidElements extends Parser {
  has(name: string): boolean {
    return this.isVoidElement(name);
  }
}
const voids = new VoidElements(null);

let converter: ((html: string) => string) | undefined;

/**
 * html-to-text's converter with the plan's options, compiled once. Runs of blank lines (html-to-text writes a line
 * break for every empty block, and pages nest many) become one blank line, so they do not use up the output's line
 * budget.
 */
function convert(html: string): string {
  converter ??= compile({
    wordwrap: false,
    selectors: [{ selector: "img", format: "skip" }],
    // Never reached after the rewrite; they bound html-to-text's recursion and input all the same.
    limits: { maxDepth: MAX_DEPTH + 16, maxInputLength: 16 * CHUNK_CHARS + MAX_HTML_CHARS },
  });
  return converter(html).replace(/\n{3,}/g, "\n\n");
}

/**
 * The text of an HTML page, a piece per `next()`: each step either reads `WRITE_CHARS` more of the page or converts
 * one finished piece, so a value may be "" (nothing finished yet). `notes()` (once done) says what was cut.
 */
export class HtmlTextPieces implements Iterator<string, undefined> {
  private readonly html: string;
  private readonly long: boolean;
  private readonly tokenizer: Tokenizer;
  private pos = 0;
  private ended = false;
  /** Finished pieces of rewritten HTML, waiting to be converted. */
  private readonly ready: string[] = [];
  /** The piece being written. */
  private out: string[] = [];
  private outChars = 0;
  private readonly stack: string[] = [];
  private nestingCut = false;
  // The open tag being read: its name and where its `<` is.
  private tagName = "";
  private tagStart = 0;
  // Inside a raw-text element that was written (its text goes as-is) or dropped (its text is dropped too).
  private raw: "written" | "dropped" | undefined;

  /** `toText` converts one piece of rewritten HTML (tests pass the identity to see the rewrite). */
  constructor(
    html: string,
    maxDepth: number = MAX_DEPTH,
    private readonly toText: (html: string) => string = convert,
  ) {
    this.long = html.length > MAX_HTML_CHARS;
    this.html = this.long ? html.slice(0, MAX_HTML_CHARS) : html;
    const self = this;
    const openTagEnd = (endIndex: number) => {
      const name = self.tagName;
      const source = self.html.slice(self.tagStart, endIndex + 1);
      if (voids.has(name)) {
        self.emit(source);
      } else if (self.stack.length < maxDepth) {
        self.stack.push(name);
        self.emit(source);
        if (RAW_TEXT.has(name)) self.raw = "written";
      } else {
        self.nestingCut = true;
        if (RAW_TEXT.has(name)) self.raw = "dropped";
      }
      self.maybeEndPiece(false);
    };
    this.tokenizer = new Tokenizer(
      { xmlMode: false, decodeEntities: false },
      {
        ontext(start, endIndex) {
          if (self.raw === "dropped") return;
          const text = self.html.slice(start, endIndex);
          self.emitText(self.raw === "written" ? text : text.replaceAll("<", "&lt;"));
        },
        ontextentity() {},
        onopentagname(start, endIndex) {
          self.tagName = self.html.slice(start, endIndex).toLowerCase();
          self.tagStart = start - 1;
        },
        onopentagend: openTagEnd,
        onselfclosingtag: openTagEnd,
        onattribname() {},
        onattribdata() {},
        onattribentity() {},
        onattribend() {},
        onclosetag(start, endIndex) {
          const name = self.html.slice(start, endIndex).toLowerCase();
          const dropped = self.raw === "dropped";
          self.raw = undefined;
          if (dropped) return;
          if (voids.has(name)) {
            // htmlparser2 reads `</br>` as `<br>` and ignores other void close tags.
            if (name === "br") self.emit("<br>");
            return;
          }
          const at = self.stack.lastIndexOf(name);
          if (at === -1) return;
          while (self.stack.length > at) self.emit(`</${self.stack.pop()}>`);
          self.maybeEndPiece(true);
        },
        oncomment() {},
        oncdata() {},
        ondeclaration() {},
        onprocessinginstruction() {},
        onend() {},
      },
    );
  }

  private emit(s: string): void {
    this.out.push(s);
    this.outChars += s.length;
  }

  /**
   * Emits `text`, ending pieces within it where a piece would grow past twice `CHUNK_CHARS`: after its last line break
   * or space that fits, else (one long word) where the piece is full.
   */
  private emitText(text: string): void {
    const limit = 2 * CHUNK_CHARS;
    while (this.outChars + text.length >= limit) {
      const room = limit - this.outChars;
      if (room > 0) {
        const space = Math.max(text.lastIndexOf("\n", room - 1), text.lastIndexOf(" ", room - 1));
        const at = space > 0 ? space + 1 : room;
        this.emit(text.slice(0, at));
        text = text.slice(at);
      }
      this.endPiece(true);
    }
    this.emit(text);
  }

  /** Ends the piece once it is long enough (at a close tag) or too long (anywhere between tokens). */
  private maybeEndPiece(atClose: boolean): void {
    if (this.outChars >= 2 * CHUNK_CHARS || (atClose && this.outChars >= CHUNK_CHARS)) this.endPiece(true);
  }

  /** Closes every open element; with `reopen`, starts the next piece by opening them again. */
  private endPiece(reopen: boolean): void {
    for (let i = this.stack.length - 1; i >= 0; i--) this.out.push(`</${this.stack[i]}>`);
    this.ready.push(this.out.join(""));
    this.out = reopen ? this.stack.map(name => `<${name}>`) : [];
    this.outChars = this.out.reduce((n, s) => n + s.length, 0);
  }

  next(): IteratorResult<string, undefined> {
    const piece = this.ready.shift();
    if (piece !== undefined) return { done: false, value: this.toText(piece) };
    if (this.ended) return { done: true, value: undefined };
    if (this.pos < this.html.length) {
      this.tokenizer.write(this.html.slice(this.pos, this.pos + WRITE_CHARS));
      this.pos += WRITE_CHARS;
    } else {
      this.tokenizer.end();
      this.endPiece(false);
      this.ended = true;
    }
    return { done: false, value: "" };
  }

  [Symbol.iterator](): this {
    return this;
  }

  /** What was cut: notes for after the text. */
  notes(): string[] {
    return [...(this.nestingCut ? [NESTING_CUT] : []), ...(this.long ? [HTML_CUT] : [])];
  }
}

/** The pieces of `html`'s text (see `HtmlTextPieces`). */
export function htmlTextPieces(html: string): HtmlTextPieces {
  return new HtmlTextPieces(html);
}

/**
 * `html` as plain text, all at once: html-to-text's `convert(html, {wordwrap: false, selectors: [{selector: "img",
 * format: "skip"}]})` on at most the first 512 KiB (F15), nested at most `MAX_DEPTH` deep, piece by piece; a note ends
 * the text when either bound cut it. The tool converts with `htmlTextPieces` instead, a CPU slice per step.
 */
export function htmlToText(html: string): string {
  const pieces = htmlTextPieces(html);
  const text = [...pieces].filter(t => t !== "").join("\n");
  const notes = pieces.notes();
  return notes.length === 0 ? text : `${text}\n\n${notes.join("\n")}`;
}
