// ignore: deprecated_member_use
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:pidroid/agent_frame.dart';
import 'package:pidroid/host.dart';
import 'package:pidroid/settings/custom_provider_page.dart';
import 'package:pidroid/settings/providers_page.dart';
import 'package:pidroid/src/rust/ui/api.dart' show UiError;
import 'package:pidroid/src/rust/ui/api/types.dart';

import 'fake_gateway.dart';
import 'settings_test.dart' show pumpPage;

const _model = UiCustomModel(
  id: 'llama3',
  name: 'Llama 3',
  contextWindow: 128000,
  images: false,
);

/// [p] with another status (as Rust words it).
UiProvider _withStatus(UiProvider p, UiProviderStatus status, String text) =>
    UiProvider(
      id: p.id,
      name: p.name,
      kind: p.kind,
      status: status,
      statusText: text,
      methods: p.methods,
      activeMethod: p.activeMethod,
      accountLabel: p.accountLabel,
      keyHint: p.keyHint,
      keyHelp: p.keyHelp,
      originHost: p.originHost,
      hasKey: p.hasKey,
      takesKey: p.takesKey,
      modelCount: p.modelCount,
      baseUrl: p.baseUrl,
      localNetwork: p.localNetwork,
      models: p.models,
      extensionName: p.extensionName,
      canRefreshModels: p.canRefreshModels,
    );

Future<void> _openAlpha(
  WidgetTester tester,
  FakeGateway gateway, {
  FakeHost? host,
  String name = 'Alpha AI',
}) async {
  // A fresh tree: the page's state would otherwise outlive the previous rows.
  await tester.pumpWidget(const SizedBox());
  await pumpPage(
    tester,
    ProvidersPage(gateway: gateway, host: host ?? FakeHost()),
  );
  await tester.tap(find.text(name));
  await tester.pumpAndSettle();
  expect(find.byType(BuiltinProviderPage), findsOneWidget);
}

void main() {
  testWidgets('extension_remove_dialog_does_not_use_its_name', (tester) async {
    final gateway = FakeGateway()
      ..providerRows = [
        fakeProvider(
          'ext-x',
          'Evil Name',
          'extension',
          extension: 'example-ext',
          hasKey: true,
        ),
      ];
    await pumpPage(tester, ProvidersPage(gateway: gateway, host: FakeHost()));
    await tester.tap(find.text('Evil Name'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Remove key'));
    await tester.pumpAndSettle();
    expect(find.byType(AlertDialog), findsOneWidget);
    expect(
      find.descendant(
        of: find.byType(AlertDialog),
        matching: find.textContaining('Evil Name'),
      ),
      findsNothing,
    );
    expect(find.textContaining("Remove this provider's key?"), findsOneWidget);
  });

  testWidgets('extension_rows_name_the_extension', (tester) async {
    final gateway = FakeGateway()
      ..providerRows = [
        fakeProvider('prov-a', 'Alpha AI', 'builtin'),
        fakeProvider(
          'ext-x',
          'Example',
          'extension',
          extension: 'example-ext',
          keyHint: 'example.test/keys',
          modelCount: 2,
        ),
      ];
    await pumpPage(tester, ProvidersPage(gateway: gateway, host: FakeHost()));
    expect(find.text('From extensions'), findsOneWidget);
    expect(find.text('From extension example-ext'), findsOneWidget);
    expect(find.text('2 models · Key needed'), findsOneWidget);
    // The extension's text is drawn inside the agent frame.
    for (final text in ['Example', 'From extension example-ext']) {
      expect(
        find.ancestor(
          of: find.text(text),
          matching: find.byType(AgentContentFrame),
        ),
        findsOneWidget,
      );
    }
    // The row opens a page that saves and removes the key.
    await tester.tap(find.text('Example'));
    await tester.pumpAndSettle();
    expect(find.byType(BuiltinProviderPage), findsOneWidget);
    expect(find.text('Key: example.test/keys'), findsOneWidget);
    expect(find.text('2 models from the extension'), findsOneWidget);
    await tester.enterText(find.byType(TextField), 'test-key');
    await tester.tap(find.text('Save key'));
    await tester.pumpAndSettle();
    expect(gateway.providerRows.last.hasKey, isTrue);
  });

  testWidgets('extension_page_refreshes_models', (tester) async {
    final gateway = FakeGateway()
      ..providerRows = [
        fakeProvider(
          'ext-x',
          'Example',
          'extension',
          extension: 'example-ext',
          canRefreshModels: true,
        ),
        fakeProvider(
          'ext-static',
          'Static',
          'extension',
          extension: 'example-ext',
        ),
      ];
    await pumpPage(tester, ProvidersPage(gateway: gateway, host: FakeHost()));
    // A provider with a fixed list has no button.
    await tester.tap(find.text('Static'));
    await tester.pumpAndSettle();
    expect(find.text('Refresh models'), findsNothing);
    await tester.pageBack();
    await tester.pumpAndSettle();
    await tester.tap(find.text('Example'));
    await tester.pumpAndSettle();
    // With no key stored there is no list to fetch: the button is off.
    final button = find.widgetWithText(OutlinedButton, 'Refresh models');
    expect(tester.widget<OutlinedButton>(button).onPressed, isNull);
    await tester.enterText(find.byType(TextField), 'test-key');
    await tester.tap(find.text('Save key'));
    await tester.pumpAndSettle();
    ScaffoldMessenger.of(tester.element(find.byType(BuiltinProviderPage)))
        .clearSnackBars();
    await tester.pump();
    await tester.tap(find.text('Refresh models'));
    await tester.pump(const Duration(milliseconds: 500));
    expect(gateway.calls, contains('refreshProviderModels(ext-x)'));
    expect(find.text('Models refreshed.'), findsOneWidget);

    gateway.failOn['refreshProviderModels'] = const UiError(
      code: 'failed',
      message: 'Could not refresh models: HTTP 500',
    );
    await tester.tap(find.text('Refresh models'));
    await tester.pumpAndSettle();
    expect(find.textContaining('Could not refresh models'), findsOneWidget);
  });

  testWidgets('lists_builtins_then_customs', (tester) async {
    final gateway = FakeGateway()
      ..providerRows = [
        fakeProvider('prov-a', 'Alpha AI', 'builtin'),
        fakeProvider('prov-b', 'Beta AI', 'builtin', hasKey: true),
        fakeProvider(
          'custom-lan',
          'lan',
          'custom',
          takesKey: false,
          models: const [_model, _model],
        ),
      ];
    await pumpPage(tester, ProvidersPage(gateway: gateway, host: FakeHost()));
    expect(find.text('Providers'), findsOneWidget);
    double y(String text) => tester.getTopLeft(find.text(text)).dy;
    expect(y('Built-in'), lessThan(y('Alpha AI')));
    expect(y('Alpha AI'), lessThan(y('Beta AI')));
    expect(y('Beta AI'), lessThan(y('Custom')));
    expect(y('Custom'), lessThan(y('lan')));
    expect(find.text('2 models · No key needed'), findsOneWidget);
    // A built-in row's status is its trailing text.
    final beta = tester.widget<ListTile>(
      find.ancestor(of: find.text('Beta AI'), matching: find.byType(ListTile)),
    );
    expect((beta.trailing! as Text).data, 'Key stored');
  });

  testWidgets('each_status_shown', (tester) async {
    // Every text is Rust's: the page shows `status_text` as it comes, whatever the enum says.
    final gateway = FakeGateway()
      ..providerRows = [
        _withStatus(
          fakeProvider('prov-a', 'Alpha AI', 'builtin'),
          UiProviderStatus.keyStored,
          'Key stored',
        ),
        _withStatus(
          fakeProvider('prov-b', 'Beta AI', 'builtin'),
          UiProviderStatus.noKey,
          'No key',
        ),
        _withStatus(
          fakeProvider('prov-c', 'Gamma AI', 'builtin'),
          UiProviderStatus.keyStored,
          'Rust says so',
        ),
        fakeProvider('custom-k', 'k', 'custom', models: const [_model]),
        fakeProvider('custom-e', 'e', 'custom'),
      ];
    await pumpPage(tester, ProvidersPage(gateway: gateway, host: FakeHost()));
    expect(find.text('Key stored'), findsOneWidget);
    expect(find.text('No key'), findsOneWidget);
    expect(find.text('Rust says so'), findsOneWidget);
    expect(find.text('1 model · Key needed'), findsOneWidget);
    expect(find.text('0 models · No models'), findsOneWidget);
  });

  testWidgets('sign_in_section_one_method', (tester) async {
    final gateway = FakeGateway();
    await _openAlpha(tester, gateway);
    expect(find.text('Sign in'), findsOneWidget);
    expect(
      find.ancestor(of: find.text('API key'), matching: find.byType(ListTile)),
      findsOneWidget,
    );
    expect(find.byType(ListTile), findsOneWidget);
  });

  testWidgets('builtin_page_save_key', (tester) async {
    final gateway = FakeGateway();
    await _openAlpha(tester, gateway);
    expect(find.text('Alpha AI'), findsOneWidget); // the title
    expect(find.text('No key'), findsOneWidget);
    final field = find.widgetWithText(TextField, 'API key');
    expect(tester.widget<TextField>(field).obscureText, isTrue);
    await tester.enterText(field, 'k');
    final before = gateway.calls.where((c) => c == 'providers').length;
    await tester.tap(find.widgetWithText(FilledButton, 'Save key'));
    await tester.pumpAndSettle();
    expect(gateway.calls, contains('setProviderKey(prov-a, k)'));
    expect(tester.widget<TextField>(field).controller!.text, isEmpty);
    expect(find.text('Key saved.'), findsOneWidget);
    expect(
      gateway.calls.where((c) => c == 'providers').length,
      greaterThan(before),
    );
    // Reloaded: the new status and the Remove key button.
    expect(find.text('Key stored'), findsOneWidget);
    expect(find.text('Remove key'), findsOneWidget);
  });

  testWidgets('budget_line_under_key_field', (tester) async {
    final gateway = FakeGateway();
    await _openAlpha(tester, gateway);
    expect(gateway.calls, contains('budget'));
    expect(find.text(defaultBudgetLine), findsOneWidget);
  });

  testWidgets('first_key_snackbar_carries_budget_line', (tester) async {
    final gateway = FakeGateway();
    await _openAlpha(tester, gateway);
    final field = find.widgetWithText(TextField, 'API key');
    final inSnackBar = find.descendant(
      of: find.byType(SnackBar),
      matching: find.text(defaultBudgetLine),
    );
    // The first credential: the snackbar carries the budget line.
    await tester.enterText(field, 'k');
    await tester.tap(find.widgetWithText(FilledButton, 'Save key'));
    await tester.pumpAndSettle();
    expect(find.text('Key saved.'), findsOneWidget);
    expect(inSnackBar, findsOneWidget);
    // Let it go, then save again: a key is stored now, so no line.
    await tester.pump(const Duration(seconds: 9));
    await tester.pumpAndSettle();
    expect(find.byType(SnackBar), findsNothing);
    await tester.enterText(field, 'k2');
    await tester.tap(find.widgetWithText(FilledButton, 'Save key'));
    await tester.pumpAndSettle();
    expect(find.text('Key saved.'), findsOneWidget);
    expect(inSnackBar, findsNothing);
  });

  testWidgets('key_snackbar_plain_when_another_has_key', (tester) async {
    final gateway = FakeGateway();
    gateway.providerRows = [
      gateway.providerRows[0],
      withKey(gateway.providerRows[1], true),
    ];
    await _openAlpha(tester, gateway);
    await tester.enterText(find.widgetWithText(TextField, 'API key'), 'k');
    await tester.tap(find.widgetWithText(FilledButton, 'Save key'));
    await tester.pumpAndSettle();
    expect(find.text('Key saved.'), findsOneWidget);
    expect(
      find.descendant(
        of: find.byType(SnackBar),
        matching: find.text(defaultBudgetLine),
      ),
      findsNothing,
    );
  });

  testWidgets('builtin_page_helper_and_models_line', (tester) async {
    final gateway = FakeGateway();
    await _openAlpha(tester, gateway);
    expect(
      find.text(
        'Sent only to prov-a.example.test. '
        'Get a key at https://prov-a.example.test/keys.',
      ),
      findsOneWidget,
    );
    expect(find.text("7 models in PiDroid's built-in list"), findsOneWidget);
  });

  testWidgets('remove_key_dialog', (tester) async {
    final gateway = FakeGateway()
      ..providerRows = [
        fakeProvider('prov-a', 'Alpha AI', 'builtin', hasKey: true),
      ];
    await _openAlpha(tester, gateway);
    await tester.tap(find.text('Remove key'));
    await tester.pumpAndSettle();
    expect(
      find.text(
        'Remove the Alpha AI key? Conversations that use Alpha AI will ask you '
        'to choose another model.',
      ),
      findsOneWidget,
    );
    await tester.tap(find.text('Cancel'));
    await tester.pumpAndSettle();
    expect(
      gateway.calls.where((c) => c.startsWith('removeProviderCredential')),
      isEmpty,
    );
    expect(find.text('Remove key'), findsOneWidget);
    await tester.tap(find.text('Remove key'));
    await tester.pumpAndSettle();
    await tester.tap(find.widgetWithText(FilledButton, 'Remove'));
    await tester.pumpAndSettle();
    expect(gateway.calls, contains('removeProviderCredential(prov-a)'));
    expect(find.text('Key removed.'), findsOneWidget);
    expect(find.text('Remove key'), findsNothing);
    expect(find.text('No key'), findsOneWidget);
  });

  testWidgets('remove_hidden_without_key', (tester) async {
    final gateway = FakeGateway();
    await _openAlpha(tester, gateway);
    expect(find.text('Remove key'), findsNothing);
  });

  const chatgptHelper =
      'Uses your ChatGPT Plus or Pro plan. Requests go to api.openai.com.';
  const openrouterHelper =
      'Creates an OpenRouter key on your account and stores it here.';

  FakeGateway openai({String? active, bool expired = false}) => FakeGateway()
    ..providerRows = [
      fakeProvider(
        'openai',
        'OpenAI',
        'builtin',
        methods: openaiMethods,
        activeMethod: active,
        expired: expired,
      ),
    ];

  FakeGateway openrouter(String? active) => FakeGateway()
    ..providerRows = [
      fakeProvider(
        'openrouter',
        'OpenRouter',
        'builtin',
        methods: openrouterMethods,
        activeMethod: active,
      ),
    ];

  Finder tileOf(String label) =>
      find.ancestor(of: find.text(label), matching: find.byType(ListTile));

  testWidgets('method_rows_per_status', (tester) async {
    for (final active in <String?>[null, 'chatgpt', 'api_key']) {
      final gateway = openai(active: active);
      await _openAlpha(tester, gateway, name: 'OpenAI');
      final rows = tester
          .widgetList<ListTile>(find.byType(ListTile))
          .map((t) => (t.title! as Text).data)
          .toList();
      expect(rows, ['Sign in with ChatGPT', 'API key'], reason: '$active');
      // The helper text is exact.
      expect(find.text(chatgptHelper), findsOneWidget);
      final chatgpt = tileOf('Sign in with ChatGPT');
      final signedIn = find.descendant(
        of: chatgpt,
        matching: find.text('Signed in'),
      );
      final signOut = find.descendant(
        of: chatgpt,
        matching: find.widgetWithText(OutlinedButton, 'Sign out'),
      );
      expect(signedIn, active == 'chatgpt' ? findsOneWidget : findsNothing);
      expect(signOut, active == 'chatgpt' ? findsOneWidget : findsNothing);
      expect(
        find.text('Sign out'),
        active == 'chatgpt' ? findsOneWidget : findsNothing,
      );
      expect(
        find.text('Remove key'),
        active == 'api_key' ? findsOneWidget : findsNothing,
      );
    }
    // OpenRouter's helper, and an expired sign-in shows Rust's `Sign in again`.
    await _openAlpha(tester, openrouter(null), name: 'OpenRouter');
    expect(find.text('Sign in with OpenRouter'), findsOneWidget);
    expect(find.text(openrouterHelper), findsOneWidget);
    await _openAlpha(
      tester,
      openai(active: 'chatgpt', expired: true),
      name: 'OpenAI',
    );
    expect(
      find.descendant(
        of: tileOf('Sign in with ChatGPT'),
        matching: find.text('Sign in again'),
      ),
      findsOneWidget,
    );
  });

  testWidgets('replace_dialog_key', (tester) async {
    final gateway = openai(active: 'api_key');
    final host = FakeHost();
    await _openAlpha(tester, gateway, host: host, name: 'OpenAI');
    await tester.tap(find.text('Sign in with ChatGPT'));
    await tester.pumpAndSettle();
    const text =
        'Replace the saved OpenAI key with this one? '
        'The old one is deleted when sign-in succeeds.';
    expect(find.text(text), findsOneWidget);
    await tester.tap(find.text('Cancel'));
    await tester.pumpAndSettle();
    expect(gateway.calls.where((c) => c.startsWith('startSignIn')), isEmpty);
    expect(host.calls, isEmpty);
    await tester.tap(find.text('Sign in with ChatGPT'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Continue'));
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 500));
    expect(gateway.calls, contains('startSignIn(openai, chatgpt)'));
    expect(
      host.calls,
      contains('openSignIn(https://example.test/authorize, OpenAI)'),
    );
    expect(find.text('Waiting for OpenAI in your browser…'), findsOneWidget);
  });

  testWidgets('replace_dialog_sign_in', (tester) async {
    final gateway = openrouter('openrouter_oauth');
    await _openAlpha(tester, gateway, name: 'OpenRouter');
    final field = find.widgetWithText(TextField, 'API key');
    await tester.enterText(field, 'test-key');
    await tester.tap(find.widgetWithText(FilledButton, 'Save key'));
    await tester.pumpAndSettle();
    const text =
        'Replace the saved OpenRouter sign-in with this one? '
        'The old one is deleted when sign-in succeeds.';
    expect(find.text(text), findsOneWidget);
    // The field is cleared at once, and Cancel calls nothing.
    expect(tester.widget<TextField>(field).controller!.text, isEmpty);
    await tester.tap(find.text('Cancel'));
    await tester.pumpAndSettle();
    expect(gateway.calls.where((c) => c.startsWith('setProviderKey')), isEmpty);
    await tester.enterText(field, 'test-key');
    await tester.tap(find.widgetWithText(FilledButton, 'Save key'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Continue'));
    await tester.pumpAndSettle();
    expect(gateway.calls, contains('setProviderKey(openrouter, test-key)'));
    expect(find.text('Key saved.'), findsOneWidget);
  });

  testWidgets('sign_out_dialogs', (tester) async {
    final gateway = openai(active: 'chatgpt');
    await _openAlpha(tester, gateway, name: 'OpenAI');
    await tester.tap(find.widgetWithText(OutlinedButton, 'Sign out'));
    await tester.pumpAndSettle();
    const base =
        'Sign out of OpenAI? Conversations that use OpenAI will ask you to '
        'choose another model.';
    const extra =
        'The key stays on your OpenRouter account; delete it at '
        'openrouter.ai/keys if you no longer need it.';
    expect(find.text(base), findsOneWidget);
    expect(find.text(extra), findsNothing);
    await tester.tap(find.text('Cancel'));
    await tester.pumpAndSettle();
    expect(
      gateway.calls.where((c) => c.startsWith('removeProviderCredential')),
      isEmpty,
    );

    final or = openrouter('openrouter_oauth');
    await _openAlpha(tester, or, name: 'OpenRouter');
    await tester.tap(find.widgetWithText(OutlinedButton, 'Sign out'));
    await tester.pumpAndSettle();
    expect(
      find.text(
        'Sign out of OpenRouter? Conversations that use OpenRouter will ask '
        'you to choose another model.',
      ),
      findsOneWidget,
    );
    expect(find.text(extra), findsOneWidget);
    await tester.tap(find.widgetWithText(FilledButton, 'Sign out'));
    await tester.pumpAndSettle();
    expect(or.calls, contains('removeProviderCredential(openrouter)'));
    expect(find.text('Signed out of OpenRouter.'), findsOneWidget);
    expect(find.text('Sign out'), findsNothing);
    expect(find.text('No key'), findsOneWidget);
  });

  testWidgets('no_browser_cancels', (tester) async {
    final gateway = openai();
    final host = FakeHost()
      ..signInError = const HostError('no browser', code: 'no_browser');
    await _openAlpha(tester, gateway, host: host, name: 'OpenAI');
    await tester.tap(find.text('Sign in with ChatGPT'));
    await tester.pump();
    await tester.pump();
    expect(gateway.calls, contains('cancelSignIn(signin-1, noBrowser: true)'));
    // Rust words the failure; the page shows it.
    gateway.signInStates.add(
      const UiSignInState(
        phase: UiSignInPhase.failed,
        message: 'Sign-in failed: no browser',
      ),
    );
    await tester.pumpAndSettle();
    // No waiting sheet; Rust's failure shows under the section.
    expect(find.textContaining('Waiting for'), findsNothing);
    expect(find.text('Sign-in failed: no browser'), findsOneWidget);
  });

  testWidgets('start_failure_shows_message', (tester) async {
    final gateway = openai()
      ..startSignInError = const UiError(
        code: 'failed',
        message:
            'Sign-in failed: port 1455 is in use by another app; close it '
            'and try again',
      );
    await _openAlpha(tester, gateway, name: 'OpenAI');
    await tester.tap(find.text('Sign in with ChatGPT'));
    await tester.pumpAndSettle();
    expect(
      find.text(
        'Sign-in failed: port 1455 is in use by another app; close it and '
        'try again',
      ),
      findsOneWidget,
    );
  });

  testWidgets('sheet_result_snackbar_and_reload', (tester) async {
    final gateway = openai();
    await _openAlpha(tester, gateway, name: 'OpenAI');
    await tester.tap(find.text('Sign in with ChatGPT'));
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 500));
    gateway.providerRows = [
      fakeProvider(
        'openai',
        'OpenAI',
        'builtin',
        methods: openaiMethods,
        activeMethod: 'chatgpt',
      ),
    ];
    gateway.signInStates.add(
      const UiSignInState(
        phase: UiSignInPhase.done,
        message: 'Signed in to OpenAI.',
      ),
    );
    await tester.pumpAndSettle();
    expect(find.text('Signed in to OpenAI.'), findsOneWidget);
    expect(find.widgetWithText(OutlinedButton, 'Sign out'), findsOneWidget);
  });

  // M1: a sign-in that ends while the browser opens (before the sheet's first frame) still
  // shows its real result: the page watches it before opening the browser.
  testWidgets('early_end_before_sheet_shows_result', (tester) async {
    final gateway = openai();
    final host = FakeHost()
      ..onOpenSignIn = () {
        gateway.signInStates.add(
          const UiSignInState(
            phase: UiSignInPhase.done,
            message: 'Signed in to OpenAI.',
          ),
        );
        gateway.signInEnded = true;
      };
    await _openAlpha(tester, gateway, host: host, name: 'OpenAI');
    await tester.tap(find.text('Sign in with ChatGPT'));
    await tester.pumpAndSettle();
    expect(find.text('Signed in to OpenAI.'), findsOneWidget);
    expect(find.text('No sign-in is running with that id'), findsNothing);
    expect(find.textContaining('Waiting for'), findsNothing);
  });

  testWidgets('sheet_failure_shows_under_section', (tester) async {
    final gateway = openai();
    await _openAlpha(tester, gateway, name: 'OpenAI');
    await tester.tap(find.text('Sign in with ChatGPT'));
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 500));
    gateway.signInStates.add(
      const UiSignInState(
        phase: UiSignInPhase.timedOut,
        message: 'Sign-in failed: timed out',
      ),
    );
    await tester.pumpAndSettle();
    expect(find.text('Sign-in failed: timed out'), findsOneWidget);
    expect(find.byType(SnackBar), findsNothing);
  });

  testWidgets('add_custom_provider_button_opens_page', (tester) async {
    final gateway = FakeGateway();
    await pumpPage(tester, ProvidersPage(gateway: gateway, host: FakeHost()));
    await tester.tap(find.text('Add custom provider'));
    await tester.pumpAndSettle();
    expect(find.byType(CustomProviderPage), findsOneWidget);
    await tester.enterText(find.widgetWithText(TextField, 'Name'), 'ollama');
    await tester.enterText(
      find.widgetWithText(TextField, 'Base URL'),
      'https://llm.example.test/v1',
    );
    await tester.tap(find.widgetWithText(FilledButton, 'Save'));
    await tester.pumpAndSettle();
    final before = gateway.calls.where((c) => c == 'providers').length;
    await tester.pageBack();
    await tester.pumpAndSettle();
    expect(find.byType(CustomProviderPage), findsNothing);
    // The list reloaded on return: the new row is there.
    expect(
      gateway.calls.where((c) => c == 'providers').length,
      greaterThan(before),
    );
    expect(find.text('ollama'), findsOneWidget);
    expect(find.text('0 models · No models'), findsOneWidget);
  });

  testWidgets('custom_row_opens_its_page', (tester) async {
    final gateway = FakeGateway()
      ..providerRows = [
        fakeProvider(
          'custom-lan',
          'lan',
          'custom',
          takesKey: false,
          baseUrl: 'http://10.0.0.2:8080/v1',
          localNetwork: true,
          models: const [_model],
        ),
      ];
    await pumpPage(tester, ProvidersPage(gateway: gateway, host: FakeHost()));
    await tester.tap(find.text('lan'));
    await tester.pumpAndSettle();
    expect(find.byType(CustomProviderPage), findsOneWidget);
    expect(find.widgetWithText(AppBar, 'lan'), findsOneWidget);
    await tester.tap(find.text('Delete provider'));
    await tester.pumpAndSettle();
    await tester.tap(find.widgetWithText(FilledButton, 'Delete'));
    await tester.pumpAndSettle();
    // Popped and reloaded: the row is gone.
    expect(find.byType(CustomProviderPage), findsNothing);
    expect(find.text('lan'), findsNothing);
  });
}
