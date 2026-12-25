# Tappable links in conversations (pid-tshl)

**Goal:** tapping a link in a user or assistant message opens it through the existing trusted link path.

**Architecture:** `ui/lib/safe_markdown.dart` gains `MarkdownLinks`, an inherited widget carrying
`open: Future<void> Function(Uri)`. A `SafeMarkdown` under it calls `open` when a link is tapped; anywhere else links
stay inert, so Settings pages (about, What's new, known limits) don't change. `ConversationPage` wraps its page in one
`MarkdownLinks(open: _openLink)`, the same tear-off its A2UI surfaces use (`openSurfaceLink` →
`Gateway.openLink` → `device:intents.open`). `App::open_link` puts an `http(s)` URL in the URL parser's normal form
before the request, since `/device/open` refuses any other and written links usually aren't in it
(`https://a.example`). No bridge or stored-format change, and no new UI-side scheme list: the UI only refuses an
address that has no scheme. `markdown` moves to 7.4.0, which keeps a bare URL's percent-encoding
(`autolink_extension_syntax.dart`; 7.3.1 encodes `%` twice).

**Upstream:** flutter_markdown_plus 1.1.0 (latest on pub.dev, checked 2026-12-24) builds a `TapGestureRecognizer` per
link and calls `onTapLink(text, href, title)` (`lib/src/widget.dart` `createLink`); it parses GitHub-flavored
Markdown by default, so bare URLs are links too (`lib/src/widget.dart` `_parseMarkdown`).

**Constraints**
- Nothing opens without a tap. `plainLinks` (A2UI surfaces) stays inert, under `MarkdownLinks` too.
- Long-press selection and copy keep working.
- A link whose address is no URI, or has no scheme, shows "This link is not a valid address." and calls nothing.

**Review focus:** link with formatted label; link in a list, heading, quote or table; long-press on a link; a link in
a streaming reply; a disguised label (the approval card shows Rust's URL, not the label).

## Task 1: the opener in SafeMarkdown

Files: `ui/lib/safe_markdown.dart`, `ui/test/safe_markdown_test.dart`. Tests first: tap on a Markdown link and a bare
URL calls `open` with that URI; formatted label, list, table; `plainLinks` and no `MarkdownLinks` give no call; long
press selects and doesn't open.

## Task 2: the conversation page

Files: `ui/lib/conversation/conversation_page.dart` (one wrapper), `ui/test/conversation_links_test.dart`. Tests
first: tapping a link in an assistant reply and in a user message calls `openLink(url)`; `denied` shows the snackbar
and the page stays; `ask` shows the approval card dialog.

## Task 3: verify

`flutter analyze`, `flutter test`, a review by a second agent, and a run.cloud emulator check.
