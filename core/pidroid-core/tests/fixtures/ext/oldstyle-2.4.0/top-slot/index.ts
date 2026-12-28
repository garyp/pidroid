// Written for PiDroid 2.4.0: a surface every conversation shows is set by a call at the top level.
import { defineExtension } from "@earendil-works/pi-durable";
import { setSlot } from "pidroid:ui";

export const TopSlot = defineExtension({ name: "top-slot", tools: [] });

await setSlot("status", "seg", { components: [{ id: "root", component: "Text", text: "hi" }] });
