import 'dart:async';

// ignore: deprecated_member_use
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:pidroid/agent_frame.dart';
import 'package:pidroid/settings/custom_provider_page.dart';
import 'package:pidroid/settings/fetch_models_sheet.dart';
import 'package:pidroid/src/rust/ui/api.dart';
import 'package:pidroid/src/rust/ui/api/types.dart';

import 'fake_gateway.dart';
import 'settings_test.dart' show pumpPage;

const _llava = UiCustomModel(
  id: 'library/llava@q4',
  name: 'LLaVA',
  contextWindow: 32768,
  images: true,
);
const _qwen = UiCustomModel(
  id: 'qwen2.5-coder:7b',
  name: null,
  contextWindow: null,
  images: false,
);

UiProvider _ollama({bool takesKey = false, bool hasKey = false}) =>
    fakeProvider(
      'custom-ollama',
      'ollama',
      'custom',
      takesKey: takesKey,
      hasKey: hasKey,
      baseUrl: 'http://192.168.1.20:11434/v1',
      localNetwork: true,
      models: const [_qwen, _llava],
    );

Finder _field(String label) => find.widgetWithText(TextField, label);
Finder _switch(String title) => find.widgetWithText(SwitchListTile, title);

String _text(WidgetTester tester, String label) =>
    tester.widget<TextField>(_field(label)).controller!.text;

bool _on(WidgetTester tester, String title) =>
    tester.widget<SwitchListTile>(_switch(title)).value;

Future<void> _tapText(WidgetTester tester, String text) async {
  await tester.ensureVisible(find.text(text).last);
  await tester.tap(find.text(text).last);
  await tester.pumpAndSettle();
}

Future<void> _save(WidgetTester tester) async {
  final save = find.widgetWithText(FilledButton, 'Save');
  await tester.ensureVisible(save);
  await tester.tap(save);
  await tester.pumpAndSettle();
}

/// The page pushed over a host page, so a pop can be seen.
Future<void> _pushPage(WidgetTester tester, Widget page) async {
  await pumpPage(
    tester,
    Builder(
      builder: (context) => Scaffold(
        body: TextButton(
          onPressed: () =>
              Navigator.of(context)
                  .push(MaterialPageRoute<void>(builder: (_) => page)),
          child: const Text('host'),
        ),
      ),
    ),
  );
  await tester.tap(find.text('host'));
  await tester.pumpAndSettle();
}

/// The page's row for model [text] (its frame and its delete button).
Finder _modelRow(String text) =>
    find.ancestor(of: find.text(text), matching: find.byType(Row)).first;

Future<void> _deleteModel(WidgetTester tester, String text) async {
  await tester.tap(
    find.descendant(of: _modelRow(text), matching: find.byType(IconButton)),
  );
  await tester.pumpAndSettle();
}

Future<void> _addModel(WidgetTester tester, String id) async {
  await _tapText(tester, 'Add model');
  await tester.enterText(_field('Model id'), id);
  await tester.pump();
  await tester.tap(find.widgetWithText(FilledButton, 'Add'));
  await tester.pumpAndSettle();
}

int _count(FakeGateway g, String prefix) =>
    g.calls.where((c) => c.startsWith(prefix)).length;

void main() {
  testWidgets('add_and_save', (tester) async {
    final gateway = FakeGateway();
    await pumpPage(tester, CustomProviderPage(gateway: gateway));
    expect(find.text('Add custom provider'), findsOneWidget);
    expect(
      find.text('Letters, digits, - and _. Cannot be changed later.'),
      findsOneWidget,
    );
    expect(
      find.text(
        'An OpenAI-compatible API, up to the part before /chat/completions. '
        'Example: http://192.168.1.20:11434/v1',
      ),
      findsOneWidget,
    );
    expect(
      find.text('Lets PiDroid reach this URL on a private or local address.'),
      findsOneWidget,
    );
    expect(
      find.text(
        'No models yet. Add a model id or fetch the list from the server.',
      ),
      findsOneWidget,
    );
    expect(find.text('Models'), findsOneWidget);
    expect(find.text('Delete provider'), findsNothing);
    expect(_on(tester, 'Takes a key'), isFalse);

    await tester.enterText(_field('Name'), 'ollama');
    await tester.enterText(_field('Base URL'), 'http://192.168.1.20:11434/v1');
    await tester.tap(_switch('On my local network'));
    await tester.pumpAndSettle();
    await _save(tester);

    final input = gateway.lastCustomInput!;
    expect(input.original, isNull);
    expect(input.name, 'ollama');
    expect(input.baseUrl, 'http://192.168.1.20:11434/v1');
    expect(input.takesKey, isFalse);
    expect(input.localNetwork, isTrue);
    expect(input.models, isEmpty);
    expect(gateway.lastCustomKey, isNull);
    expect(find.text('Provider saved.'), findsOneWidget);
    // Saved: the title is the name, which is now read-only.
    expect(find.text('Add custom provider'), findsNothing);
    expect(find.widgetWithText(AppBar, 'ollama'), findsOneWidget);
    expect(tester.widget<TextField>(_field('Name')).readOnly, isTrue);
  });

  testWidgets('edit_sends_original', (tester) async {
    final gateway = FakeGateway()..providerRows = [_ollama()];
    await pumpPage(
      tester,
      CustomProviderPage(gateway: gateway, provider: _ollama()),
    );
    expect(find.widgetWithText(AppBar, 'ollama'), findsOneWidget);
    expect(_text(tester, 'Name'), 'ollama');
    expect(tester.widget<TextField>(_field('Name')).readOnly, isTrue);
    expect(_text(tester, 'Base URL'), 'http://192.168.1.20:11434/v1');
    expect(_on(tester, 'On my local network'), isTrue);
    await tester.enterText(_field('Base URL'), 'http://192.168.1.21:11434/v1');
    await _save(tester);
    final input = gateway.lastCustomInput!;
    expect(input.original, 'ollama');
    expect(input.name, 'ollama');
    expect(input.baseUrl, 'http://192.168.1.21:11434/v1');
    expect(input.models.map((m) => m.id), [_qwen.id, _llava.id]);
    expect(find.text('Provider saved.'), findsOneWidget);
  });

  testWidgets('save_error_keeps_form', (tester) async {
    final gateway = FakeGateway()
      ..failOnce['saveCustomProvider'] = const UiError(
        code: 'invalid',
        message: 'A plain http URL needs On my local network',
      );
    await pumpPage(tester, CustomProviderPage(gateway: gateway));
    await tester.enterText(_field('Name'), 'lan');
    await tester.enterText(_field('Base URL'), 'http://10.0.0.2:8080/v1');
    await tester.tap(_switch('Takes a key'));
    await tester.pumpAndSettle();
    await tester.enterText(_field('API key'), 'test-key');
    await _save(tester);

    // Still the add page, every field as typed, Rust's text under the form.
    expect(find.text('Add custom provider'), findsOneWidget);
    expect(find.text('Provider saved.'), findsNothing);
    expect(_text(tester, 'Name'), 'lan');
    expect(tester.widget<TextField>(_field('Name')).readOnly, isFalse);
    expect(_text(tester, 'Base URL'), 'http://10.0.0.2:8080/v1');
    expect(_on(tester, 'Takes a key'), isTrue);
    expect(_text(tester, 'API key'), 'test-key');
    final error = find.text('A plain http URL needs On my local network');
    expect(error, findsOneWidget);
    expect(
      tester.getTopLeft(error).dy,
      greaterThan(tester.getTopLeft(_switch('On my local network')).dy),
    );

    await tester.tap(_switch('On my local network'));
    await tester.pumpAndSettle();
    await _save(tester);
    final input = gateway.lastCustomInput!;
    expect(input.original, isNull);
    expect(input.name, 'lan');
    expect(input.baseUrl, 'http://10.0.0.2:8080/v1');
    expect(input.localNetwork, isTrue);
    expect(input.takesKey, isTrue);
    expect(gateway.lastCustomKey, 'test-key');
    expect(find.text('Provider saved.'), findsOneWidget);
    expect(
      find.text('A plain http URL needs On my local network'),
      findsNothing,
    );
  });

  testWidgets('key_field_only_with_takes_key', (tester) async {
    final gateway = FakeGateway();
    await pumpPage(tester, CustomProviderPage(gateway: gateway));
    expect(_field('API key'), findsNothing);
    await tester.tap(_switch('Takes a key'));
    await tester.pumpAndSettle();
    expect(_field('API key'), findsOneWidget);
    expect(tester.widget<TextField>(_field('API key')).obscureText, isTrue);
    expect(
      find.text(
        'Sent only to this provider, as Authorization: Bearer. '
        'Leave empty to keep the saved key.',
      ),
      findsOneWidget,
    );
    await tester.enterText(_field('API key'), 'test-key');
    await tester.enterText(_field('Name'), 'hosted');
    await tester.enterText(_field('Base URL'), 'https://llm.example.test/v1');
    await _save(tester);
    expect(gateway.lastCustomInput!.takesKey, isTrue);
    expect(gateway.lastCustomKey, 'test-key');
    // Cleared once saved.
    expect(_text(tester, 'API key'), isEmpty);
    await tester.tap(_switch('Takes a key'));
    await tester.pumpAndSettle();
    expect(_field('API key'), findsNothing);
  });

  testWidgets('empty_key_field_sends_null', (tester) async {
    final gateway = FakeGateway()
      ..providerRows = [_ollama(takesKey: true, hasKey: true)];
    await pumpPage(
      tester,
      CustomProviderPage(
        gateway: gateway,
        provider: _ollama(takesKey: true, hasKey: true),
      ),
    );
    expect(_on(tester, 'Takes a key'), isTrue);
    expect(_text(tester, 'API key'), isEmpty);
    await _save(tester);
    expect(gateway.lastCustomInput!.takesKey, isTrue);
    expect(gateway.lastCustomKey, isNull);
    expect(find.text('Provider saved.'), findsOneWidget);
  });

  testWidgets('takes_key_off_dialog', (tester) async {
    final gateway = FakeGateway()
      ..providerRows = [_ollama(takesKey: true, hasKey: true)];
    await pumpPage(
      tester,
      CustomProviderPage(
        gateway: gateway,
        provider: _ollama(takesKey: true, hasKey: true),
      ),
    );
    await tester.tap(_switch('Takes a key'));
    await tester.pumpAndSettle();
    await _save(tester);
    const ask = 'Stop sending a key to ollama? The saved key is deleted.';
    expect(find.text(ask), findsOneWidget);
    expect(find.text('Delete key'), findsOneWidget);
    await _tapText(tester, 'Cancel');
    expect(find.text(ask), findsNothing);
    expect(_on(tester, 'Takes a key'), isTrue);
    expect(_count(gateway, 'saveCustomProvider'), 0);

    await tester.tap(_switch('Takes a key'));
    await tester.pumpAndSettle();
    await _save(tester);
    await _tapText(tester, 'Delete key');
    expect(_count(gateway, 'saveCustomProvider'), 1);
    expect(gateway.lastCustomInput!.takesKey, isFalse);
    expect(gateway.lastCustomKey, isNull);
    expect(find.text('Provider saved.'), findsOneWidget);
    // Saved without a key now: a second Save asks nothing.
    await _save(tester);
    expect(find.text(ask), findsNothing);
    expect(_count(gateway, 'saveCustomProvider'), 2);
  });

  testWidgets('key_write_failed_shows_text', (tester) async {
    const failed =
        'Provider saved, but the key could not be stored: disk full. '
        'Enter it again.';
    final gateway = FakeGateway()
      ..keyWriteFails = const UiError(code: 'failed', message: failed);
    await pumpPage(tester, CustomProviderPage(gateway: gateway));
    await tester.enterText(_field('Name'), 'hosted');
    await tester.enterText(_field('Base URL'), 'https://llm.example.test/v1');
    await tester.tap(_switch('Takes a key'));
    await tester.pumpAndSettle();
    await tester.enterText(_field('API key'), 'test-key');
    await _save(tester);
    expect(find.text(failed), findsOneWidget);
    expect(find.text('Provider saved.'), findsNothing);
    // The provider is saved in Rust: the page now edits it.
    expect(find.widgetWithText(AppBar, 'hosted'), findsOneWidget);
    expect(find.text('Fetch models'), findsOneWidget);
    gateway.keyWriteFails = null;
    await tester.enterText(_field('API key'), 'test-key');
    await _save(tester);
    expect(gateway.lastCustomInput!.original, 'hosted');
    expect(gateway.lastCustomKey, 'test-key');
  });

  testWidgets('fetch_hidden_before_save', (tester) async {
    final gateway = FakeGateway();
    await pumpPage(tester, CustomProviderPage(gateway: gateway));
    expect(find.text('Fetch models'), findsNothing);
    expect(find.text('Add model'), findsOneWidget);
    await tester.enterText(_field('Name'), 'ollama');
    await tester.enterText(_field('Base URL'), 'https://llm.example.test/v1');
    await _save(tester);
    expect(find.text('Fetch models'), findsOneWidget);
    expect(find.text('Delete provider'), findsOneWidget);
  });

  testWidgets('model_form_adds_row', (tester) async {
    final gateway = FakeGateway();
    await pumpPage(tester, CustomProviderPage(gateway: gateway));
    await tester.enterText(_field('Name'), 'ollama');
    await tester.enterText(_field('Base URL'), 'https://llm.example.test/v1');
    await _tapText(tester, 'Add model');
    expect(_field('Model id'), findsOneWidget);
    expect(_field('Display name (optional)'), findsOneWidget);
    expect(_field('Context window (optional)'), findsOneWidget);
    expect(_switch('Accepts images'), findsOneWidget);
    final add = find.widgetWithText(FilledButton, 'Add');
    // No id yet: nothing to add.
    expect(tester.widget<FilledButton>(add).onPressed, isNull);
    await tester.enterText(_field('Model id'), 'library/llava@q4');
    await tester.enterText(_field('Display name (optional)'), 'LLaVA');
    await tester.enterText(_field('Context window (optional)'), '32768');
    await tester.tap(_switch('Accepts images'));
    await tester.pumpAndSettle();
    await tester.tap(add);
    await tester.pumpAndSettle();
    expect(find.text('LLaVA'), findsOneWidget);
    expect(find.text('library/llava@q4 · images · 32K'), findsOneWidget);
    expect(
      find.text(
        'No models yet. Add a model id or fetch the list from the server.',
      ),
      findsNothing,
    );
    // An id alone.
    await _tapText(tester, 'Add model');
    await tester.enterText(_field('Model id'), 'qwen2.5-coder:7b');
    await tester.pump();
    await tester.tap(find.widgetWithText(FilledButton, 'Add'));
    await tester.pumpAndSettle();
    expect(find.text('qwen2.5-coder:7b'), findsOneWidget);

    await _save(tester);
    final models = gateway.lastCustomInput!.models;
    expect(models, hasLength(2));
    expect(models[0].id, 'library/llava@q4');
    expect(models[0].name, 'LLaVA');
    expect(models[0].contextWindow, 32768);
    expect(models[0].images, isTrue);
    expect(models[1].id, 'qwen2.5-coder:7b');
    expect(models[1].name, isNull);
    expect(models[1].contextWindow, isNull);
    expect(models[1].images, isFalse);
  });

  testWidgets('model_row_delete', (tester) async {
    final gateway = FakeGateway()..providerRows = [_ollama()];
    await pumpPage(
      tester,
      CustomProviderPage(gateway: gateway, provider: _ollama()),
    );
    final row = _modelRow(_qwen.id);
    await tester.tap(
      find.descendant(of: row, matching: find.byType(IconButton)),
    );
    await tester.pumpAndSettle();
    expect(find.text(_qwen.id), findsNothing);
    await _save(tester);
    expect(gateway.lastCustomInput!.models.map((m) => m.id), [_llava.id]);
  });

  testWidgets('model_rows_framed', (tester) async {
    final gateway = FakeGateway()..providerRows = [_ollama()];
    await pumpPage(
      tester,
      CustomProviderPage(gateway: gateway, provider: _ollama()),
    );
    for (final text in [
      'qwen2.5-coder:7b',
      'LLaVA',
      'library/llava@q4 · images · 32K',
    ]) {
      expect(
        find.ancestor(
          of: find.text(text),
          matching: find.byType(AgentContentFrame),
        ),
        findsOneWidget,
        reason: text,
      );
    }
  });

  testWidgets('delete_dialog_and_pop', (tester) async {
    final gateway = FakeGateway()..providerRows = [_ollama()];
    await _pushPage(
      tester,
      CustomProviderPage(gateway: gateway, provider: _ollama()),
    );
    await _tapText(tester, 'Delete provider');
    const ask =
        'Delete ollama? Its key and models are removed. Conversations that '
        'use it will ask you to choose another model.';
    expect(find.text(ask), findsOneWidget);
    await _tapText(tester, 'Cancel');
    expect(_count(gateway, 'deleteCustomProvider'), 0);
    expect(find.byType(CustomProviderPage), findsOneWidget);

    await _tapText(tester, 'Delete provider');
    await tester.tap(find.widgetWithText(FilledButton, 'Delete'));
    await tester.pumpAndSettle();
    expect(gateway.calls, contains('deleteCustomProvider(ollama)'));
    expect(find.text('Provider deleted.'), findsOneWidget);
    expect(find.byType(CustomProviderPage), findsNothing);
    expect(gateway.providerRows.where((p) => p.kind == 'custom'), isEmpty);
  });

  testWidgets('fetch_sheet_counts_and_ticks', (tester) async {
    final gateway = FakeGateway()
      ..providerRows = [_ollama()]
      ..nextFetched = const UiFetchedModels(
        ids: ['alpha-1', 'beta-2', 'gamma-3'],
        unsupported: 3,
        truncated: true,
      );
    await pumpPage(
      tester,
      CustomProviderPage(gateway: gateway, provider: _ollama()),
    );
    await _tapText(tester, 'Fetch models');
    expect(gateway.calls, contains('fetchProviderModels(ollama)'));
    expect(find.text('Models on ollama'), findsOneWidget);
    expect(find.text('From the server. Tick the ones to add.'), findsOneWidget);
    expect(find.text('3 more not shown: id not supported'), findsOneWidget);
    expect(find.text('Showing the first 200'), findsOneWidget);
    final boxes = find.byType(Checkbox);
    expect(boxes, findsNWidgets(3));
    for (final box in tester.widgetList<Checkbox>(boxes)) {
      expect(box.value, isFalse);
    }
    final none = find.widgetWithText(FilledButton, 'Add');
    expect(tester.widget<FilledButton>(none).onPressed, isNull);

    await tester.tap(find.text('alpha-1'));
    await tester.pump();
    await tester.tap(find.text('gamma-3'));
    await tester.pump();
    final add = find.widgetWithText(FilledButton, 'Add 2');
    expect(tester.widget<FilledButton>(add).onPressed, isNotNull);
    await tester.tap(add);
    await tester.pumpAndSettle();
    expect(
      gateway.calls,
      contains('addProviderModels(ollama, alpha-1,gamma-3)'),
    );
    expect(find.text('Added 2 models.'), findsOneWidget);
    expect(find.text('Models on ollama'), findsNothing);
    // The page shows the models Rust now has.
    expect(find.text('alpha-1'), findsOneWidget);
    expect(find.text('gamma-3'), findsOneWidget);
    expect(find.text('beta-2'), findsNothing);
  });

  testWidgets('fetch_sheet_cancel', (tester) async {
    final gateway = FakeGateway()
      ..providerRows = [_ollama()]
      ..nextFetched = const UiFetchedModels(
        ids: ['alpha-1'],
        unsupported: 0,
        truncated: false,
      );
    await pumpPage(
      tester,
      CustomProviderPage(gateway: gateway, provider: _ollama()),
    );
    await _tapText(tester, 'Fetch models');
    expect(find.text('3 more not shown: id not supported'), findsNothing);
    expect(find.textContaining('more not shown'), findsNothing);
    expect(find.text('Showing the first 200'), findsNothing);
    await tester.tap(find.text('alpha-1'));
    await tester.pump();
    await _tapText(tester, 'Cancel');
    expect(find.text('Models on ollama'), findsNothing);
    expect(_count(gateway, 'addProviderModels'), 0);
  });

  testWidgets('fetch_sheet_nothing_new', (tester) async {
    final gateway = FakeGateway()..providerRows = [_ollama()];
    await pumpPage(
      tester,
      CustomProviderPage(gateway: gateway, provider: _ollama()),
    );
    await _tapText(tester, 'Fetch models');
    expect(
      find.text("The server lists no models you don't already have."),
      findsOneWidget,
    );
    expect(find.byType(Checkbox), findsNothing);
    expect(
      find.descendant(
        of: find.byType(FetchModelsSheet),
        matching: find.textContaining(RegExp(r'^Add')),
      ),
      findsNothing,
    );
    expect(find.text('Cancel'), findsOneWidget);
  });

  testWidgets('fetch_sheet_failed_shows_rust_text', (tester) async {
    const reason = 'Could not fetch models: HTTP 503';
    final gateway = FakeGateway()
      ..providerRows = [_ollama()]
      ..failOn['fetchProviderModels'] = const UiError(
        code: 'failed',
        message: reason,
      );
    await pumpPage(
      tester,
      CustomProviderPage(gateway: gateway, provider: _ollama()),
    );
    await _tapText(tester, 'Fetch models');
    expect(find.text('Models on ollama'), findsOneWidget);
    expect(find.text(reason), findsOneWidget);
    expect(find.byType(Checkbox), findsNothing);
    expect(
      find.text("The server lists no models you don't already have."),
      findsNothing,
    );
  });

  testWidgets('fetch_sheet_not_running_shows_rust_text', (tester) async {
    final gateway = FakeGateway()
      ..failOn['fetchProviderModels'] = const UiError(
        code: 'not_running',
        message: 'Rust words this',
      );
    await pumpPage(
      tester,
      Builder(
        builder: (context) => Scaffold(
          body: TextButton(
            onPressed: () => showFetchModelsSheet(context, gateway, 'ollama'),
            child: const Text('open'),
          ),
        ),
      ),
    );
    await _tapText(tester, 'open');
    expect(find.text('Rust words this'), findsOneWidget);
  });

  testWidgets('fetch_ids_framed', (tester) async {
    final gateway = FakeGateway()
      ..providerRows = [_ollama()]
      ..nextFetched = const UiFetchedModels(
        ids: ['alpha-1', 'beta-2'],
        unsupported: 0,
        truncated: false,
      );
    int? added = -1;
    await pumpPage(
      tester,
      Builder(
        builder: (context) => Scaffold(
          body: TextButton(
            onPressed: () async =>
                added = await showFetchModelsSheet(context, gateway, 'ollama'),
            child: const Text('open'),
          ),
        ),
      ),
    );
    await _tapText(tester, 'open');
    // Every id sits in one frame; the sheet's own texts do not.
    final frame = find.byType(AgentContentFrame);
    expect(frame, findsOneWidget);
    for (final id in ['alpha-1', 'beta-2']) {
      expect(
        find.descendant(of: frame, matching: find.text(id)),
        findsOneWidget,
      );
    }
    expect(
      find.descendant(of: frame, matching: find.text('Models on ollama')),
      findsNothing,
    );
    await _tapText(tester, 'Cancel');
    expect(added, isNull);
  });
  test('format_context_window', () {
    expect(formatContextWindow(32768), '32K');
    expect(formatContextWindow(128000), '128K');
    expect(formatContextWindow(131072), '128K');
    expect(formatContextWindow(1000000), '1M');
    expect(formatContextWindow(1048576), '1M');
    expect(formatContextWindow(1536000), '1.5M');
    expect(formatContextWindow(10000000), '10M');
    expect(formatContextWindow(1024), '1K');
  });

  testWidgets('failed_save_nothing_saved_keeps_edit', (tester) async {
    // `failed` is also Rust's catch-all (a providers.json write error): nothing saved.
    const failed = 'Could not write providers.json: disk full';
    final gateway = FakeGateway()
      ..providerRows = [_ollama()]
      ..failOnce['saveCustomProvider'] = const UiError(
        code: 'failed',
        message: failed,
      );
    await pumpPage(
      tester,
      CustomProviderPage(gateway: gateway, provider: _ollama()),
    );
    await tester.enterText(_field('Base URL'), 'https://llm.example.test/v1');
    await tester.tap(_switch('On my local network'));
    await tester.tap(_switch('Takes a key'));
    await tester.pumpAndSettle();
    await tester.enterText(_field('API key'), 'test-key');
    await _deleteModel(tester, _qwen.id);
    await _addModel(tester, 'new-model');
    await _save(tester);

    expect(find.text(failed), findsOneWidget);
    expect(find.text('Provider saved.'), findsNothing);
    expect(_text(tester, 'Base URL'), 'https://llm.example.test/v1');
    expect(_on(tester, 'On my local network'), isFalse);
    expect(_on(tester, 'Takes a key'), isTrue);
    expect(_text(tester, 'API key'), 'test-key');
    expect(find.text(_qwen.id), findsNothing);
    expect(find.text('LLaVA'), findsOneWidget);
    expect(find.text('new-model'), findsOneWidget);

    // A second Save sends the same edit.
    await _save(tester);
    final input = gateway.lastCustomInput!;
    expect(input.original, 'ollama');
    expect(input.baseUrl, 'https://llm.example.test/v1');
    expect(input.localNetwork, isFalse);
    expect(input.takesKey, isTrue);
    expect(input.models.map((m) => m.id), [_llava.id, 'new-model']);
    expect(gateway.lastCustomKey, 'test-key');
  });

  testWidgets('failed_add_nothing_saved_stays_add', (tester) async {
    final gateway = FakeGateway()
      ..failOnce['saveCustomProvider'] = const UiError(
        code: 'failed',
        message: 'Rust says no',
      );
    await pumpPage(tester, CustomProviderPage(gateway: gateway));
    await tester.enterText(_field('Name'), 'hosted');
    await tester.enterText(_field('Base URL'), 'https://llm.example.test/v1');
    await _save(tester);
    expect(find.text('Rust says no'), findsOneWidget);
    expect(find.text('Add custom provider'), findsOneWidget);
    expect(tester.widget<TextField>(_field('Name')).readOnly, isFalse);
    expect(find.text('Fetch models'), findsNothing);
    expect(_text(tester, 'Name'), 'hosted');
  });

  testWidgets('fetch_add_keeps_unsaved_models', (tester) async {
    final gateway = FakeGateway()
      ..providerRows = [_ollama()]
      ..nextFetched = const UiFetchedModels(
        ids: ['alpha-1', 'beta-2'],
        unsupported: 0,
        truncated: false,
      );
    await pumpPage(
      tester,
      CustomProviderPage(gateway: gateway, provider: _ollama()),
    );
    await _deleteModel(tester, _qwen.id);
    await _addModel(tester, 'local-x');
    await _tapText(tester, 'Fetch models');
    await tester.tap(find.text('alpha-1'));
    await tester.pump();
    await tester.tap(find.widgetWithText(FilledButton, 'Add 1'));
    await tester.pumpAndSettle();
    expect(find.text('Added 1 models.'), findsOneWidget);
    // The unsaved delete and add stay; the fetched id is appended.
    expect(find.text(_qwen.id), findsNothing);
    expect(find.text('local-x'), findsOneWidget);
    expect(find.text('alpha-1'), findsOneWidget);
    await _save(tester);
    expect(gateway.lastCustomInput!.models.map((m) => m.id), [
      _llava.id,
      'local-x',
      'alpha-1',
    ]);
  });

  testWidgets('fetch_sheet_cancel_disabled_while_adding', (tester) async {
    final gateway = FakeGateway()
      ..providerRows = [_ollama()]
      ..nextFetched = const UiFetchedModels(
        ids: ['alpha-1'],
        unsupported: 0,
        truncated: false,
      );
    await pumpPage(
      tester,
      CustomProviderPage(gateway: gateway, provider: _ollama()),
    );
    await _tapText(tester, 'Fetch models');
    await tester.tap(find.text('alpha-1'));
    await tester.pump();
    final hold = Completer<void>();
    gateway.hold = hold;
    await tester.tap(find.widgetWithText(FilledButton, 'Add 1'));
    await tester.pump();
    final cancel = find.widgetWithText(TextButton, 'Cancel');
    expect(tester.widget<TextButton>(cancel).onPressed, isNull);
    gateway.hold = null;
    hold.complete();
    await tester.pumpAndSettle();
    expect(find.text('Added 1 models.'), findsOneWidget);
    expect(find.text('alpha-1'), findsOneWidget);
  });
}
