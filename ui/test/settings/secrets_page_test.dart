// Flutter 3.47 deprecated this library; see lib/shell.dart.
// ignore: deprecated_member_use
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:pidroid/settings/secrets_page.dart';
import 'package:pidroid/src/rust/ui/api.dart' show UiError;
import 'package:pidroid/src/rust/ui/api/types.dart';

import '../fake_gateway.dart';
import '../settings_test.dart' show pumpPage;

void main() {
  testWidgets('token_field_saves_and_never_shows_the_value', (tester) async {
    final gateway = FakeGateway();
    await pumpPage(tester, SecretsPage(gateway: gateway, host: FakeHost()));

    expect(
      find.text(
        'Fine-grained token: Contents and Pull requests, read and write, '
        'on the repositories you use',
      ),
      findsOneWidget,
    );
    expect(
      find.text('Sent only to api.github.com and github.com (git)'),
      findsOneWidget,
    );
    expect(find.textContaining('A token is saved'), findsNothing);
    // Nothing to save yet.
    expect(
      tester
          .widget<TextButton>(find.widgetWithText(TextButton, 'Save token'))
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
    await tester.tap(find.text('Save token'));
    await tester.pumpAndSettle();

    expect(gateway.savedGithubToken, 'test-key');
    // The value is gone from the field and the page, and was never in a recorded call.
    expect(
      tester.widget<TextField>(find.byType(TextField)).controller!.text,
      '',
    );
    expect(find.textContaining('test-key'), findsNothing);
    expect(gateway.calls.where((c) => c.contains('test-key')), isEmpty);
    expect(
      find.text('A token is saved. Saving another replaces it.'),
      findsOneWidget,
    );
  });

  testWidgets('a_saved_token_is_listed_and_removable_like_other_secrets', (
    tester,
  ) async {
    final gateway = FakeGateway()
      ..nextHasGithubToken = true
      ..nextSecrets = const [
        UiSecret(
          name: 'github-token',
          origins: ['https://api.github.com'],
          originPaths: ['/net/https/com.github.api/'],
          header: 'authorization',
        ),
      ];
    await pumpPage(tester, SecretsPage(gateway: gateway, host: FakeHost()));
    expect(
      find.text('A token is saved. Saving another replaces it.'),
      findsOneWidget,
    );
    // The list row, with its origin and Remove.
    expect(find.text('github-token'), findsOneWidget);
    expect(find.text('Sent only to api.github.com'), findsOneWidget);
    expect(
      find.text('Sent only to api.github.com and github.com (git)'),
      findsOneWidget,
    );
    await tester.tap(find.text('Remove'));
    await tester.pumpAndSettle();
    await tester.tap(find.widgetWithText(FilledButton, 'Remove'));
    await tester.pumpAndSettle();
    expect(gateway.calls, contains('removeSecret(github-token)'));
  });

  testWidgets('a_refused_token_shows_the_core_text_and_keeps_nothing', (
    tester,
  ) async {
    const refusal =
        'The token must be at most 8 KiB of visible ASCII characters';
    final gateway = FakeGateway()
      ..failOn['setGithubToken'] = const UiError(
        code: 'invalid',
        message: refusal,
      );
    await pumpPage(tester, SecretsPage(gateway: gateway, host: FakeHost()));
    await tester.enterText(find.byType(TextField), 'bad token');
    await tester.pump();
    await tester.tap(find.text('Save token'));
    await tester.pumpAndSettle();
    expect(find.text(refusal), findsOneWidget);
    expect(gateway.savedGithubToken, isNull);
    expect(find.textContaining('A token is saved'), findsNothing);
  });
}
