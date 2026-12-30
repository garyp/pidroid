import 'package:pidroid/src/rust/ui/api/types.dart';
import 'package:pidroid/trusted/diff_text.dart';
import 'package:pidroid/trusted/review_card.dart' show collapsedDiffLines;

/// Shared values for the conversation, overlay and Inbox tests.

/// A line PiDroid adds to a conversation, such as a review's outcome.
UiItem noteItem(String key, String text) => UiItem(
  key: key,
  kind: UiItemKind.note,
  text: text,
  redacted: false,
  truncatedBytes: 0,
);

/// A question a tool asked and its answer: [fields] as label and value, and the tapped [button];
/// with neither, a dismissed question.
UiItem exchangeItem(
  String key,
  String question, {
  String? asker,
  List<(String?, String)> fields = const [],
  String? button,
  int? atMs,
}) => UiItem(
  key: key,
  kind: UiItemKind.exchange,
  text: '',
  exchange: UiExchange(
    asker: asker,
    question: question,
    answer: fields.isEmpty && button == null
        ? null
        : UiExchangeAnswer(
            fields: [
              for (final (label, value) in fields)
                UiExchangeField(label: label, value: value),
            ],
            button: button,
          ),
  ),
  redacted: false,
  atMs: atMs,
  truncatedBytes: 0,
);

UiItem userItem(
  String key,
  String text, {
  String? skill,
  String? template,
  int? atMs,
  int truncatedBytes = 0,
}) => UiItem(
  atMs: atMs,
  key: key,
  kind: UiItemKind.user,
  text: text,
  skill: skill,
  template: template,
  redacted: false,
  truncatedBytes: truncatedBytes,
);

/// The thinking item of assistant entry [entry] (`thinking:<entry>`).
UiItem thinkingItem(String entry, String text, {bool redacted = false}) =>
    UiItem(
      key: 'thinking:$entry',
      kind: UiItemKind.thinking,
      text: text,
      redacted: redacted,
      truncatedBytes: 0,
    );

UiItem assistantItem(
  String key,
  String text, {
  String? error,
  int? atMs,
  int truncatedBytes = 0,
}) => UiItem(
  atMs: atMs,
  key: key,
  kind: UiItemKind.assistant,
  text: text,
  error: error,
  redacted: false,
  truncatedBytes: truncatedBytes,
);

UiItem toolItem(
  String callId, {
  String name = 'write',
  String? argsJson,
  bool done = true,
  bool isError = false,
  String text = '',
  String? detailsJson,
  int truncatedBytes = 0,
  String? key,
  String? resultId,
}) => UiItem(
  key: key ?? 'tool:$callId',
  kind: UiItemKind.tool,
  text: text,
  tool: UiToolCall(
    callId: callId,
    name: name,
    argsJson: argsJson,
    done: done,
    resultId: resultId,
    isError: isError,
    detailsJson: detailsJson,
  ),
  redacted: false,
  truncatedBytes: truncatedBytes,
);

UiSlot slot(
  String callId, {
  String? taskId,
  String name = 'write',
  String status = 'running',
  String? output,
  String? detailsJson,
  int truncatedBytes = 0,
  List<String> nestedTaskIds = const [],
}) => UiSlot(
  callId: callId,
  taskId: taskId,
  nestedTaskIds: nestedTaskIds,
  name: name,
  status: status,
  output: output,
  detailsJson: detailsJson,
  truncatedBytes: truncatedBytes,
);

UiConversation conversation(
  List<UiItem> items, {
  bool hasEarlier = false,
  bool canLoadEarlier = false,
  bool hasLater = false,
  String conversationId = '1',
}) => UiConversation(
  rev: 1,
  items: items,
  hasEarlier: hasEarlier,
  canLoadEarlier: canLoadEarlier,
  hasLater: hasLater,
  conversationId: conversationId,
);

/// The components of the `status-line` built-in's segment
/// (`runtime-js/src/builtins/status-line/index.ts`).
const statusSegment = r'''[
  {"id":"root","component":"Button","variant":"borderless","child":"row",
   "action":{"functionCall":{"@call":"openModelPicker","args":{}}}},
  {"id":"row","component":"Row","align":"center","children":["provider","line"],
   "@accessibility":{"label":{"@path":"/app/conversation/statusSpoken"}}},
  {"id":"provider","component":"Text","variant":"caption","@accessibility":{"hidden":true},
   "text":{"@path":"/app/conversation/providerLabel"}},
  {"id":"line","component":"Text","variant":"caption","@accessibility":{"hidden":true},
   "text":{"@call":"formatString","args":{"value":"${/app/conversation/folderPrefix}${/app/conversation/modelLabel}${/app/conversation/statsSuffix}"}}}
]''';

UiLive live({
  List<UiSlot> slots = const [],
  String? streaming,
  String? streamingThinking,
  int? retryAtMs,
  String? failure,
  UiChatAgent? agent,
  bool loaded = true,
}) => UiLive(
  busy: slots.isNotEmpty || streaming != null,
  streaming: streaming,
  streamingThinking: streamingThinking,
  retryAtMs: retryAtMs,
  failure: failure,
  waiting: const [],
  slots: slots,
  agent: agent,
  loaded: loaded,
);

UiApproval fsApproval({
  String id = 'apr_1',
  String taskId = 'task_1',
  bool onceAllowed = true,
  bool conversationAllowed = true,
  bool alwaysAllowed = true,
  String tool = 'write',
  String? conversationId,
  int createdMs = 1764200000000,
}) => UiApproval(
  id: id,
  conversationId: conversationId,
  taskId: taskId,
  tool: tool,
  what: 'write wants to write files at /files/notes.md',
  whatTool: 'write',
  whatToolAt: 0,
  whatHostAt: 0,
  fields: const [],
  agentSays: 'I am saving the meeting notes you dictated.',
  createdMs: createdMs,
  onceAllowed: onceAllowed,
  conversationAllowed: conversationAllowed,
  alwaysAllowed: alwaysAllowed,
  siteAllowed: false,
  localNetwork: false,
  usesKeys: const [],
  choices: const [],
  covered: const [],
  maxPick: 0,
);

/// A page card's line as Rust writes it, with the host's place (UTF-16) Rust gives.
UiApproval pageApproval({
  required String id,
  required String tool,
  required String url,
  String? domain,
  String method = 'GET',
  bool localNetwork = false,
  bool pinned = false,
  String? agentSays,
  List<String> usesKeys = const [],
  String? keysNote,
}) {
  final host = Uri.parse(url).hasPort
      ? '${Uri.parse(url).host}:${Uri.parse(url).port}'
      : Uri.parse(url).host;
  final action = method == 'GET'
      ? 'open a page on'
      : 'send a $method request to';
  final place = localNetwork || pinned
      ? ' a device on your local network:'
      : '';
  final lead = '$tool wants to $action$place ';
  return UiApproval(
    id: id,
    taskId: 'task_$id',
    tool: tool,
    what: '$lead$host',
    whatTool: tool,
    whatToolAt: 0,
    whatHost: host,
    whatHostAt: lead.length,
    fields: [UiField(name: 'url', value: url)],
    agentSays: agentSays,
    createdMs: 1764200000000,
    onceAllowed: true,
    conversationAllowed: !localNetwork,
    alwaysAllowed: !localNetwork,
    siteAllowed: method == 'GET' && !localNetwork,
    localNetwork: localNetwork,
    domain: domain,
    usesKeys: usesKeys,
    keysNote: keysNote,
    choices: const [],
    covered: const [],
    maxPick: 0,
  );
}

/// A look-alike origin with a 2,000-character URL (Review Focus 2).
const evilHost = 'api.anthropic.com.evil.example';
const evilOrigin = 'https://$evilHost';
final longUrl = '$evilOrigin/${'a' * (2000 - evilOrigin.length - 1)}';

UiApproval netApproval() => pageApproval(
  id: 'apr_net',
  tool: 'fetch',
  url: longUrl,
  domain: 'evil.example',
);

/// The owner's example (app-test fix-ups Task 6): a search page on www.google.com.
const googleUrl = 'https://www.google.com/search?q=x';

UiApproval googleApproval({String? domain = 'google.com'}) => pageApproval(
  id: 'apr_google',
  tool: 'web_fetch',
  url: googleUrl,
  domain: domain,
);

/// An MCP call with an integer past 2^53, as Rust shows it: its source text, as sent (C4).
const hugeArguments = '{"n":1000000000000000000000000000001}';

UiApproval hugeIntegerApproval() => UiApproval(
  id: 'apr_huge',
  taskId: 'task_huge',
  tool: 'docs_echo',
  what: 'docs_echo wants to call the tool echo on the MCP server docs',
  whatTool: 'docs_echo',
  whatToolAt: 0,
  whatHostAt: 0,
  fields: const [UiField(name: 'arguments', value: hugeArguments)],
  createdMs: 1764200000000,
  onceAllowed: true,
  conversationAllowed: false,
  alwaysAllowed: true,
  siteAllowed: false,
  localNetwork: false,
  usesKeys: const [],
  choices: const [],
  covered: const [],
  maxPick: 0,
);

/// A redirect hop egress pinned to a device on the local network, as Rust builds its card: the
/// host and the URL name the pinned address (C4).
UiApproval pinnedIpApproval() {
  const lead =
      'web_fetch wants to open a page on a device on your local network: ';
  const host = 'nas.example (192.168.1.5)';
  return UiApproval(
    id: 'apr_pinned_ip',
    taskId: 'task_pinned_ip',
    tool: 'web_fetch',
    what: '$lead$host',
    whatTool: 'web_fetch',
    whatToolAt: 0,
    whatHost: host,
    whatHostAt: lead.length,
    fields: const [
      UiField(name: 'url', value: 'http://nas.example/admin (192.168.1.5)'),
    ],
    createdMs: 1764200000000,
    onceAllowed: true,
    conversationAllowed: false,
    alwaysAllowed: false,
    siteAllowed: false,
    localNetwork: true,
    usesKeys: const [],
    choices: const [],
    covered: const [],
    maxPick: 0,
  );
}

/// A POST: no site options.
UiApproval postApproval() => pageApproval(
  id: 'apr_post',
  tool: 'web_fetch',
  url: 'https://api.example.com/v1',
  method: 'POST',
);

/// A redirect hop to a device on the local network, as Rust builds its card.
UiApproval localApproval() => pageApproval(
  id: 'apr_local',
  tool: 'web_fetch',
  url: 'http://192.168.1.10/admin',
  localNetwork: true,
);

/// A same-origin redirect hop inside a pinned device, as Rust builds its card: not
/// `localNetwork` (it keeps the page and site options, but never subdomains), and its line
/// names the device.
UiApproval pinnedSameOriginApproval() => pageApproval(
  id: 'apr_pinned',
  tool: 'web_fetch',
  url: 'http://192.168.1.10/next',
  pinned: true,
);

/// A line of a review card; [framed] marks the proposer's words.
UiReviewLine reviewLine(
  String text, {
  bool strong = false,
  bool framed = false,
  bool mono = false,
}) => UiReviewLine(text: text, strong: strong, framed: framed, mono: mono);

/// The review card of greeter 1.0.0 → 1.0.1, as Rust builds it (`ui/review.rs`); with
/// [previous] null, the card of a first install.
UiReview updateProposal({
  int? createdMs,
  String version = '1.0.1',
  String? previous = '1.0.0',
  String? description =
      'Greets someone by name and saves the greeting to a file.',
  List<String> capabilities = const [
    '  greet: Write files at {args.path}',
    '+ greet: Connect to https://api.example.com',
    '− greet: Read files at {args.path}',
  ],
  String? diff,
  int diffUnreadable = 0,
  int? diffRows,
  List<({String name, String description, bool shownInFull})> skills = const [],
  List<String> skillNotes = const [],
  List<List<String>> providers = const [],
  String? conversationId,
  String? callId,
  String? reason,
  bool canRetry = false,
  bool blocked = false,
  bool applying = false,
  bool replaced = false,
  int attempt = 0,
  String cardDigest = 'digest_1',
  UiReviewSection? packages,
  String? progress,
  bool canStop = false,
}) {
  final cut = [
    for (final k in skills)
      if (!k.shownInFull) k,
  ];
  final rows = [
    if (diff != '')
      for (final (kind, text) in unifiedDiffLines(
        diff ??
            '--- a/index.ts\n+++ b/index.ts\n@@ -1,3 +1,3 @@\n'
                ' import { defineExtension } from "@earendil-works/pi-durable";\n'
                '-const GREETING = "Hello";\n'
                '+const GREETING = "Hi";\n'
                ' export const E = defineExtension({ name: "greeter" });',
      ))
        UiDiffLine(kind: kind, text: text, continued: false),
  ];
  return UiReview(
    progress: progress,
    canStop: canStop,
    createdMs: createdMs,
    attempt: attempt,
    id: 'prop_1',
    cardDigest: cardDigest,
    kind: 'extension',
    conversationId: conversationId,
    callId: callId,
    asks: 'PiDroid asks',
    title: previous == null
        ? 'Install greeter $version?'
        : 'Update greeter $previous → $version?',
    saysLabel: 'The extension says',
    says: description,
    sections: [
      UiReviewSection(
        key: 'capabilities',
        folded: const [],
        foldedAt: 0,
        title: 'Capabilities',
        lines: [
          if (capabilities.isEmpty) reviewLine('None'),
          for (final c in capabilities) reviewLine(c),
        ],
      ),
      ?packages,
      if (providers.isNotEmpty)
        UiReviewSection(
          key: 'providers',
          folded: const [],
          foldedAt: 0,
          title: 'Model providers',
          lines: [
            for (final (n, p) in providers.indexed) ...[
              if (n > 0) reviewLine(''),
              for (final (i, t) in p.indexed) reviewLine(t, strong: i == 0),
            ],
          ],
        ),
      UiReviewSection(
        key: 'files',
        folded: const [],
        foldedAt: 0,
        lines: [reviewLine('Files: 3')],
      ),
    ],
    preview: rows.take(collapsedDiffLines).toList(),
    diffRows: diffRows ?? rows.length,
    diffDigest: 'digest1',
    diffUnreadable: diffUnreadable,
    notes: [
      if (skills.isNotEmpty || skillNotes.isNotEmpty)
        UiReviewSection(
          key: 'skills',
          folded: const [],
          foldedAt: 0,
          title: 'Skills',
          lines: [
            for (final k in skills)
              reviewLine('${k.name}: ${k.description}', framed: true),
            if (skills.isNotEmpty)
              reviewLine(
                cut.isEmpty
                    ? 'Installing adds these skills. Their files are in the changes above.'
                    : 'Installing adds these skills.',
              ),
            if (cut.isNotEmpty) ...[
              reviewLine(
                'These can\'t be shown here; review them in Settings → Skills after installing:',
              ),
              for (final k in cut) reviewLine(k.name, framed: true),
            ],
            if (skillNotes.isNotEmpty) ...[
              reviewLine('Left out'),
              for (final n in skillNotes) reviewLine(n, framed: true),
            ],
          ],
        ),
      UiReviewSection(
        key: 'checks',
        folded: const [],
        foldedAt: 0,
        lines: [
          reviewLine('Tests: passed: 2 tests in 1.4 s'),
          reviewLine('Digest: 0123456789ab', mono: true),
        ],
      ),
    ],
    warning: reviewTrustWarning,
    acceptLabel: 'Install',
    reason: reason,
    canRetry: canRetry,
    blocked: blocked,
    applying: applying,
    replaced: replaced,
  );
}

/// The warning of an extension's card (`ui/review.rs`).
const reviewTrustWarning =
    'Install only code you trust. PiDroid refuses a call an extension changes after you approve '
    'it, but that does not stop an extension written to deceive PiDroid.';

/// pi-ai's models as the picker tests list them: Haiku takes `off`, Sonnet does not.
const haikuModel = UiModel(
  provider: 'anthropic',
  providerName: 'Anthropic',
  id: 'claude-haiku-5-5',
  name: 'Claude Haiku 5.5',
  contextWindow: 1000000,
  thinkingLevels: ['off', 'minimal', 'low', 'medium', 'high'],
  images: true,
);
const sonnetModel = UiModel(
  provider: 'anthropic',
  providerName: 'Anthropic',
  id: 'claude-sonnet-5-5',
  name: 'Claude Sonnet 5.5',
  contextWindow: 1000000,
  thinkingLevels: ['low', 'medium', 'high', 'xhigh'],
  images: true,
);

/// The shown conversation's agent as the feed pushes it.
UiChatAgent chatAgent({
  String modelId = 'claude-haiku-5-5',
  String modelName = 'Claude Haiku 5.5',
  String thinkingLevel = 'off',
  int? contextTokens = 12345,
  int? contextWindow = 1000000,
  String? folder,
  bool? images = true,
}) => UiChatAgent(
  provider: 'anthropic',
  providerName: 'Anthropic',
  modelId: modelId,
  modelName: modelName,
  thinkingLevel: thinkingLevel,
  contextTokens: contextTokens,
  contextWindow: contextWindow,
  images: images,
  folder: folder,
);

/// The review card of a change to PiDroid's own code, as Rust builds it: an earlier change it
/// leaves out, commit messages, a file line, and the checks.
UiReview sourceReview({
  int? createdMs,
  String id = 'src_1',
  int diffUnreadable = 0,
  int? diffRows,
  String? conversationId,
  String? callId,
  String cardDigest = 'digest_1',
  bool failedCheck = false,
}) => UiReview(
  createdMs: createdMs,
  id: id,
  cardDigest: cardDigest,
  kind: 'source',
  conversationId: conversationId,
  callId: callId,
  asks: 'PiDroid asks',
  title: 'Change PiDroid itself?',
  saysLabel: 'The assistant says',
  says: 'Greets the user by name in the first reply.',
  sections: [
    UiReviewSection(
      key: 'commit',
      folded: const [],
      foldedAt: 0,
      title: 'Commit 0a1b2c3d4e5f',
      lines: [reviewLine('\u2022 Greet the user by name', framed: true)],
    ),
    UiReviewSection(
      key: 'files',
      folded: const [],
      foldedAt: 0,
      title: 'Files: 1',
      lines: [
        reviewLine(
          'src/host.ts: edited from 0123456789ab (APK fedcba987654)',
          framed: true,
        ),
      ],
    ),
  ],
  preview: [
    for (final (kind, text) in unifiedDiffLines(
      '--- a/src/host.ts\n+++ b/src/host.ts\n@@ -1 +1 @@\n'
      '-const hello = 1;\n+const hello = 2; // \u202b',
    ))
      UiDiffLine(kind: kind, text: text, continued: false),
  ],
  diffRows: diffRows ?? 5,
  diffDigest: 'digest1',
  diffUnreadable: diffUnreadable,
  notes: [
    if (failedCheck)
      UiReviewSection(
        key: 'checks',
        folded: const [],
        foldedAt: 0,
        title: 'Checks',
        lines: [
          reviewLine('Build: passed'),
          reviewLine('boot: failed'),
          reviewLine('boot: the agent did not start', framed: true),
        ],
      )
    else
      UiReviewSection(
        key: 'checks',
        folded: const [],
        foldedAt: 0,
        summary: 'Checks: all 2 passed',
        lines: [reviewLine('Build: passed'), reviewLine('boot: passed')],
      ),
    UiReviewSection(
      key: 'applies',
      folded: const [],
      foldedAt: 0,
      lines: [reviewLine('Applies when the agent is idle')],
    ),
    UiReviewSection(
      key: 'left-out',
      folded: const [],
      foldedAt: 0,
      lines: [
        reviewLine(
          "This doesn't build on your installed change below.",
          strong: true,
        ),
        reviewLine('Louder <b>beeps</b>', framed: true),
      ],
    ),
  ],
  acceptLabel: 'Install',
  canRetry: false,
  blocked: false,
  applying: false,
  canStop: false,
  attempt: 0,
  replaced: false,
);

UiAsk approvalAsk(UiApproval a) => UiAsk(
  id: a.id,
  conversationId: a.conversationId,
  atMs: a.createdMs,
  approval: a,
);

UiAsk dialogAsk(String conversationId, UiCustomInput dialog, {int? atMs}) =>
    UiAsk(
      id: '${dialog.runId}:${dialog.n}',
      conversationId: conversationId,
      atMs: atMs,
      dialog: dialog,
    );

UiAsk reviewAsk(UiReview r) => UiAsk(
  id: r.id,
  conversationId: r.conversationId,
  atMs: r.createdMs,
  review: r,
);

/// Asks in Rust's order: approvals, dialogs, reviews.
List<UiAsk> asksOf({
  List<UiApproval> approvals = const [],
  List<UiAsk> dialogs = const [],
  List<UiReview> reviews = const [],
}) => [
  for (final a in approvals) approvalAsk(a),
  ...dialogs,
  for (final r in reviews) reviewAsk(r),
];

UiInbox inboxOf({
  List<UiApproval> approvals = const [],
  List<UiAsk> dialogs = const [],
  List<UiReview> reviews = const [],
  List<UiNotice> notices = const [],
  List<UiSkillProposal> skills = const [],
}) => UiInbox(
  asks: asksOf(approvals: approvals, dialogs: dialogs, reviews: reviews),
  notices: notices,
  skills: skills,
);

/// An `onText` for a card nothing is read from.
Future<UiEntryText> noText(String field, int offset) async =>
    const UiEntryText(text: '');
