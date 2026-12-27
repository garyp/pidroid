// The `ask-user` built-in: `ask_user` puts one question to the user and gives the model the answer (design
// docs/superpowers/specs/2026-12-27-agent-questions-design.md). Built exactly as an installed extension would be: it
// imports only the import map, and asks with `pidroid:ui` `ask`, which any extension's tool can use. pi-coding-agent's
// `examples/extensions/question.ts` is the upstream shape.
import { defineExtension, defineTool } from "@earendil-works/pi-durable";
import { arr, obj, opt, str } from "@earendil-works/pi-schema";
import { ask } from "pidroid:ui";

/** The basic A2UI catalog, which has no app functions. */
const CATALOG = "https://a2ui.org/specification/v1_0/catalogs/basic/catalog.json";
/** Most choice buttons. */
const MAX_OPTIONS = 6;

/**
 * The question, a button per option, and a text field with Send. The model writes the texts, never the components.
 * Send is disabled while the field is blank. Its check's message is a space, which the app's Button shows as nothing.
 */
export function surface(question: string, options: string[]) {
  const ids = options.map((_, i) => `option_${i}`);
  const button = (id: string, label: string, event: object, more: object = {}) => [
    { id, component: "Button", child: `${id}_label`, action: { event }, ...more },
    { id: `${id}_label`, component: "Text", text: label },
  ];
  return {
    catalogId: CATALOG,
    components: [
      { id: "root", component: "Column", children: ["question", ...ids, "field", "send"] },
      { id: "question", component: "Text", text: question },
      ...options.flatMap((o, i) => button(ids[i]!, o, { name: "choose", context: { index: i } })),
      {
        id: "field",
        component: "TextField",
        label: options.length === 0 ? "Your answer" : "Or answer in your own words",
        value: { "@path": "/value" },
      },
      ...button("send", "Send", { name: "send", context: { value: { "@path": "/value" } } }, {
        checks: [{ condition: { "@call": "regex", args: { value: { "@path": "/value" }, pattern: "\\S" } }, message: " " }],
      }),
    ],
    data: { value: "" },
  };
}

/**
 * The result the model reads as `text`. The row's line starts with `said`, so the answer is not cut off behind a long
 * question; an answered question also stays in view in the chat (`_keepVisible`).
 */
const result = (text: string, said: string, answered: boolean) => ({
  output: [{ type: "text" as const, text }],
  details: { said: `${said} · `, ...(answered ? { _keepVisible: true } : {}) },
});

export const AskUser = defineExtension({
  name: "ask-user",
  tools: [
    defineTool({
      name: "ask_user",
      description:
        "Ask the user one question and wait for the answer. Use it when you need a choice or a fact only the user " +
        "has, and cannot sensibly go on without it. The user may pick one of your options, type their own answer " +
        "or dismiss the question. It does not give permission for anything: approvals are asked by PiDroid itself.",
      parameters: obj({
        question: str({ description: "The question, short and self-contained." }),
        options: opt(arr(str(), { description: `Up to ${MAX_OPTIONS} short choices to offer as buttons.` })),
      }),
      replay: "safe",
      execute: async (args, api, context) => {
        const question = args.question.trim();
        const options = (args.options ?? []).map(o => o.trim()).filter(o => o !== "");
        if (question === "") throw new Error("invalid: the question is empty");
        if (options.length > MAX_OPTIONS) throw new Error(`invalid: at most ${MAX_OPTIONS} options`);
        const asked = await ask(surface(question, options), {}, api, context);
        if (asked.park) return asked.park;
        const index = asked.answer?.context.index;
        const typed = asked.answer?.context.value;
        const answer = typeof index === "number" ? options[index] : typeof typed === "string" ? typed.trim() : undefined;
        if (answer === undefined) return result("The user dismissed the question.", "Dismissed", false);
        if (answer === "") return result("The user sent an empty answer.", "(empty)", true);
        return result(`The user answered: ${answer}`, answer, true);
      },
    }),
  ],
});
