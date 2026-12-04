// skill-pack: an extension that brings a skill and nothing else.
//
// Its skill is `skills/trip-notes/SKILL.md`: every folder with a `SKILL.md` under the package's `skills/` folder is a
// skill (or list them in package.json under `"pi": { "skills": [...] }`). PiDroid lists the skill once the user installs
// the extension, at its installed path, `/extensions/skill-pack/<version>/skills/trip-notes/SKILL.md`; the model reads
// it there with the `read` tool. Skill files are not code: they are never loaded or transpiled.
import { defineExtension } from "@earendil-works/pi-durable";

export const SkillPack = defineExtension({ name: "skill-pack", tools: [] });
