// A question a tool asked and what the user did, as one transcript entry in the tool's conversation. Rust writes its
// text, from the dialog that was shown and the button that was tapped (core/pidroid-core/src/exchange.rs), and
// `answerRun` (lifecycle.ts) stores it in the commit that delivers the answer. The model does not see it: it gets the
// answer in the tool's result. Whatever shows, searches or exports the entry reads it with `exchangeOf`.
import type { EntryRecord } from "@earendil-works/pi-durable";
import { isObject, isString } from "./guards.ts";

/** The transcript entry kind of a question and its answer (the model does not see it). */
export const EXCHANGE_KIND = "pidroid.exchange";

/** `atMs`: when the user answered. Without `answer`, the user dismissed the question. */
export type Exchange = {
  /** Who asked, as the dialog's header said. */
  asker: string;
  /** Markdown. */
  question: string;
  atMs: number;
  /** What the user put in, and the tapped button's label where that alone does not say what they chose. */
  answer?: { fields: { label?: string; value: string }[]; button?: string };
};

const isOptionalString = (v: unknown): v is string | undefined => v === undefined || isString(v);

const isField = (v: unknown): boolean => isObject(v) && isString(v.value) && isOptionalString(v.label);

const isAnswer = (v: unknown): boolean =>
  isObject(v) && Array.isArray(v.fields) && v.fields.every(isField) && isOptionalString(v.button);

/**
 * The exchange `entry` holds; undefined for another kind, another shape, or an entry with `byTaskId`. A tool can append
 * an entry of any kind, and Durable marks what a task appends with `byTaskId`: such an entry would be an extension's
 * words shown as the user's.
 */
export function exchangeOf(entry: EntryRecord): Exchange | undefined {
  const { data } = entry;
  if (entry.kind !== EXCHANGE_KIND || entry.byTaskId !== undefined || !isObject(data)) return undefined;
  const { asker, question, atMs, answer } = data;
  if (!isString(asker) || !isString(question) || typeof atMs !== "number") return undefined;
  if (answer !== undefined && !isAnswer(answer)) return undefined;
  return data as Exchange;
}

/** The answer as text: `label: value` per field, then the button, one per line; `undefined` for a dismissal. */
export function answerText({ answer }: Pick<Exchange, "answer">): string | undefined {
  if (answer === undefined) return undefined;
  const fields = answer.fields.map(f => (f.label === undefined ? f.value : `${f.label}: ${f.value}`));
  return [...fields, ...(answer.button === undefined ? [] : [answer.button])].join("\n");
}
