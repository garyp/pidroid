// The prompt template format (plan 2f Task 1): turning a template file's text into a template, and expanding a
// template with the text the user typed after its name. Ported from `dist/core/prompt-templates.js` of
// @earendil-works/pi-coding-agent 1.8.0 (packed; `scripts/templates-parity.mjs` records its output and
// `test/prompt-templates.test.mjs` compares this port with it).
//
// Cross-check against upstream:
// - `parseCommandArgs`: L11-63, verbatim logic (bash-style quoting; an unclosed quote is re-read as literal text);
// - `substituteArgs` and `PLACEHOLDER`: L77-101, the same regex (`PLACEHOLDER` is it without the `g` flag, so it can
//   be `.test`ed); argument and default values are never substituted again;
// - `templateFromText`: L102-147 `loadTemplateFromFile` over text already read (QuickJS has no Node `fs`; Task 2's
//   discovery reads over `ExecutionEnv`). A frontmatter parse error is a diagnostic and no template (L113-122); the
//   description is the frontmatter's or the first non-blank body line cut at 60 characters plus "..." (L124-134).
//
// Differences from upstream:
// - `expandTemplate` (spec decision 3, PiDroid's one deliberate difference): when the template has no placeholder and
//   the user typed text after its name, the text is appended after a blank line, rather than dropped as upstream does;
// - no `sourceInfo` (Pi's package bookkeeping) on a template, and diagnostics carry no `type` (all are warnings);
// - `isTemplateName` is PiDroid's: a command name must be 1-64 of `A-Za-z0-9._-`, not `.` or `..`.
import { parseFrontmatter } from "../skills/format";

export type PromptTemplate = {
  name: string;
  description: string;
  argumentHint?: string;
  content: string;
  filePath: string;
};

export type TemplateDiagnostic = { message: string; path: string };

export const MAX_TEMPLATE_NAME = 64;

/** Whether `name` can name a template command: 1-64 of `A-Za-z0-9._-`, and not `.` or `..`. */
export function isTemplateName(name: string): boolean {
  return /^[A-Za-z0-9._-]{1,64}$/.test(name) && name !== "." && name !== "..";
}

/** Parses command arguments, respecting quoted strings, bash-style (`prompt-templates.js` L11-63). */
export function parseCommandArgs(argsString: string): string[] {
  const args: string[] = [];
  let current = "";
  // Tracks whether a token has started, so quoted empty strings ("" or '') are kept as arguments
  let hasToken = false;
  let inQuote: string | null = null;
  // Where the open quote started, so an unclosed quote can be re-read as literal text
  let quoteStart = 0;
  for (let i = 0; i < argsString.length; i++) {
    const char = argsString[i];
    if (inQuote) {
      if (char === "\\" && argsString[i + 1] === inQuote) {
        // A backslash before the open quote's character keeps it as text: "say \"hi\"" gives say "hi"
        current += inQuote;
        i++;
      } else if (char === inQuote) {
        inQuote = null;
      } else {
        current += char;
      }
    } else if ((char === '"' || char === "'") && !hasToken) {
      // Quotes only open at the start of an argument, so apostrophes inside words stay literal
      inQuote = char;
      quoteStart = i;
      hasToken = true;
    } else if (/\s/.test(char)) {
      if (hasToken) {
        args.push(current);
        current = "";
        hasToken = false;
      }
    } else {
      current += char;
      hasToken = true;
    }
    if (inQuote && i === argsString.length - 1) {
      // Unclosed quote: keep the quote character as text and parse the rest normally
      inQuote = null;
      current = argsString[quoteStart];
      i = quoteStart;
    }
  }
  if (hasToken) {
    args.push(current);
  }
  return args;
}

const PLACEHOLDER_SOURCE =
  "\\$\\{(\\d+|ARGUMENTS|@):-([^}]*)\\}|\\$\\{@:(\\d+)(?::(\\d+))?\\}|\\$(ARGUMENTS|@|\\d+)";

/** Upstream's placeholder regex (`prompt-templates.js` L78) without the `g` flag: does a template take arguments? */
export const PLACEHOLDER: RegExp = new RegExp(PLACEHOLDER_SOURCE);

/**
 * Substitutes `$1`, `$@`, `$ARGUMENTS`, `${N:-default}`, `${@:-default}`, `${ARGUMENTS:-default}`, `${@:N}` and
 * `${@:N:L}` (`prompt-templates.js` L77-101). Replacement happens on the template only: values are not substituted again.
 */
export function substituteArgs(content: string, args: readonly string[]): string {
  const allArgs = args.join(" ");
  return content.replace(
    new RegExp(PLACEHOLDER_SOURCE, "g"),
    (
      _match: string,
      defaultTarget: string | undefined,
      defaultValue: string | undefined,
      sliceStart: string | undefined,
      sliceLength: string | undefined,
      simple: string | undefined,
    ) => {
      if (defaultTarget) {
        const value =
          defaultTarget === "@" || defaultTarget === "ARGUMENTS" ? allArgs : args[parseInt(defaultTarget, 10) - 1];
        return value ? value : (defaultValue as string);
      }
      if (sliceStart) {
        let start = parseInt(sliceStart, 10) - 1; // 1-indexed from the user
        // Treat 0 as 1 (bash convention: args start at 1)
        if (start < 0) start = 0;
        if (sliceLength) {
          const length = parseInt(sliceLength, 10);
          return args.slice(start, start + length).join(" ");
        }
        return args.slice(start).join(" ");
      }
      if (simple === "ARGUMENTS" || simple === "@") {
        return allArgs;
      }
      const index = parseInt(simple as string, 10) - 1;
      return args[index] ?? "";
    },
  );
}

/**
 * Expands a template with the text typed after its name: `substituteArgs(content, parseCommandArgs(text))`. A
 * template with no placeholder gets the typed text after a blank line (spec decision 3; upstream drops it).
 */
export function expandTemplate(content: string, text: string): string {
  const expanded = substituteArgs(content, parseCommandArgs(text));
  const typed = text.trim();
  if (!PLACEHOLDER.test(content) && typed !== "") {
    return `${expanded}\n\n${typed}`;
  }
  return expanded;
}

const basename = (p: string): string => p.slice(p.lastIndexOf("/") + 1);

/**
 * One template file's text as a template, and the diagnostics it earns (`prompt-templates.js` L102-147
 * `loadTemplateFromFile`, minus the read). A malformed frontmatter block is a diagnostic and no template.
 */
export function templateFromText(
  filePath: string,
  raw: string,
): { template: PromptTemplate | null; diagnostics: TemplateDiagnostic[] } {
  let frontmatter: Record<string, unknown>;
  let body: string;
  try {
    ({ frontmatter, body } = parseFrontmatter(raw));
  } catch (error) {
    const message = error instanceof Error ? error.message : "failed to parse prompt template file";
    return { template: null, diagnostics: [{ message, path: filePath }] };
  }
  const name = basename(filePath).replace(/\.md$/, "");
  // The description is the frontmatter's, or the first non-blank line of the body (L124-134)
  let description = typeof frontmatter.description === "string" ? frontmatter.description : "";
  if (!description) {
    const firstLine = body.split("\n").find(line => line.trim());
    if (firstLine) {
      description = firstLine.slice(0, 60);
      if (firstLine.length > 60) description += "...";
    }
  }
  const argumentHint = typeof frontmatter["argument-hint"] === "string" ? frontmatter["argument-hint"] : undefined;
  return {
    template: { name, description, ...(argumentHint && { argumentHint }), content: body, filePath },
    diagnostics: [],
  };
}
