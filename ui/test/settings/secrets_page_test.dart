import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:pidroid/agent_frame.dart';
import 'package:pidroid/settings/secrets_page.dart';
import 'package:pidroid/src/rust/ui/api.dart' show UiError;
import 'package:pidroid/src/rust/ui/api/types.dart';

import '../fake_gateway.dart';
import '../settings_test.dart' show pumpPage;

const github = UiDeclaredSecret(
  name: 'github-token',
  label: 'GitHub token',
  hint: 'Fine-grained token',
  origins: ['https://api.github.com', 'https://github.com'],
  hosts: 'api.github.com and github.com',
  usedBy: ['git', 'github'],
  builtin: true,
  saved: false,
);

UiDeclaredSecret weather({bool saved = false, String? savedNote}) =>
    UiDeclaredSecret(
      name: 'weather-key',
      label: 'Weather key',
      origins: const ['https://api.weather.example'],
      hosts: 'api.weather.example',
      usedBy: const ['weather'],
      builtin: false,
      saved: saved,
      savedNote: savedNote,
    );

void main() {
  testWidgets('a_declared_secret_field_saves_and_never_shows_the_value', (
    tester,
  ) async {
    final gateway = FakeGateway()..nextDeclaredSecrets = const [github];
    await pumpPage(tester, SecretsPage(gateway: gateway, host: FakeHost()));

    expect(find.text('GitHub token'), findsOneWidget);
    expect(find.text('Fine-grained token'), findsOneWidget);
    expect(find.text('Used by the git and github extensions'), findsOneWidget);
    expect(
      find.text('Sent only to api.github.com and github.com'),
      findsOneWidget,
    );
    // A built-in's words are PiDroid's own.
    expect(find.byType(AgentContentFrame), findsNothing);
    expect(find.textContaining('A value is saved'), findsNothing);
    // Nothing to save yet.
    expect(
      tester
          .widget<TextButton>(find.widgetWithText(TextButton, 'Save'))
          .onPressed,
      isNull,
    );

    // The value is hidden as it is typed.
    await tester.enterText(find.byType(TextField), 'test-key');
    await tester.pump();
    expect(
      tester.widget<EditableText>(find.byType(EditableText)).obscureText,
      isTrue,
    );
    await tester.tap(find.text('Save'));
    await tester.pumpAndSettle();

    expect(gateway.savedSecrets, {'github-token': 'test-key'});
    // The value is gone from the field and the page, and was never in a recorded call.
    expect(
      tester.widget<TextField>(find.byType(TextField)).controller!.text,
      '',
    );
    expect(find.textContaining('test-key'), findsNothing);
    expect(gateway.calls.where((c) => c.contains('test-key')), isEmpty);
  });

  testWidgets('an_installed_extensions_words_are_framed', (tester) async {
    final gateway = FakeGateway()..nextDeclaredSecrets = [weather(saved: true)];
    await pumpPage(tester, SecretsPage(gateway: gateway, host: FakeHost()));
    expect(
      find.descendant(
        of: find.byType(AgentContentFrame),
        matching: find.text('Weather key'),
      ),
      findsOneWidget,
    );
    // PiDroid's lines are outside the frame.
    for (final line in [
      'Used by the weather extension',
      'Sent only to api.weather.example',
    ]) {
      expect(find.text(line), findsOneWidget);
      expect(
        find.descendant(
          of: find.byType(AgentContentFrame),
          matching: find.text(line),
        ),
        findsNothing,
      );
    }
    expect(
      find.text('A value is saved. Saving another replaces it.'),
      findsOneWidget,
    );
  });

  testWidgets('a_changed_destination_asks_for_the_value_again', (tester) async {
    final gateway = FakeGateway()
      ..nextDeclaredSecrets = [
        weather(saved: true, savedNote: 'Enter it again.'),
      ];
    await pumpPage(tester, SecretsPage(gateway: gateway, host: FakeHost()));
    expect(find.text('Enter it again.'), findsOneWidget);
    expect(find.textContaining('A value is saved.'), findsNothing);
  });

  testWidgets('a_saved_secret_nothing_declares_is_listed_and_removable', (
    tester,
  ) async {
    final gateway = FakeGateway()
      ..nextSecrets = const [
        UiSecret(
          name: 'weather-key',
          origins: ['https://api.weather.example'],
          originPaths: ['/net/https/example.weather.api/'],
          header: 'authorization',
        ),
      ];
    await pumpPage(tester, SecretsPage(gateway: gateway, host: FakeHost()));
    expect(find.byType(TextField), findsNothing);
    expect(find.text('weather-key'), findsOneWidget);
    await tester.tap(find.text('Remove'));
    await tester.pumpAndSettle();
    await tester.tap(find.widgetWithText(FilledButton, 'Remove'));
    await tester.pumpAndSettle();
    expect(gateway.calls, contains('removeSecret(weather-key)'));
  });

  UiSecret listed(String name) => UiSecret(
    name: name,
    origins: const ['https://api.weather.example'],
    originPaths: const [''],
    header: 'authorization',
  );

  testWidgets('a_declared_secret_is_one_card_with_its_own_remove', (
    tester,
  ) async {
    final gateway = FakeGateway()
      ..nextDeclaredSecrets = [weather(saved: true)]
      ..nextSecrets = [listed('weather-key')];
    await pumpPage(tester, SecretsPage(gateway: gateway, host: FakeHost()));
    expect(find.byType(Card), findsOneWidget);
    expect(find.text('weather-key'), findsNothing);
    await tester.tap(find.text('Remove'));
    await tester.pumpAndSettle();
    await tester.tap(find.widgetWithText(FilledButton, 'Remove'));
    await tester.pumpAndSettle();
    expect(gateway.calls, contains('removeSecret(weather-key)'));
  });

  testWidgets('a_declared_secret_with_no_value_has_no_remove', (tester) async {
    final gateway = FakeGateway()..nextDeclaredSecrets = [weather()];
    await pumpPage(tester, SecretsPage(gateway: gateway, host: FakeHost()));
    expect(find.text('Remove'), findsNothing);
  });

  testWidgets('a_listed_value_no_extension_uses_says_so', (tester) async {
    const note = 'No extension that is on uses this.';
    final gateway = FakeGateway()
      ..nextSecrets = [listed('weather-key'), listed('mcp-notes')];
    await pumpPage(tester, SecretsPage(gateway: gateway, host: FakeHost()));
    // An MCP server's key is not an extension's.
    expect(find.text(note), findsOneWidget);
    expect(
      find.descendant(
        of: find.byKey(const ValueKey('weather-key')),
        matching: find.text(note),
      ),
      findsOneWidget,
    );
  });

  testWidgets('a_refused_value_shows_the_core_text_and_keeps_nothing', (
    tester,
  ) async {
    const refusal = 'Where this secret is sent has changed.';
    final gateway = FakeGateway()
      ..nextDeclaredSecrets = const [github]
      ..failOn['setDeclaredSecret'] = const UiError(
        code: 'invalid',
        message: refusal,
      );
    await pumpPage(tester, SecretsPage(gateway: gateway, host: FakeHost()));
    await tester.enterText(find.byType(TextField), 'test-key');
    await tester.pump();
    await tester.tap(find.text('Save'));
    await tester.pumpAndSettle();
    expect(find.text(refusal), findsOneWidget);
    expect(gateway.savedSecrets, isEmpty);
  });

  testWidgets('the_field_is_offered_while_the_list_cannot_load', (
    tester,
  ) async {
    final gateway = FakeGateway()
      ..nextDeclaredSecrets = [weather(saved: true)]
      ..failOn['secrets'] = const UiError(
        code: 'not_running',
        message: 'PiDroid is not running.',
      );
    await pumpPage(tester, SecretsPage(gateway: gateway, host: FakeHost()));
    expect(find.text('Weather key'), findsOneWidget);
    expect(find.text('PiDroid is not running.'), findsOneWidget);
    // Removing needs the running agent too.
    expect(
      tester
          .widget<TextButton>(find.widgetWithText(TextButton, 'Remove'))
          .onPressed,
      isNull,
    );
  });
}
