---
id: pid-tshl
status: open
deps: []
links: []
created: 2026-12-19T01:41:52Z
type: feature
priority: 1
tags: [ui,  ux,  owner-observations]
---
# Make URLs in conversation text tappable

Owner observation: URLs in text the agent writes are highlighted in blue, but tapping them does nothing. The user must select and copy a URL, then paste it into a browser.

Root cause: ui/lib/safe_markdown.dart passes an empty handler to flutter_markdown_plus:

  onTapLink: (text, href, title) {},

so links get the link style but no tap action. The class comment says links are "styled but inert (opening links is 1d's device:intents.open)".

Wanted: make conversation links tappable by reusing the existing trusted link path, not by adding a second opener. shell.dart's openSurfaceLink already asks Rust (Gateway.openLink, device:intents.open), validates the URL and shows the pending approval card when the request asks. It is used for A2UI surface links today (conversation_page.dart _openLink, home_page.dart _openLink). Thread a callback from the page into SafeMarkdown and use it in onTapLink.

Details:
- Keep the existing plainLinks mode inert: A2UI surfaces must still render links as text without a target (ui/lib/home/surface_view.dart, upstream markdown_subset link_rendered_as_text_without_target).
- Long-press selection and copy must keep working alongside the tap target.
- A bare URL that the Markdown parser autolinks should get the same treatment as an explicit Markdown link.
- Do not open anything without a tap, and let the existing Rust link policy decide schemes and approval. Non-http(s) links should follow that policy rather than a new UI-side allowlist.

Acceptance: tapping an http(s) link in an assistant or user message opens it externally, or shows the existing link-approval card, and the page keeps working when the link is denied. A widget test covers the tap callback and that plainLinks surfaces still have no tap target.

## Acceptance Criteria

Tapping an http(s) link in conversation Markdown opens it through the existing trusted link path (Gateway.openLink / device:intents.open), showing its approval card when needed. Selection and copy still work, nothing opens without a tap, and A2UI surfaces with plainLinks stay inert.

