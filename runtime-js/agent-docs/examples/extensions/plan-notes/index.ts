// plan-notes: a `/plan` command that asks for the steps of a plan, shows them as a widget above the composer and as a
// `n/m` segment in the status row, and ticks a step off when the user taps it.
//
// What only PiDroid has (see /resources/docs/extension-ui.md):
// - `definePiDroidExtension` (`pidroid:extension`): the object the module exports as its default, holding the extension,
//   its commands and its tap handler. Loading the module does nothing else; PiDroid registers what the object holds.
// - `commands`: `/plan` appears in the composer's `/` sheet. Its handler runs in its own run, and `ctx.ui.input`
//   asks the user in place of the composer. The handler runs from the top again after each answer, with the answers
//   it already got returned at once, so it does nothing with side effects before its last question: it shows the plan
//   and sends its message only once every step is in.
// - `setSlot` and `updateSlot`: the widget is a surface in `aboveComposer`, the count a surface in `status`. Both are
//   set for the one conversation (`conversationId`). Their text is bound to the surfaces' data models, so ticking a
//   step changes a few values with `updateSlot` and never rebuilds a component.
// - `onAction`: a tap on a step. The handler keeps no state of its own: the plan lives in the widget's data model, and
//   each button's action context binds to it (`{ "@path": ... }`), so the tap carries the step's index and the plan as
//   the surface shows it, and works after PiDroid restarts the runtime. A second tap that lands before the app has
//   shown the first one's change still sees the old values: taps on two different steps both stick, but the count
//   stays off by the missed tap until the next tap, and two quick taps on one step count once.
//
// The extension adds no tool, so it gives `tools: []`.
import { definePiDroidExtension } from "pidroid:extension";
import { setSlot, updateSlot, type CommandHandler, type ActionHandler } from "pidroid:ui";

/** The key of the widget and of the status segment. */
const KEY = "plan";
/** The most steps a plan takes. */
const MAX_STEPS = 8;

/** The segment's text: how many steps are done. */
const count = (done: boolean[]): string => `Plan ${done.filter(Boolean).length}/${done.length}`;

/** A step's button text: a mark for its state, then the step. */
const label = (step: string, done: boolean): string => `${done ? "✓" : "○"} ${step}`;

/**
 * The widget: the plan's title, then one borderless button per step. The button's text is bound to `/labels/<i>`, and a
 * tap sends `toggle` with the step's index, the step and the plan's `done` flags as the surface holds them.
 */
function widget(title: string, steps: string[], done: boolean[]) {
  const ids = steps.map((_, i) => `step_${i}`);
  return {
    components: [
      { id: "root", component: "Card", child: "body" },
      { id: "body", component: "Column", children: ["title", ...ids] },
      { id: "title", component: "Text", text: title },
      ...steps.flatMap((_, i) => [
        {
          id: ids[i],
          component: "Button",
          variant: "borderless",
          child: `${ids[i]}_label`,
          action: {
            event: { name: "toggle", context: { index: i, step: { "@path": `/steps/${i}` }, done: { "@path": "/done" } } },
          },
        },
        { id: `${ids[i]}_label`, component: "Text", text: { "@path": `/labels/${i}` } },
      ]),
    ],
    data: { steps, done, labels: steps.map((s, i) => label(s, done[i] === true)) },
  };
}

/** Puts the plan in conversation `conversationId`: the widget above the composer, and the count in the status row. */
async function show(conversationId: string, title: string, steps: string[], done: boolean[]): Promise<void> {
  const opts = { conversationId };
  await setSlot("aboveComposer", KEY, widget(title, steps, done), opts);
  await setSlot(
    "status",
    KEY,
    {
      components: [{ id: "root", component: "Text", variant: "caption", text: { "@path": "/label" } }],
      data: { label: count(done) },
    },
    opts,
  );
}

/** `/plan`: asks for the steps one at a time, then shows the plan. */
const plan: CommandHandler = async (args, ctx) => {
  const title = args.trim() || "Plan";
  const steps: string[] = [];
  // One dialog at a time: each answer reruns this handler, which gets the earlier answers back at once.
  while (steps.length < MAX_STEPS) {
    const step = await ctx.ui.input(title, steps.length === 0 ? "First step" : "Next step (empty to finish)");
    const text = step?.trim();
    if (!text) break;
    steps.push(text);
  }
  if (steps.length === 0) {
    ctx.ui.notify("No steps, so no plan.", "warning");
    return;
  }
  const done = steps.map(() => false);
  await show(ctx.conversationId, title, steps, done);
  // Added to the conversation without starting an answer; the model reads it with the user's next message.
  await ctx.sendUserMessage(`My plan "${title}": ${steps.map((s, i) => `${i + 1}. ${s}`).join("; ")}`, {
    triggerTurn: false,
  });
};

/** A tap on a step of the widget ticks it off, or back on. */
const tick: ActionHandler = async (action, ctx) => {
  if (action.name !== "toggle" || action.slot !== "aboveComposer" || action.key !== KEY) return;
  const { index, step, done } = action.context;
  if (typeof index !== "number" || !Number.isInteger(index) || typeof step !== "string") return;
  if (!Array.isArray(done) || index < 0 || index >= done.length) return;
  const flags = done.map(d => d === true);
  flags[index] = !flags[index];
  const opts = { conversationId: ctx.conversationId };
  await updateSlot("aboveComposer", KEY, `/done/${index}`, flags[index], opts);
  await updateSlot("aboveComposer", KEY, `/labels/${index}`, label(step, flags[index] === true), opts);
  await updateSlot("status", KEY, "/label", count(flags), opts);
};

export default definePiDroidExtension({
  name: "plan-notes",
  tools: [],
  commands: { plan: { description: "Ask for the steps of a plan and keep them above the composer", handler: plan } },
  onAction: tick,
});
