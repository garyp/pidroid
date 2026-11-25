// Minimal en-US-only Intl for QuickJS-ng, which ships no `Intl` object.
// Installed only for members that are missing. Not a spec implementation: it covers the
// constructor/method shapes the audit (scripts/intl-audit.mjs) looks for, in en-US.

type Opts = Record<string, any>;
const g = globalThis as any;

function locale(l: unknown): string {
  const v = Array.isArray(l) ? l[0] : l;
  if (v === undefined) return "en-US";
  return canon(String(v));
}

function canon(tag: string): string {
  const p = tag.replace(/_/g, "-").split("-");
  if (!p[0] || !/^[A-Za-z]{2,8}$/.test(p[0])) throw new RangeError(`Incorrect locale information provided: ${tag}`);
  return p
    .map((s, i) => (i === 0 ? s.toLowerCase() : s.length === 4 ? s[0].toUpperCase() + s.slice(1).toLowerCase() : s.length === 2 ? s.toUpperCase() : s.toLowerCase()))
    .join("-");
}

const group = (s: string) => s.replace(/\B(?=(\d{3})+(?!\d))/g, ",");

class NumberFormat {
  #o: Opts;
  #l: string;
  constructor(l?: unknown, o: Opts = {}) {
    this.#l = locale(l);
    this.#o = { style: "decimal", useGrouping: true, ...o };
  }
  format = (n: number | bigint): string => {
    const o = this.#o;
    let v = Number(n);
    if (Number.isNaN(v)) return "NaN";
    const neg = v < 0 || Object.is(v, -0);
    v = Math.abs(v);
    if (o.style === "percent") v *= 100;
    if (!Number.isFinite(v)) return (neg ? "-" : "") + "∞";
    const cur = o.style === "currency";
    const minF = o.minimumFractionDigits ?? (cur ? 2 : 0);
    const maxF = Math.max(minF, o.maximumFractionDigits ?? (cur ? 2 : o.style === "percent" ? 0 : 3));
    let [i, f = ""] = v.toFixed(maxF).split(".");
    while (f.length > minF && f.endsWith("0")) f = f.slice(0, -1);
    const minI = o.minimumIntegerDigits ?? 1;
    i = i.padStart(minI, "0");
    let s = (o.useGrouping === false ? i : group(i)) + (f ? "." + f : "");
    if (o.style === "percent") s += "%";
    if (cur) s = (o.currency === "USD" || !o.currency ? "$" : String(o.currency).toUpperCase() + " ") + s;
    return (neg && Number(s.replace(/[^0-9.]/g, "")) !== 0 ? "-" : "") + s;
  };
  formatToParts(n: number) {
    return [{ type: "literal", value: this.format(n) }];
  }
  resolvedOptions() {
    return { locale: this.#l, numberingSystem: "latn", ...this.#o };
  }
  static supportedLocalesOf(l: unknown) {
    return [l].flat().filter(Boolean).map(String).filter((x) => /^en\b/i.test(x)).map(canon);
  }
}

const MONTHS = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
const DAYS = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];

class DateTimeFormat {
  #o: Opts;
  #l: string;
  constructor(l?: unknown, o: Opts = {}) {
    this.#l = locale(l);
    this.#o = o;
  }
  format = (d?: Date | number): string => {
    const o = this.#o;
    const date = d === undefined ? new Date() : new Date(d as any);
    if (Number.isNaN(date.getTime())) throw new RangeError("Invalid time value");
    const utc = o.timeZone === "UTC";
    const get = (k: "FullYear" | "Month" | "Date" | "Day" | "Hours" | "Minutes" | "Seconds") =>
      (date as any)[(utc ? "getUTC" : "get") + k]() as number;
    const hasDate = ["year", "month", "day", "weekday", "dateStyle"].some((k) => o[k] !== undefined);
    const hasTime = ["hour", "minute", "second", "timeStyle"].some((k) => o[k] !== undefined);
    const parts: string[] = [];
    if (hasDate || !hasTime) {
      const textual = o.month === "long" || o.month === "short" || o.dateStyle === "long" || o.dateStyle === "medium" || o.dateStyle === "full";
      const y = get("FullYear"), m = get("Month"), day = get("Date");
      let s: string;
      if (textual) {
        const mn = MONTHS[m];
        const name = o.month === "short" || o.dateStyle === "medium" ? mn.slice(0, 3) : mn;
        s = `${name} ${day}, ${y}`;
      } else {
        s = `${m + 1}/${day}/${y}`;
      }
      if (o.weekday || o.dateStyle === "full") s = `${o.weekday === "short" ? DAYS[get("Day")].slice(0, 3) : DAYS[get("Day")]}, ${s}`;
      parts.push(s);
    }
    if (hasTime || o.timeStyle) {
      const h = get("Hours");
      const h12 = o.hour12 !== false && o.hourCycle !== "h23";
      const hh = h12 ? h % 12 || 12 : h;
      const mm = String(get("Minutes")).padStart(2, "0");
      const ss = String(get("Seconds")).padStart(2, "0");
      let t = `${h12 ? hh : String(hh).padStart(2, "0")}:${mm}`;
      if (o.second !== undefined || o.timeStyle === "medium" || o.timeStyle === "long" || (!hasDate && o.minute === undefined && o.hour === undefined)) t += `:${ss}`;
      if (h12) t += ` ${h >= 12 ? "PM" : "AM"}`;
      parts.push(t);
    }
    return parts.join(", ");
  };
  formatToParts(d?: Date | number) {
    return [{ type: "literal", value: this.format(d) }];
  }
  resolvedOptions() {
    return { locale: this.#l, calendar: "gregory", numberingSystem: "latn", timeZone: this.#o.timeZone ?? "UTC", ...this.#o };
  }
  static supportedLocalesOf = NumberFormat.supportedLocalesOf;
}

class Collator {
  #o: Opts;
  constructor(_l?: unknown, o: Opts = {}) {
    this.#o = o;
  }
  compare = (a: unknown, b: unknown): number => {
    let x = String(a), y = String(b);
    if (this.#o.sensitivity === "base" || this.#o.sensitivity === "accent") {
      x = x.toLowerCase();
      y = y.toLowerCase();
    }
    if (this.#o.numeric) {
      const re = /(\d+)|(\D+)/g;
      const px = x.match(re) ?? [], py = y.match(re) ?? [];
      for (let i = 0; i < Math.min(px.length, py.length); i++) {
        const dx = /^\d/.test(px[i]), dy = /^\d/.test(py[i]);
        const c = dx && dy ? Number(px[i]) - Number(py[i]) : px[i].localeCompare(py[i]);
        if (c) return c < 0 ? -1 : 1;
      }
      return Math.sign(px.length - py.length);
    }
    return x.localeCompare(y);
  };
  resolvedOptions() {
    return { locale: "en-US", usage: "sort", sensitivity: "variant", ...this.#o };
  }
  static supportedLocalesOf = NumberFormat.supportedLocalesOf;
}

class PluralRules {
  #o: Opts;
  constructor(_l?: unknown, o: Opts = {}) {
    this.#o = o;
  }
  select(n: number): string {
    n = Number(n);
    if (this.#o.type === "ordinal") {
      const a = n % 10, b = n % 100;
      if (a === 1 && b !== 11) return "one";
      if (a === 2 && b !== 12) return "two";
      if (a === 3 && b !== 13) return "few";
      return "other";
    }
    return n === 1 ? "one" : "other";
  }
  resolvedOptions() {
    return { locale: "en-US", type: "cardinal", ...this.#o };
  }
  static supportedLocalesOf = NumberFormat.supportedLocalesOf;
}

class RelativeTimeFormat {
  #o: Opts;
  constructor(_l?: unknown, o: Opts = {}) {
    this.#o = o;
  }
  format(v: number, unit: string): string {
    const u = String(unit).replace(/s$/, "");
    if (!["second", "minute", "hour", "day", "week", "month", "quarter", "year"].includes(u)) throw new RangeError(`Invalid unit argument for format() '${unit}'`);
    v = Number(v);
    if (this.#o.numeric === "auto") {
      const special: Record<string, Record<number, string>> = {
        day: { 0: "today", 1: "tomorrow", [-1]: "yesterday" },
        second: { 0: "now" },
        year: { 0: "this year", 1: "next year", [-1]: "last year" },
        month: { 0: "this month", 1: "next month", [-1]: "last month" },
        week: { 0: "this week", 1: "next week", [-1]: "last week" },
      };
      const s = special[u]?.[v];
      if (s) return s;
    }
    const abs = Math.abs(v);
    const body = `${new NumberFormat().format(abs)} ${u}${abs === 1 ? "" : "s"}`;
    return v < 0 || Object.is(v, -0) ? `${body} ago` : `in ${body}`;
  }
  formatToParts(v: number, unit: string) {
    return [{ type: "literal", value: this.format(v, unit) }];
  }
  resolvedOptions() {
    return { locale: "en-US", style: "long", numeric: "always", ...this.#o };
  }
  static supportedLocalesOf = NumberFormat.supportedLocalesOf;
}

class ListFormat {
  #o: Opts;
  constructor(_l?: unknown, o: Opts = {}) {
    this.#o = o;
  }
  format(list: Iterable<string>): string {
    const a = [...list].map(String);
    const word = this.#o.type === "disjunction" ? "or" : "and";
    if (this.#o.type === "unit") return a.join(this.#o.style === "narrow" ? " " : ", ");
    if (a.length <= 1) return a.join("");
    if (a.length === 2) return `${a[0]} ${word} ${a[1]}`;
    return `${a.slice(0, -1).join(", ")}, ${word} ${a[a.length - 1]}`;
  }
  formatToParts(list: Iterable<string>) {
    return [{ type: "literal", value: this.format(list) }];
  }
  resolvedOptions() {
    return { locale: "en-US", type: "conjunction", style: "long", ...this.#o };
  }
  static supportedLocalesOf = NumberFormat.supportedLocalesOf;
}

class Segmenter {
  #o: Opts;
  constructor(_l?: unknown, o: Opts = {}) {
    this.#o = o;
  }
  segment(input: string) {
    const str = String(input);
    const gran = this.#o.granularity ?? "grapheme";
    const re =
      gran === "word" ? /[\p{L}\p{N}_']+|\s+|[^\p{L}\p{N}_'\s]/gu
      : gran === "sentence" ? /[^.!?]+[.!?]*\s*/g
      : /\P{M}\p{M}*/gu;
    const segs: { segment: string; index: number; input: string; isWordLike?: boolean }[] = [];
    for (const m of str.matchAll(re)) {
      const s: any = { segment: m[0], index: m.index!, input: str };
      if (gran === "word") s.isWordLike = /[\p{L}\p{N}]/u.test(m[0]);
      segs.push(s);
    }
    return {
      [Symbol.iterator]: () => segs[Symbol.iterator](),
      containing: (i = 0) => segs.find((s) => i >= s.index && i < s.index + s.segment.length),
    };
  }
  resolvedOptions() {
    return { locale: "en-US", granularity: "grapheme", ...this.#o };
  }
  static supportedLocalesOf = NumberFormat.supportedLocalesOf;
}

const NAMES: Record<string, Record<string, string>> = {
  region: { US: "United States", GB: "United Kingdom", CA: "Canada", DE: "Germany", FR: "France", JP: "Japan", CN: "China", IN: "India", AU: "Australia" },
  language: { en: "English", "en-US": "American English", de: "German", fr: "French", es: "Spanish", ja: "Japanese", zh: "Chinese" },
  currency: { USD: "US Dollar", EUR: "Euro", GBP: "British Pound", JPY: "Japanese Yen" },
  script: { Latn: "Latin", Cyrl: "Cyrillic", Hans: "Simplified Han" },
};

class DisplayNames {
  #o: Opts;
  constructor(_l?: unknown, o: Opts = {}) {
    if (!o.type) throw new TypeError("Required option 'type' is missing");
    this.#o = o;
  }
  of(code: string): string | undefined {
    return NAMES[this.#o.type]?.[code] ?? (this.#o.fallback === "none" ? undefined : code);
  }
  resolvedOptions() {
    return { locale: "en-US", style: "long", fallback: "code", ...this.#o };
  }
  static supportedLocalesOf = NumberFormat.supportedLocalesOf;
}

class Locale {
  language: string;
  script?: string;
  region?: string;
  baseName: string;
  constructor(tag: string | Locale, _o?: Opts) {
    this.baseName = canon(String(tag));
    const p = this.baseName.split("-");
    this.language = p[0];
    for (const s of p.slice(1)) {
      if (s.length === 4) this.script = s;
      else if (s.length === 2 || /^\d{3}$/.test(s)) this.region = s;
    }
  }
  maximize() { return this; }
  minimize() { return this; }
  toString() { return this.baseName; }
}

const SUPPORTED: Record<string, string[]> = {
  calendar: ["gregory"],
  collation: ["default"],
  currency: ["EUR", "GBP", "JPY", "USD"],
  numberingSystem: ["latn"],
  timeZone: ["UTC"],
  unit: ["byte", "day", "hour", "minute", "second"],
};

const parts: Record<string, unknown> = {
  Collator, DateTimeFormat, DisplayNames, ListFormat, Locale, NumberFormat, PluralRules, RelativeTimeFormat, Segmenter,
  getCanonicalLocales: (l?: unknown) => (l === undefined ? [] : [l].flat().map((x) => canon(String(x)))),
  supportedValuesOf: (k: string) => {
    const v = SUPPORTED[k];
    if (!v) throw new RangeError(`Invalid key : ${k}`);
    return [...v];
  },
};

if (typeof g.Intl !== "object" || g.Intl === null) {
  Object.defineProperty(g, "Intl", { value: {}, writable: true, configurable: true, enumerable: false });
}
for (const [k, v] of Object.entries(parts)) {
  if (g.Intl[k] === undefined) Object.defineProperty(g.Intl, k, { value: v, writable: true, configurable: true, enumerable: false });
}

export {};
