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

/// The `/app` data a slot surface reads: `/app/conversation/*` for the shown conversation,
/// from [agent] (null when the runtime has not reported one yet) and [busy] (a run is going). Written by the app, never
/// by an extension.
Map<String, Object?> appData(UiChatAgent? agent, {required bool busy}) {
  String count(int? n) => n == null ? '–' : formatTokens(n);
  final tokens = agent?.contextTokens?.toInt();
  final window = agent?.contextWindow?.toInt();
  final folder = agent?.folder;
  final folderName = folder == null ? '' : folder.split('/').last;
  final level = agent?.thinkingLevel ?? '';
  final contextText = '${count(tokens)} / ${count(window)}';
  return {
    'conversation': {
      'provider': agent?.provider ?? '',
      'providerLabel': agent?.providerName ?? '',
      'model': agent?.modelId ?? '',
      'modelName': agent?.modelName ?? '',
      'modelLabel': agent?.modelName ?? 'Choose model',
      'thinkingLevel': agent?.thinkingLevel ?? '',
      'contextTokens': tokens,
      'contextWindow': window,
      'contextText': contextText,
      'folder': folder ?? '',
      'folderName': folderName,
      // Display-ready parts of the status line, so a surface needs no conditional: the folder
      // and its separator, and the thinking level and context use, each empty when there is
      // nothing to show (no folder, no agent yet).
      'folderPrefix': folderName.isEmpty ? '' : '$folderName · ',
      'statsSuffix': agent == null ? '' : ' · thinking $level · $contextText',
      'busy': busy,
    },
  };
}
