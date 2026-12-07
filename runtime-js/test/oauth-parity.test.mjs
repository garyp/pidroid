// Plan 2h Task 1 (C11): PiDroid's OAuth method table (`providers/oauth.rs`) against pi-ai 1.8.0's own flows. Strings
// must appear as literals in oauth.rs; numbers are compared as numbers; the one asserted difference is the agent name.
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";

const UP = "node_modules/@earendil-works/pi-ai/dist/auth/oauth";
const rs = fs.readFileSync("../core/pidroid-core/src/providers/oauth.rs", "utf8");
const chatgpt = fs.readFileSync(`${UP}/openai-chatgpt.js`, "utf8");
const openrouter = fs.readFileSync(`${UP}/openrouter.js`, "utf8");
const pkce = fs.readFileSync(`${UP}/pkce.js`, "utf8");

/** The right-hand side of upstream's `const NAME = <expr>;`. */
function upstream(src, name) {
  const m = src.match(new RegExp(`^const ${name} = (.+);$`, "m"));
  assert.ok(m, `upstream defines ${name}`);
  return m[1];
}
/** The value of an upstream string constant (plain or template literal without substitutions). */
function str(src, name) {
  const m = upstream(src, name).match(/^["`](.*)["`]$/);
  assert.ok(m, `${name} is a string`);
  return m[1];
}
/** An upstream numeric expression such as `5 * 60 * 1000` or `30_000`, evaluated (digits, `*`, `_` only). */
function num(src, name) {
  const e = upstream(src, name);
  assert.match(e, /^[0-9_ *]+$/, `${name} is a plain numeric expression`);
  return Function(`"use strict"; return (${e.replaceAll("_", "")});`)();
}
function hasLiteral(s) {
  assert.ok(rs.includes(`"${s}"`), `oauth.rs has the literal "${s}"`);
}
/** The milliseconds of `pub const NAME: Duration = Duration::from_secs(N);`. */
function rustMs(name) {
  const m = rs.match(new RegExp(`pub const ${name}: Duration = Duration::from_secs\\((\\d+)\\);`));
  assert.ok(m, `oauth.rs defines ${name}`);
  return Number(m[1]) * 1000;
}

test("strings_match_upstream", () => {
  for (const n of ["DYNAMIC_CLIENT_ID", "AUTHORIZE_URL", "TOKEN_URL", "RESOURCE", "CALLBACK_PATH"]) hasLiteral(str(chatgpt, n));
  for (const n of ["AUTHORIZE_URL", "TOKEN_URL"]) hasLiteral(str(openrouter, n));
  hasLiteral("/oauth/callback/");
  assert.match(openrouter, /path: `\/oauth\/callback\/\$\{crypto\.randomUUID\(\)\}`/);
  hasLiteral("S256");
  assert.match(chatgpt, /code_challenge_method: "S256"/);
  assert.match(openrouter, /code_challenge_method: "S256"/);
  const direct = str(chatgpt, "DIRECT_TOKEN_SCOPE");
  const scopes = str(chatgpt, "SCOPE").replaceAll("${DIRECT_TOKEN_SCOPE}", direct).split(" ");
  assert.ok(scopes.length >= 6);
  for (const s of scopes) hasLiteral(s);
});

test("numbers_match_upstream", () => {
  assert.equal(num(openrouter, "LOGIN_TIMEOUT_MS"), rustMs("SIGN_IN_TIMEOUT"));
  assert.equal(num(openrouter, "TOKEN_EXCHANGE_TIMEOUT_MS"), rustMs("EXCHANGE_TIMEOUT"));
  const port = rs.match(/port: RedirectPort::Fixed\((\d+)\)/);
  assert.ok(port, "oauth.rs has a fixed redirect port");
  assert.equal(num(chatgpt, "CALLBACK_PORT"), Number(port[1]));
  const bytes = rs.match(/pub const PKCE_BYTES: usize = (\d+);/);
  assert.ok(bytes, "oauth.rs defines PKCE_BYTES");
  assert.equal(Number(pkce.match(/new Uint8Array\((\d+)\)/)[1]), Number(bytes[1]));
  assert.equal(Number(chatgpt.match(/randomBytes\((\d+)\)/)[1]), Number(bytes[1]));
});

test("agent_name_hint_is_the_one_difference", () => {
  assert.equal(str(chatgpt, "AGENT_NAME_HINT"), "Pi");
  assert.ok(rs.includes('("agent_name_hint", "PiDroid")'));
});
