// Phase 5 Task 4: the MCP sign-in rules PiDroid ports to Rust (`core/pidroid-core/src/mcp/oauth/rules.rs`) against
// pi-mcp 1.8.0's own functions. Both sides read the same vectors (`mcp-oauth-vectors.json`); the Rust side is
// `core/pidroid-core/tests/mcp_oauth_rules.rs`. Every `differences` row asserts pi-mcp's value, so an upstream change
// to a place where PiDroid is deliberately stricter fails here.
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";

import {
  buildAuthorizationServerDiscoveryUrls,
  discoverAuthorizationServerMetadata,
  discoverOAuthServerInfo,
  discoverProtectedResourceMetadata,
  parseWwwAuthenticate,
  selectResource,
} from "../node_modules/@earendil-works/pi-mcp/dist/oauth/discovery.js";
import { stepUpScope } from "../node_modules/@earendil-works/pi-mcp/dist/oauth/flow.js";

const vectors = JSON.parse(fs.readFileSync("../core/pidroid-core/tests/fixtures/mcp-oauth-vectors.json", "utf8"));

/** `undefined` as `null`, since the vectors are JSON. */
const nul = (v) => (v === undefined ? null : v);

/** pi-mcp's challenge as the vectors write it. `bearer` is PiDroid's own field (P4), so it is not compared here. */
function challenge(header) {
  const c = parseWwwAuthenticate(header ?? undefined);
  return { resourceMetadata: nul(c.resourceMetadataUrl?.href), scope: nul(c.scope), error: nul(c.error) };
}
function withoutBearer({ bearer, ...rest }) {
  return rest;
}

/** A fetch that records each URL and answers from `routes` (by href), else 404. */
function recordingFetch(routes = {}) {
  const urls = [];
  const fetch = async (url) => {
    const href = String(url);
    urls.push(href);
    return href in routes ? Response.json(routes[href]) : new Response("not found", { status: 404 });
  };
  return { urls, fetch };
}

/** pi-mcp's `selectResource`, or "error" when it throws. */
function select(server, resource) {
  try {
    return selectResource(server, { resource });
  } catch {
    return "error";
  }
}

test("www_authenticate_matches", () => {
  assert.ok(vectors.wwwAuthenticate.length >= 12);
  for (const { header, expected } of vectors.wwwAuthenticate) {
    assert.deepEqual(challenge(header), withoutBearer(expected), `header ${JSON.stringify(header)}`);
  }
});

test("prm_urls_match", async () => {
  // F18: pi-mcp does not export the candidate list, so run its discovery against a fetch that misses everywhere.
  assert.ok(new Set(vectors.prmUrls.map((r) => r.server)).size >= 4);
  for (const { server, challenged, expected } of vectors.prmUrls) {
    const { urls, fetch } = recordingFetch();
    await assert.rejects(
      discoverProtectedResourceMetadata(server, { fetch, resourceMetadataUrl: challenged ?? undefined }),
      /HTTP 404/,
    );
    assert.deepEqual(urls, expected, `server ${server}, challenged ${challenged}`);
  }
});

test("as_metadata_urls_match", () => {
  assert.ok(vectors.asMetadataUrls.length >= 3);
  for (const { issuer, expected } of vectors.asMetadataUrls) {
    let urls;
    try {
      urls = buildAuthorizationServerDiscoveryUrls(issuer).map(({ url }) => url.href);
    } catch {
      urls = null;
    }
    assert.deepEqual(urls, expected, `issuer ${issuer}`);
  }
});

test("select_resource_matches", () => {
  assert.ok(vectors.selectResource.length >= 6);
  for (const { server, resource, expected } of vectors.selectResource) {
    assert.equal(select(server, resource), expected, `server ${server}, resource ${resource}`);
  }
});

test("step_up_scope_matches", () => {
  for (const { granted, challenged, expected } of vectors.stepUpScope) {
    assert.equal(nul(stepUpScope(granted ?? undefined, challenged ?? undefined)), expected, `${granted} + ${challenged}`);
  }
});

/** pi-mcp's side of each difference, by case name. */
const piMcpSide = {
  // pi-mcp sends no `resource` without a PRM (`PMO/discovery.js` L141–L143).
  "resource-without-prm": async ({ server }) => nul(selectResource(server, undefined)),
  // pi-mcp trims one trailing slash on either side before comparing issuers (`PMO/discovery.js` L91–L97).
  "issuer-trailing-slash": async ({ expected, issuer }) => {
    const metadata = {
      issuer,
      authorization_endpoint: `${issuer.replace(/\/$/, "")}/authorize`,
      token_endpoint: `${issuer.replace(/\/$/, "")}/token`,
      response_types_supported: ["code"],
    };
    const { fetch } = recordingFetch({ [buildAuthorizationServerDiscoveryUrls(expected)[0].url.href]: metadata });
    try {
      await discoverAuthorizationServerMetadata(expected, { fetch });
      return "accepted";
    } catch {
      return "mismatch";
    }
  },
  // pi-mcp parses a `DPoP` challenge as it does a `Bearer` one.
  "dpop-challenge": async ({ header }) => challenge(header),
  // pi-mcp falls back to the server's origin when the PRM fails validation (`PMO/discovery.js` L104–L114, L125).
  "invalid-prm": async ({ server, prm }) => {
    const routes = {};
    for (const url of vectors.prmUrls.find((r) => r.server === server && !r.challenged).expected) routes[url] = prm;
    const { fetch } = recordingFetch(routes);
    try {
      return (await discoverOAuthServerInfo(server, { fetch })).authorizationServerUrl;
    } catch {
      return "error";
    }
  },
};

test("differences_hold_upstream", async () => {
  assert.deepEqual(vectors.differences.map((d) => d.case).sort(), Object.keys(piMcpSide).sort());
  for (const { case: name, input, piMcp, pidroid, why } of vectors.differences) {
    assert.ok(why, `${name} says why`);
    assert.notDeepEqual(piMcp, pidroid, `${name} is a difference`);
    assert.deepEqual(await piMcpSide[name](input), piMcp, `pi-mcp's ${name}`);
  }
});
