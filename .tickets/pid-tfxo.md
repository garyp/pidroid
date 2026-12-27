---
id: pid-tfxo
status: open
deps: []
links: [pid-jlkp, pid-0g0f, pid-0pui, pid-dzh4]
created: 2026-12-17T14:44:50Z
type: task
priority: 2
tags: [ext-providers, tinfoil, owner, tests]
---
# Live check of web_search and web_fetch with a real Tinfoil key

Follow-up to pid-jlkp, which built the tools against a loopback web-search enclave (recorded attestation, mock MCP server). Needs a real Tinfoil key, so the owner stores one on a phone or emulator, then check: (1) the response shapes of search and fetch match what runtime-js/src/builtins/tinfoil/websearch.ts renders (docs.tinfoil.sh/guides/mcp-websearch.md is the only source so far); (2) what a direct MCP call costs (the docs give USD 0.05 only for the chat-request form used by answer mode) and then say so in the tool description; (3) the real server's answer to notifications/initialized over EHBP (websearch.ts treats a failed one as sent); (4) the approval flow: the attestation GET to websearch.tinfoil.sh/.well-known/tinfoil-attestation is a net request of its own that is not covered by the call's POST /mcp request, so it may raise a second card, and the MCP requests must carry the call's lease (the fetch shim follows AbortSignal.any); fix either by declaring it or by attesting through the call; (5) answer mode with a real model and web_search_options; (6) tinfoil_status reports both enclaves.

## Acceptance Criteria

web_search (both modes) and web_fetch work on a device with a real key, with one approval card per call, and the cost is documented.


## Notes

**2026-12-17T19:46:17Z**

2026-12-17: item (4) is partly covered without a key: core tests ext_tool_origin.rs (real runtime, mock tool server) show a tool's request to a tool origin runs under the call's lease with one card and the key injected, and tinfoil_web_tools.rs shows the card text. Still needs a live check: the websearch enclave's attestation GET (not mocked in Rust), plus items 1, 2, 3, 5, 6. The fetch tool is named tinfoil_web_fetch (a built-in web_fetch exists).

**2026-12-17T21:37:12Z**

Review finding, unconfirmed: web_search and tinfoil_web_fetch declare the same request (POST websearch.tinfoil.sh/mcp), so an Always/1 hour grant given on a search card may also cover fetch calls. Check how PolicyStore keys the grant; if it holds, give fetch its own declared request or ask every time. Also check allowed_domains/category/max_results are not shown on the card (low risk).

**2026-12-18T10:02:39Z**

Answered by a mock-enclave test (tinfoil_web_tools.rs an_allowed_search_reaches_the_enclave_through_egress): the attestation GET to websearch.tinfoil.sh raises its own card (its nonce is in the URL, so a one-time approval cannot be declared ahead), and the verifier retries each refusal with a new nonce, so a card per try. Check live how many cards a first search shows; consider whether the attestation read should ask at all.

**2026-12-18T13:51:14Z**

Spike (2026-12-18): answer mode through pi-ai works on the request side (onPayload adds web_search_options; the sealed request goes out as a normal streamed chat, with the model's thinking switch and a large max_completion_tokens) but pi-ai drops delta.annotations, so the url_citation sources are lost and only inline [n] markers stay; the provider also ignores a caller's options.fetch, so the response cannot be tee'd. Kept the raw fetch. Check live whether answers carry sources in the stream and whether streaming works with web_search_options.

**2026-12-18T13:56:48Z**

Check the server's real query length limit (we allow 2000 characters; a longer query than the server takes should come back as its error, readable in the tool result).

**2026-12-21T23:13:02Z**

2026-12-21: docs.tinfoil.sh/guides/mcp-websearch.md now gives a query limit of about 400 characters for search; websearch.ts allows 2000 (MAX_QUERY_CHARS). Check live whether longer queries are refused. Tinfoil also added deepseek-v4-1-flash-1214; consider it as DEFAULT_ANSWER_MODEL. Keyless live check: both enclaves verify with PiDroid's pins and attest a post-quantum key.

**2026-12-22T12:22:35Z**

Device check by the owner (2026-12-22, dev build of main be8be407): 1) web search works. 2) A first search in results mode shows two cards (the search, then the attestation fetch). 3) Answer mode: the tool output lists all the sources, so the extension delivers them; the model did not link them in its reply. Still to check: tinfoil_status for both enclaves, a long fetch URL on the card, a query between 400 and 2000 characters, the server's real query limit.

**2026-12-22T12:27:38Z**

Device check 4 (owner): tinfoil_status reported the web-search enclave as not verified after searches in both modes. Cause: status only read the last check (which expires and is lost on a restart). Status now verifies the web-search enclave itself, naming the call, so the attestation fetch asks on a card like a search's. Re-check on a device.

**2026-12-22T12:57:18Z**

Review of the status/source-nudge change: cancelled or refused status checks now report their reason and are not remembered as failures; the shared call signal across overlapping calls is pid-oafl.

**2026-12-24T15:20:22Z**

2026-12-24: also check that answer mode's reply carries X-Tinfoil-Usage-Metrics with cost_usd through the enclave client on a device, and that Settings → Budgets shows it under web_search (pid-mnef).

**2026-12-25T09:20:45Z**

Owner, 2026-12-25, released 2.1.0: a results-mode search showed one approval card and the fetch after it showed none. The choice tapped was not reported (1 hour was suggested). The shared-grant finding above is confirmed by code and test, and is filed as pid-0g0f.

**2026-12-25T10:12:46Z**

2026-12-25 (pid-0g0f): check on a phone with a real key what the emulator cannot: after a successful attestation the sealed POST /mcp of a fetch goes out under the fetch card's lease with no second card (core test broker::a_pages_card_lease_covers_the_transport_of_its_call_only stands in); real fetch results, and redirect behaviour (the server follows redirects, which the app does not see); whether chat completions honour web_search_options.external_web_access: false in answer mode.

**2026-12-25T10:47:18Z**

2026-12-25 (code review of pid-0g0f): answer mode sends web_search_options.external_web_access: false so the chat model opens no page. This is unverified against the real server (taken from docs.tinfoil.sh/guides/web-search.md): check that a real answer-mode request reads no page.

**2026-12-25T11:21:10Z**

Before 2.2.0 is released (product manager, 2026-12-25): on a 2.2.0 build with a real Tinfoil key, check that answer mode with external_web_access: false opens no page, along with the fetch card and its single approval. The other checks above may follow.

**2026-12-26T07:56:00Z**

Owner, 2026-12-26: the checks with the PiDroid dev app are skipped for 2.2.0 ("In this instance I'm ok skipping those checks and just validating the release build later"). This ticket stays open for later and no longer gates 2.2.0, including the 2026-12-25 pre-release check (answer mode opens no page; the fetch card and its single approval).

**2026-12-26T14:49:46Z**

Moved out of the released 2.2.0 epic (pid-40lr) on 2026-12-26, unfinished; it has no parent until it is prioritised.

**2026-12-27T11:25:57Z**

2026-12-27: 2.3.0 is published. The owner's phone tests of it (pid-dzh4) include a real-key answer-mode search with and without page opening (the option from pid-0pui) and the fetch card.
