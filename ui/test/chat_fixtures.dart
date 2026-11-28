import 'package:pidroid/src/rust/ui/api/types.dart';

/// Shared values for the conversation, overlay and Inbox tests.
UiItem userItem(String key, String text) =>
    UiItem(key: key, kind: UiItemKind.user, text: text, truncatedBytes: 0);

UiItem assistantItem(String key, String text, {String? error}) => UiItem(
  key: key,
  kind: UiItemKind.assistant,
  text: text,
  error: error,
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
}) => UiSlot(
  callId: callId,
  taskId: taskId,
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
  int? retryAtMs,
  String? failure,
}) => UiLive(
  busy: slots.isNotEmpty || streaming != null,
  streaming: streaming,
  retryAtMs: retryAtMs,
  failure: failure,
  slots: slots,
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
);
