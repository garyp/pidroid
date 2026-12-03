import 'package:pidroid/src/rust/ui/api/types.dart';

/// Shared values for the conversation, overlay and Inbox tests.
UiItem userItem(String key, String text) => UiItem(
  key: key,
  kind: UiItemKind.user,
  text: text,
  redacted: false,
  truncatedBytes: 0,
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

UiItem assistantItem(String key, String text, {String? error}) => UiItem(
  key: key,
  kind: UiItemKind.assistant,
  text: text,
  error: error,
  redacted: false,
  truncatedBytes: 0,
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
  String conversationId = '1',
}) => UiConversation(
  rev: 1,
  items: items,
  hasEarlier: hasEarlier,
  canLoadEarlier: canLoadEarlier,
  conversationId: conversationId,
);

UiLive live({
  List<UiSlot> slots = const [],
  String? streaming,
  String? streamingThinking,
  int? retryAtMs,
  String? failure,
  UiChatAgent? agent,
}) => UiLive(
  busy: slots.isNotEmpty || streaming != null,
  streaming: streaming,
  streamingThinking: streamingThinking,
  retryAtMs: retryAtMs,
  failure: failure,
  slots: slots,
  agent: agent,
);

UiApproval fsApproval({
  String id = 'apr_1',
  String taskId = 'task_1',
  bool onceAllowed = true,
}) => UiApproval(
  id: id,
  taskId: taskId,
  tool: 'write',
  capability: 'fs:/files:write',
  fields: const [
    UiField(name: 'path', value: '/files/notes.md'),
    UiField(name: 'op', value: 'write'),
    UiField(name: 'mount', value: '/files'),
  ],
  description: 'Write to /files/notes.md in your files.',
  agentSays: 'I am saving the meeting notes you dictated.',
  createdMs: 1764200000000,
  onceAllowed: onceAllowed,
  siteAllowed: false,
  localNetwork: false,
);

/// A look-alike origin with a 2,000-character URL (Review Focus 2).
const evilOrigin = 'https://api.anthropic.com.evil.example';
final longUrl = '$evilOrigin/${'a' * (2000 - evilOrigin.length - 1)}';

UiApproval netApproval() => UiApproval(
  id: 'apr_net',
  taskId: 'task_net',
  tool: 'fetch',
  capability: 'net:$evilOrigin',
  fields: [
    const UiField(name: 'origin', value: evilOrigin),
    const UiField(name: 'method', value: 'GET'),
    UiField(name: 'url', value: longUrl),
  ],
  description: 'Connect to $evilOrigin.',
  createdMs: 1764200000000,
  onceAllowed: true,
  siteAllowed: true,
  localNetwork: false,
);

/// A redirect hop to a device on the local network, as Rust builds its card.
UiApproval localApproval() => const UiApproval(
  id: 'apr_local',
  taskId: 'task_local',
  tool: 'web_fetch',
  capability: 'net:http://192.168.1.10',
  fields: [
    UiField(name: 'origin', value: 'http://192.168.1.10'),
    UiField(name: 'method', value: 'GET'),
    UiField(name: 'url', value: 'http://192.168.1.10/admin'),
  ],
  description:
      'This redirect goes to a device on your local network (192.168.1.10). '
      'Fetch GET http://192.168.1.10/admin.',
  createdMs: 1764200000000,
  onceAllowed: true,
  siteAllowed: false,
  localNetwork: true,
);

/// A same-origin redirect hop inside a pinned device, as Rust builds its card: not
/// `localNetwork` (it keeps the page and site options), but its description names the device.
UiApproval pinnedSameOriginApproval() => const UiApproval(
  id: 'apr_pinned',
  taskId: 'task_pinned',
  tool: 'web_fetch',
  capability: 'net:http://192.168.1.10',
  fields: [
    UiField(name: 'origin', value: 'http://192.168.1.10'),
    UiField(name: 'method', value: 'GET'),
    UiField(name: 'url', value: 'http://192.168.1.10/next'),
  ],
  description:
      'This redirect goes to a device on your local network (192.168.1.10). '
      'Fetch GET http://192.168.1.10/next.',
  createdMs: 1764200000000,
  onceAllowed: true,
  siteAllowed: true,
  localNetwork: false,
);

/// An update card of greeter 1.0.0 → 1.0.1, as Rust builds it.
UiExtensionProposal updateProposal({
  String? description =
      'Greets someone by name and saves the greeting to a file.',
  String? diff,
}) => UiExtensionProposal(
  id: 'prop_1',
  name: 'greeter',
  version: '1.0.1',
  previous: '1.0.0',
  description: description,
  digest12: '0123456789ab',
  capabilities: const [
    UiCapabilityChange(
      tool: 'greet',
      request: 'Write files at {args.path}',
      change: 'same',
    ),
    UiCapabilityChange(
      tool: 'greet',
      request: 'Connect to https://api.example.com',
      change: 'added',
    ),
    UiCapabilityChange(
      tool: 'greet',
      request: 'Read files at {args.path}',
      change: 'removed',
    ),
  ],
  files: const [
    UiExtensionFile(path: 'index.ts', bytes: 420),
    UiExtensionFile(path: 'package.json', bytes: 380),
    UiExtensionFile(path: 'test.ts', bytes: 40),
  ],
  diff:
      diff ??
      '--- a/index.ts\n+++ b/index.ts\n@@ -1,3 +1,3 @@\n'
          ' import { defineExtension } from "@earendil-works/pi-durable";\n'
          '-const GREETING = "Hello";\n'
          '+const GREETING = "Hi";\n'
          ' export const E = defineExtension({ name: "greeter" });',
  diffTruncated: 0,
  tests: 'passed: 2 tests in 1.4 s',
);

/// pi-ai's models as the picker tests list them: Haiku takes `off`, Sonnet does not.
const haikuModel = UiModel(
  id: 'claude-haiku-5-5',
  name: 'Claude Haiku 5.5',
  contextWindow: 1000000,
  thinkingLevels: ['off', 'minimal', 'low', 'medium', 'high'],
);
const sonnetModel = UiModel(
  id: 'claude-sonnet-5-5',
  name: 'Claude Sonnet 5.5',
  contextWindow: 1000000,
  thinkingLevels: ['low', 'medium', 'high', 'xhigh'],
);

/// The shown conversation's agent as the feed pushes it.
UiChatAgent chatAgent({
  String modelId = 'claude-haiku-5-5',
  String modelName = 'Claude Haiku 5.5',
  String thinkingLevel = 'off',
  int? contextTokens = 12345,
  int? contextWindow = 1000000,
}) => UiChatAgent(
  modelId: modelId,
  modelName: modelName,
  thinkingLevel: thinkingLevel,
  contextTokens: contextTokens,
  contextWindow: contextWindow,
);
