import 'package:a2ui_core/a2ui_core.dart';
import 'package:a2ui_flutter/a2ui_flutter.dart';
import 'package:json_schema_builder/json_schema_builder.dart';

import 'catalog.dart';
import 'charts/charts_catalog.dart';
import 'conversation/model_picker.dart' show formatTokens;
import 'gateway/gateway.dart';
import 'src/rust/ui/api/types.dart';

/// The id of the app catalog: the `catalogId` a slot surface names by default.
const pidroidAppCatalogId = 'pidroid-app';

/// The catalog of slot surfaces: everything the chat's catalog has ([pidroidCatalog] and the
/// charts catalog) under the id [pidroidAppCatalogId], plus the functions only the app can
/// run. Chat surfaces never get it.
///
/// - `openModelPicker`: calls [openModelPicker] (the shell's model picker). It needs a user
///   activation, so only a tap runs it, not a dynamic value.
CatalogImplementation pidroidAppCatalog({
  required OpenUrlCallback openUrl,
  required Gateway gateway,
  required String locale,
  required void Function() openModelPicker,
}) {
  final chat = pidroidCatalog(
    openUrl: openUrl,
    gateway: gateway,
    locale: locale,
  );
  final charts = chartsCatalog();
  return CatalogImplementation(
    id: pidroidAppCatalogId,
    components: [...chat.components.values, ...charts.components.values],
    functions: [
      ...chat.functions.values,
      ...charts.functions.values,
      _OpenModelPicker(openModelPicker),
    ],
    schemaId: chat.schemaId,
    title: 'PiDroid app catalog',
    description: 'The chat catalog and the charts catalog, with functions that act on the app.',
    protocolVersion: chat.protocolVersion,
    definitions: {...chat.definitions, ...charts.definitions},
  );
}

class _OpenModelPicker extends FunctionImplementation {
  _OpenModelPicker(this._open)
    : super(
        name: 'openModelPicker',
        description:
            "Opens the app's model picker for this conversation: the model, "
            'thinking level and folder.',
        returnType: A2uiReturnType.void_,
        requiresUserActivation: true,
        argumentSchema: Schema.fromMap(const <String, Object?>{
          'type': 'object',
          'properties': <String, Object?>{},
          'unevaluatedProperties': false,
        }),
      );

  final void Function() _open;

  @override
  Object? execute(
    Map<String, dynamic> args,
    DataContext context, [
    CancellationSignal? cancellationSignal,
  ]) {
    _open();
    return null;
  }
}

/// Whether [folder] is the one conversation [conversationId] started in, which the runtime
/// names `/workspace/conversations/<date>-<conversation id>`
/// (`runtime-js/src/conversation-folder.ts`).
bool _isOwnFolder(String folder, String conversationId) =>
    RegExp(r'^/workspace/conversations/\d{4}-\d{2}-\d{2}-(\d+)$')
        .firstMatch(folder)
        ?.group(1) ==
    conversationId;

/// The `/app` data a slot surface reads: `/app/conversation/*` for the shown conversation,
/// from [agent] (null when there is none: with [loaded] false the runtime has not reported
/// yet, else the conversation has no model) and [busy] (a run is going). Written by the app,
/// never by an extension. The folder is named only when it is neither `/workspace` nor
/// [conversationId]'s own ([_isOwnFolder]).
Map<String, Object?> appData(
  UiChatAgent? agent, {
  required String conversationId,
  required bool busy,
  required bool loaded,
}) {
  String count(int? n) => n == null ? '–' : formatTokens(n);
  final tokens = agent?.contextTokens?.toInt();
  final window = agent?.contextWindow?.toInt();
  final folder = agent?.folder;
  final folderName = folder == null || _isOwnFolder(folder, conversationId)
      ? ''
      : folder.split('/').last;
  final level = agent?.thinkingLevel ?? '';
  // "off" alone would read as if the model were off.
  final levelLabel = level == 'off' ? 'thinking off' : level;
  final modelLabel =
      agent?.modelName ?? (loaded ? 'Choose model' : 'Loading model…');
  // The context in use: a percentage of the window, or the tokens alone while the window is
  // unknown; nothing while the tokens are unknown.
  final String used;
  if (tokens == null) {
    used = '';
  } else if (window == null || window <= 0) {
    used = formatTokens(tokens);
  } else {
    final percent = (tokens * 100 / window).round();
    used = percent == 0 && tokens > 0 ? '<1%' : '$percent%';
  }
  final spoken = [
    if (agent != null && agent.providerName.isNotEmpty) agent.providerName,
    if (folderName.isNotEmpty) 'folder $folderName',
    modelLabel,
    if (agent != null) 'thinking $level',
    if (tokens != null)
      window == null
          ? '${formatTokens(tokens)} context tokens used'
          : '${formatTokens(tokens)} of ${formatTokens(window)} context tokens used',
  ].join(', ');
  return {
    'conversation': {
      'provider': agent?.provider ?? '',
      'providerLabel': agent?.providerName ?? '',
      'model': agent?.modelId ?? '',
      'modelName': agent?.modelName ?? '',
      'modelLabel': modelLabel,
      'thinkingLevel': level,
      'contextTokens': tokens,
      'contextWindow': window,
      'contextText': '${count(tokens)} / ${count(window)}',
      'folder': folder ?? '',
      'folderName': folderName,
      // Display-ready parts of the status line, so a surface needs no conditional: the folder
      // and its separator, and the thinking level and context use, each empty when there is
      // nothing to show (no folder, no agent).
      'folderPrefix': folderName.isEmpty ? '' : '$folderName · ',
      'statsSuffix': agent == null
          ? ''
          : ' · $levelLabel${used.isEmpty ? '' : ' · $used'}',
      // The status line in words, for a screen reader.
      'statusSpoken': spoken,
      'busy': busy,
    },
  };
}
