import 'dart:async';

import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:pidroid/agent_frame.dart';
import 'package:pidroid/app_catalog.dart';
import 'package:pidroid/conversation/model_picker.dart';
import 'package:pidroid/conversation/ui_slots.dart';
import 'package:pidroid/settings/providers_page.dart';
import 'package:pidroid/shell.dart';
import 'package:pidroid/src/rust/ui/api.dart';
import 'package:pidroid/src/rust/ui/api/types.dart';
import 'package:pidroid/trusted/notice_card.dart' show retryFailure;

import 'chat_fixtures.dart';
import 'conversation_test.dart' show pumpChat;
import 'drawer_helpers.dart';
import 'fake_gateway.dart';

const _gone = UiError(
  code: 'model_unavailable',
  message: "This conversation's model is no longer available; choose another",
);

/// Pushes the status segment into conversation 1's status slot, as the runtime would, and
/// the live state it reads (`/app`: the slots' own watch of it starts with the page, after
/// [pumpChat] pushed the state), and settles.
Future<void> showStatus(
  WidgetTester tester,
  FakeGateway gateway,
  UiLive state,
) async {
  gateway.liveController.add(state);
  gateway.emitSlots(
    UiSlots(
      conversationId: '1',
      askingTasks: const [],
      status: [
        UiSlotSurface(
          slot: 'status',
          ext: 'status-line',
          key: 'model',
          catalogId: pidroidAppCatalogId,
          componentsJson: statusSegment,
          dataJson: '{}',
        ),
      ],
      aboveComposer: const [],
      belowComposer: const [],
      liveRuns: const [],
    ),
  );
  await tester.pumpAndSettle();
}

/// [pumpChat] with the status segment shown.
Future<void> pumpStatusChat(
  WidgetTester tester,
  FakeGateway gateway, {
  required UiConversation conv,
  UiLive? state,
  FakeHost? host,
}) async {
  await pumpChat(tester, gateway, conv: conv, state: state, host: host);
  await showStatus(tester, gateway, state ?? live());
}

/// The status row.
Finder statusRow() => find.byType(UiSlotRow);

/// The status segment's tap target.
Finder statusTap() =>
    find.descendant(of: statusRow(), matching: find.byType(TextButton));

/// The stats line's text (one `Text` in the status row).
Finder statsText(String text) =>
    find.descendant(of: statusRow(), matching: find.text(text));

/// [finder] inside the open bottom sheet.
Finder inSheet(Finder finder) =>
    find.descendant(of: find.byType(BottomSheet), matching: finder);

/// Whether [finder] (one widget) sits inside an [AgentContentFrame].
bool framed(Finder finder) => find
    .ancestor(of: finder, matching: find.byType(AgentContentFrame))
    .evaluate()
    .isNotEmpty;

/// The sheet's radio group.
RadioGroup<ModelKey> radios(WidgetTester tester) =>
    tester.widget<RadioGroup<ModelKey>>(find.byType(RadioGroup<ModelKey>));

const _noDefault = UiError(
  code: 'model_unavailable',
  message: 'No default model yet. Choose a model for this conversation.',
);

/// A model of provider [provider] (display name [providerName]).
UiModel model(
  String provider,
  String providerName,
  String id, {
  String? name,
  String? badge,
  int contextWindow = 128000,
}) => UiModel(
  provider: provider,
  providerName: providerName,
  providerBadge: badge,
  id: id,
  name: name ?? id,
  contextWindow: contextWindow,
  thinkingLevels: const ['off', 'high'],
  images: true,
);

/// No default stored (`defaultAgent`'s empty answer).
const _unset = UiAgentChoice(
  provider: '',
  modelId: '',
  thinkingLevel: 'off',
  available: false,
);

void main() {
  test('format_tokens', () {
    expect(formatTokens(999), '999');
    expect(formatTokens(1000), '1k');
    expect(formatTokens(12345), '12.3k');
    expect(formatTokens(1000000), '1M');
    expect(formatTokens(1500000), '1.5M');
  });

  // Rust writes the model_unavailable text: Retry (the Inbox's too, which keeps its notice)
  // and a refused send show it as it is.
  test('model_unavailable_text_shown', () {
    expect(retryFailure(_gone), _gone.message);
    expect(sendFailure(_gone), _gone.message);
  });

  testWidgets('stats_line_shows_model_thinking_context', (tester) async {
    await pumpStatusChat(
      tester,
      FakeGateway(),
      conv: conversation([]),
      state: live(agent: chatAgent()),
    );
    expect(statsText('Claude Haiku 5.5 · thinking off · 1%'), findsOneWidget);
    // Runtime-reported: inside the agent box (preflight Q12).
    expect(
      find.ancestor(
        of: statsText('Claude Haiku 5.5 · thinking off · 1%'),
        matching: find.byType(AgentContentFrame),
      ),
      findsOneWidget,
    );
  });

  testWidgets('stats_line_shows_the_folder_when_not_the_workspace', (
    tester,
  ) async {
    await pumpStatusChat(
      tester,
      FakeGateway(),
      conv: conversation([]),
      state: live(agent: chatAgent(folder: '/files/repos/pidroid')),
    );
    expect(
      statsText('pidroid · Claude Haiku 5.5 · thinking off · 1%'),
      findsOneWidget,
    );
  });

  testWidgets('folder_row_shows_the_workspace_by_default', (tester) async {
    final gateway = FakeGateway()..modelsResult = [haikuModel];
    await pumpStatusChat(
      tester,
      gateway,
      conv: conversation([]),
      state: live(agent: chatAgent()),
    );
    await tester.tap(statusTap());
    await tester.pumpAndSettle();
    expect(
      find.descendant(
        of: find.widgetWithText(ListTile, 'Folder'),
        matching: find.text('/workspace'),
      ),
      findsOneWidget,
    );
  });

  testWidgets('folder_pick_sets_the_conversation_folder', (tester) async {
    final gateway = FakeGateway()
      ..modelsResult = [haikuModel]
      ..nextFolderChoices = ['/workspace', '/files/repos/pidroid'];
    final host = FakeHost()..nextFolders = ['Docs'];
    await pumpStatusChat(
      tester,
      gateway,
      conv: conversation([]),
      state: live(agent: chatAgent()),
      host: host,
    );
    await tester.tap(statusTap());
    await tester.pumpAndSettle();
    await tester.tap(find.widgetWithText(ListTile, 'Folder'));
    await tester.pumpAndSettle();
    // The shared trees are offered after the core's choices.
    expect(find.text('/shared/Docs'), findsOneWidget);
    await tester.tap(find.text('/files/repos/pidroid'));
    await tester.pumpAndSettle();
    expect(find.byType(AlertDialog), findsNothing);
    expect(
      gateway.calls,
      contains('setConversationFolder(1, /files/repos/pidroid)'),
    );
    expect(
      find.descendant(
        of: find.widgetWithText(ListTile, 'Folder'),
        matching: find.text('/files/repos/pidroid'),
      ),
      findsOneWidget,
    );
  });

  testWidgets('own_folder_shows_in_the_row_and_not_in_the_stats_line', (
    tester,
  ) async {
    const own = '/workspace/conversations/2026-12-27-1';
    final gateway = FakeGateway()..modelsResult = [haikuModel];
    await pumpStatusChat(
      tester,
      gateway,
      conv: conversation([]),
      state: live(agent: chatAgent(folder: own)),
    );
    expect(statsText('Claude Haiku 5.5 · thinking off · 1%'), findsOneWidget);
    await tester.tap(statusTap());
    await tester.pumpAndSettle();
    await tester.tap(find.widgetWithText(ListTile, 'Folder'));
    await tester.pumpAndSettle();
    // The dialog checks it, and `/workspace` stays a choice.
    final inDialog = find.descendant(
      of: find.byType(AlertDialog),
      matching: find.widgetWithText(ListTile, own),
    );
    expect(
      find.descendant(of: inDialog, matching: find.byIcon(Icons.check)),
      findsOneWidget,
    );
    await tester.tap(find.text('/workspace'));
    await tester.pumpAndSettle();
    expect(gateway.calls, contains('setConversationFolder(1, /workspace)'));
    // The choices asked for are this conversation's.
    expect(gateway.calls, contains('folderChoices(1)'));
  });

  for (final (width, start) in [(600.0, '/workspace/…'), (400.0, '…')]) {
    testWidgets('a_long_folder_keeps_its_end_at_${width.round()}_wide', (
      tester,
    ) async {
      tester.view.physicalSize = Size(width, 800);
      tester.view.devicePixelRatio = 1;
      addTearDown(tester.view.reset);
      const own = '/workspace/conversations/2026-12-27-1';
      await pumpStatusChat(
        tester,
        FakeGateway()
          ..modelsResult = [haikuModel]
          ..nextFolderChoices = [own, '/workspace'],
        conv: conversation([]),
        state: live(agent: chatAgent(folder: own)),
      );
      String shownIn(Finder within) => tester
          .widget<Text>(
            find.descendant(
              of: within,
              matching: find.byWidgetPredicate(
                (w) => w is Text && w.semanticsLabel == own,
              ),
            ),
          )
          .data!;
      final shortened = allOf(startsWith(start), endsWith('12-27-1'));
      await tester.tap(statusTap());
      await tester.pumpAndSettle();
      await tester.tap(find.widgetWithText(ListTile, 'Folder'));
      await tester.pumpAndSettle();
      expect(shownIn(find.byType(AlertDialog)), shortened);
      expect(tester.takeException(), isNull);
    });
  }

  testWidgets('folder_typed_and_refused_keeps_the_dialog', (tester) async {
    const refused = UiError(
      code: 'invalid',
      message:
          '/inbox is not a folder in /workspace, /files or a shared folder',
    );
    final gateway = FakeGateway()
      ..modelsResult = [haikuModel]
      ..failOnce['setConversationFolder'] = refused;
    await pumpStatusChat(
      tester,
      gateway,
      conv: conversation([]),
      state: live(agent: chatAgent()),
    );
    await tester.tap(statusTap());
    await tester.pumpAndSettle();
    await tester.tap(find.widgetWithText(ListTile, 'Folder'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Other folder…'));
    await tester.pumpAndSettle();
    await tester.enterText(find.byType(TextField).last, '/inbox');
    await tester.tap(find.text('Use folder'));
    await tester.pumpAndSettle();
    expect(find.text(refused.message), findsOneWidget);
    expect(find.byType(AlertDialog), findsOneWidget);
    // A path Rust accepts closes it.
    await tester.enterText(find.byType(TextField).last, '/files/notes');
    await tester.tap(find.text('Use folder'));
    await tester.pumpAndSettle();
    expect(find.byType(AlertDialog), findsNothing);
    expect(gateway.calls, contains('setConversationFolder(1, /files/notes)'));
  });

  testWidgets('stats_line_unknown_usage', (tester) async {
    await pumpStatusChat(
      tester,
      FakeGateway(),
      conv: conversation([]),
      state: live(agent: chatAgent(contextTokens: null)),
    );
    expect(statsText('Claude Haiku 5.5 · thinking off'), findsOneWidget);
  });

  // Fix round 1: no stats reported yet still leaves a way to pick a model.
  testWidgets('choose_model_without_agent', (tester) async {
    final gateway = FakeGateway()..modelsResult = [haikuModel, sonnetModel];
    await pumpStatusChat(tester, gateway, conv: conversation([]));
    expect(statsText('Choose model'), findsOneWidget);
    await tester.tap(statusTap());
    await tester.pumpAndSettle();
    expect(radios(tester).groupValue, isNull);
    // No level is known: the model pick only selects; the level pick sends both.
    await tester.tap(find.text('Claude Sonnet 5.5'));
    await tester.pumpAndSettle();
    expect(gateway.calls, ['models']);
    await tester.tap(find.widgetWithText(ChoiceChip, 'high'));
    await tester.pumpAndSettle();
    expect(gateway.calls, [
      'models',
      'configureConversation(1, claude-sonnet-5-5, high)',
    ]);
    // The picked model's provider goes with it (plan 2g Task 7).
    expect(gateway.lastProvider, 'anthropic');
  });

  // Fix round 1: one pick at a time, so a stale revert cannot undo a later pick.
  testWidgets('picker_disabled_while_applying', (tester) async {
    final gateway = FakeGateway()..modelsResult = [haikuModel, sonnetModel];
    await pumpStatusChat(
      tester,
      gateway,
      conv: conversation([]),
      state: live(agent: chatAgent()),
    );
    await tester.tap(statusTap());
    await tester.pumpAndSettle();
    final hold = gateway.hold = Completer<void>();
    await tester.tap(find.text('Claude Sonnet 5.5'));
    await tester.pump();
    expect(
      tester
          .widget<ChoiceChip>(find.widgetWithText(ChoiceChip, 'high'))
          .onSelected,
      isNull,
    );
    expect(
      tester
          .widget<RadioListTile<ModelKey>>(
            find.widgetWithText(RadioListTile<ModelKey>, 'Claude Haiku 5.5'),
          )
          .enabled,
      isFalse,
    );
    hold.complete();
    gateway.hold = null;
    await tester.pumpAndSettle();
    expect(
      tester
          .widget<ChoiceChip>(find.widgetWithText(ChoiceChip, 'high'))
          .onSelected,
      isNotNull,
    );
  });

  // The status row is one line high: a long model name is cut, not wrapped over more lines.
  testWidgets('stats_line_long_name_is_cut_to_one_line', (tester) async {
    await pumpStatusChat(
      tester,
      FakeGateway(),
      conv: conversation([]),
      state: live(agent: chatAgent(modelName: 'N')),
    );
    final short = tester.getSize(statusRow()).height;
    final name = 'N' * 300;
    await pumpStatusChat(
      tester,
      FakeGateway(),
      conv: conversation([]),
      state: live(agent: chatAgent(modelName: name)),
    );
    expect(tester.takeException(), isNull);
    expect(tester.getSize(statusRow()).height, short);
    // Cut, not dropped: the text is still there inside the frame.
    expect(
      find.descendant(
        of: statusRow(),
        matching: find.textContaining(name, findRichText: true),
      ),
      findsOneWidget,
    );
  });

  testWidgets('stats_line_long_name_stays_bounded', (tester) async {
    final name = 'N' * 300;
    await pumpStatusChat(
      tester,
      FakeGateway(),
      conv: conversation([]),
      state: live(agent: chatAgent(modelName: name)),
    );
    expect(tester.takeException(), isNull);
    expect(
      find.descendant(
        of: statusRow(),
        matching: find.textContaining(name, findRichText: true),
      ),
      findsOneWidget,
    );
    expect(
      tester.getSize(statusRow()).height,
      lessThanOrEqualTo(slotSurfaceMaxHeight + 8),
    );
  });

  testWidgets('picker_lists_models_and_levels', (tester) async {
    final gateway = FakeGateway()..modelsResult = [haikuModel, sonnetModel];
    await pumpStatusChat(
      tester,
      gateway,
      conv: conversation([]),
      state: live(agent: chatAgent()),
    );
    await tester.tap(statusTap());
    await tester.pumpAndSettle();
    expect(find.text('Choose model'), findsOneWidget);
    expect(find.text('Thinking'), findsOneWidget);
    expect(find.text('Claude Haiku 5.5'), findsOneWidget);
    expect(find.text('Claude Sonnet 5.5'), findsOneWidget);
    expect(radios(tester).groupValue, (
      provider: 'anthropic',
      id: 'claude-haiku-5-5',
    ));
    expect(find.widgetWithText(ChoiceChip, 'off'), findsOneWidget);

    await tester.tap(find.text('Claude Sonnet 5.5'));
    await tester.pumpAndSettle();
    // The current level goes as it is; Rust clamps it to Sonnet's (preflight Q13).
    expect(
      gateway.calls,
      contains('configureConversation(1, claude-sonnet-5-5, off)'),
    );
    expect(find.widgetWithText(ChoiceChip, 'off'), findsNothing);
    expect(find.widgetWithText(ChoiceChip, 'xhigh'), findsOneWidget);

    await tester.tap(find.widgetWithText(ChoiceChip, 'high'));
    await tester.pumpAndSettle();
    expect(
      gateway.calls.last,
      'configureConversation(1, claude-sonnet-5-5, high)',
    );
    expect(
      tester
          .widget<ChoiceChip>(find.widgetWithText(ChoiceChip, 'high'))
          .selected,
      isTrue,
    );
  });

  testWidgets('picker_refusal_shows_message', (tester) async {
    final gateway = FakeGateway()
      ..modelsResult = [haikuModel, sonnetModel]
      ..failOn['configureConversation'] = const UiError(
        code: 'invalid',
        message: 'unknown model x',
      );
    await pumpStatusChat(
      tester,
      gateway,
      conv: conversation([]),
      state: live(agent: chatAgent()),
    );
    await tester.tap(statusTap());
    await tester.pumpAndSettle();
    await tester.tap(find.text('Claude Sonnet 5.5'));
    await tester.pumpAndSettle();
    // In the sheet itself: a snackbar would sit under it.
    expect(
      find.descendant(
        of: find.byType(BottomSheet),
        matching: find.text('unknown model x'),
      ),
      findsOneWidget,
    );
    // The selection goes back to the model the conversation has.
    expect(radios(tester).groupValue, (
      provider: 'anthropic',
      id: 'claude-haiku-5-5',
    ));
  });

  testWidgets('picker_flags_unlisted_model', (tester) async {
    final gateway = FakeGateway()..modelsResult = [haikuModel, sonnetModel];
    await pumpStatusChat(
      tester,
      gateway,
      conv: conversation([]),
      state: live(
        agent: chatAgent(
          modelId: 'claude-gone',
          modelName: 'claude-gone',
          contextWindow: null,
        ),
      ),
    );
    expect(statsText('claude-gone · thinking off · 12.3k'), findsOneWidget);
    await tester.tap(statusTap());
    await tester.pumpAndSettle();
    expect(find.text('This model is no longer available'), findsOneWidget);
    expect(radios(tester).groupValue, isNull);
  });

  // Owner: never fall back silently. A refused New conversation (the default model is gone)
  // opens the required picker; the pick becomes the Settings default, then it is created.
  testWidgets('new_conversation_model_unavailable_requires_pick', (
    tester,
  ) async {
    const reason = 'The default model is no longer available; choose another';
    final gateway = FakeGateway()
      ..modelsResult = [haikuModel, sonnetModel]
      ..failOnce['newConversation'] = const UiError(
        code: 'model_unavailable',
        message: reason,
      );
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: FakeHost()));
    await openDrawer(tester);
    await tester.tap(inDrawer('New conversation'));
    await tester.pumpAndSettle();
    expect(find.text(reason), findsOneWidget);
    final cont = find.widgetWithText(FilledButton, 'Continue');
    expect(tester.widget<FilledButton>(cont).onPressed, isNull);
    await tester.tap(find.text('Claude Sonnet 5.5'));
    await tester.pumpAndSettle();
    // Nothing is set until Continue; a level must be picked too.
    expect(gateway.calls, ['newConversation', 'models']);
    expect(tester.widget<FilledButton>(cont).onPressed, isNull);
    await tester.tap(find.widgetWithText(ChoiceChip, 'high'));
    await tester.pumpAndSettle();
    await tester.tap(cont);
    await tester.pumpAndSettle();
    expect(gateway.calls, [
      'newConversation',
      'models',
      'setDefaultAgent(claude-sonnet-5-5, high)',
      'newConversation',
    ]);
    expect(find.text('Continue'), findsNothing);
    expect(find.byType(NavigationDrawer), findsNothing);
    expect(appBarText('Chat'), findsOneWidget);
  });

  testWidgets('required_pick_cancelled_shows_reason', (tester) async {
    final gateway = FakeGateway()
      ..modelsResult = [haikuModel, sonnetModel]
      ..failOn['newConversation'] = _gone;
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: FakeHost()));
    await openDrawer(tester);
    await tester.tap(inDrawer('New conversation'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Cancel'));
    await tester.pumpAndSettle();
    expect(gateway.calls, ['newConversation', 'models']);
    expect(find.text('Continue'), findsNothing);
    // The reason stays visible in the snackbar.
    expect(find.text(_gone.message), findsOneWidget);
    expect(appBarText('Home'), findsOneWidget);
  });

  // A regression pin (F18): the picker shows any `model_unavailable` text, so the sign-in
  // reason Rust words needs no code of its own.
  testWidgets('sign_in_again_reason', (tester) async {
    const reason = UiError(
      code: 'model_unavailable',
      message: "This conversation's provider needs you to sign in again.",
    );
    final gateway = FakeGateway()
      ..current = const UiStatus(status: 'running', service: true)
      ..modelsResult = [haikuModel, sonnetModel]
      ..failOnce['submit'] = reason;
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: FakeHost()));
    gateway.conversationController.add(conversation([], conversationId: '1'));
    await tester.pump();
    await tester.enterText(find.byType(TextField), 'hello');
    await tester.tap(find.byTooltip('Send'));
    await tester.pumpAndSettle();
    expect(find.text(reason.message), findsOneWidget);
    expect(find.text('Continue'), findsOneWidget);
  });

  testWidgets('submit_model_unavailable_requires_pick', (tester) async {
    final gateway = FakeGateway()
      ..current = const UiStatus(status: 'running', service: true)
      ..modelsResult = [haikuModel, sonnetModel]
      ..failOnce['submit'] = _gone;
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: FakeHost()));
    gateway.conversationController.add(conversation([], conversationId: '1'));
    await tester.pump();
    gateway.calls.clear();
    await tester.enterText(find.byType(TextField), 'hello');
    await tester.tap(find.byTooltip('Send'));
    await tester.pumpAndSettle();
    expect(find.text(_gone.message), findsOneWidget);
    await tester.tap(find.text('Claude Haiku 5.5'));
    await tester.pump();
    await tester.tap(find.widgetWithText(ChoiceChip, 'low'));
    await tester.pump();
    await tester.tap(find.widgetWithText(FilledButton, 'Continue'));
    await tester.pumpAndSettle();
    expect(gateway.calls, [
      'submit(hello)',
      'models',
      // Whether a default is stored: it is, so no `Also make this the default` switch.
      'defaultAgent',
      'configureConversation(1, claude-haiku-5-5, low)',
      'submit(hello)',
    ]);
    final field = tester.widget<TextField>(find.byType(TextField));
    expect(field.controller!.text, isEmpty);
  });

  testWidgets('retry_model_unavailable_requires_pick', (tester) async {
    final gateway = FakeGateway()
      ..modelsResult = [haikuModel, sonnetModel]
      ..failOnce['retryConversation'] = _gone;
    await pumpStatusChat(
      tester,
      gateway,
      conv: conversation([]),
      state: live(failure: 'model_error: boom'),
    );
    await tester.tap(find.widgetWithText(OutlinedButton, 'Retry'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Claude Sonnet 5.5'));
    await tester.pump();
    await tester.tap(find.widgetWithText(ChoiceChip, 'medium'));
    await tester.pump();
    await tester.tap(find.widgetWithText(FilledButton, 'Continue'));
    await tester.pumpAndSettle();
    expect(gateway.calls, [
      'retryConversation(1)',
      'models',
      'defaultAgent',
      'configureConversation(1, claude-sonnet-5-5, medium)',
      'retryConversation(1)',
    ]);
  });

  // Plan 2g Task 14: the sheet groups the models by provider, in models() order; the header
  // and the `Custom` badge are Rust text (outside the frame), the rows runtime text (inside).
  testWidgets('groups_with_headers_and_custom_badge', (tester) async {
    final gateway = FakeGateway()
      ..modelsResult = [
        haikuModel,
        sonnetModel,
        model('custom-ollama', 'ollama', 'qwen:7b', badge: 'Custom'),
      ];
    // Tall enough that the lazy list builds every row under the Folder row.
    tester.view.physicalSize = const Size(800, 1600);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    await pumpStatusChat(
      tester,
      gateway,
      conv: conversation([]),
      state: live(agent: chatAgent()),
    );
    await tester.tap(statusTap());
    await tester.pumpAndSettle();
    expect(inSheet(find.text('Choose model')), findsOneWidget);
    final anthropic = inSheet(find.text('Anthropic'));
    final ollama = inSheet(find.text('ollama'));
    final badge = inSheet(find.text('Custom'));
    expect(anthropic, findsOneWidget);
    expect(ollama, findsOneWidget);
    expect(badge, findsOneWidget);
    expect(framed(anthropic), isFalse);
    expect(framed(ollama), isFalse);
    expect(framed(badge), isFalse);
    final haiku = inSheet(find.text('Claude Haiku 5.5'));
    final qwen = inSheet(find.text('qwen:7b'));
    expect(framed(haiku), isTrue);
    expect(framed(qwen), isTrue);
    // The context window goes with the row, inside the frame too.
    expect(framed(inSheet(find.text('128k'))), isTrue);
    // In models() order: Anthropic's header, its rows, then ollama's header and its row.
    double y(Finder f) => tester.getTopLeft(f).dy;
    expect(y(anthropic), lessThan(y(haiku)));
    expect(y(inSheet(find.text('Claude Sonnet 5.5'))), lessThan(y(ollama)));
    expect(y(ollama), lessThan(y(qwen)));
    expect(inSheet(find.byType(ListView)), findsOneWidget);
  });

  // An extension names its provider, so the header carries the `Extension` badge (Rust text,
  // outside the frame): an extension that calls itself `OpenAI` does not pass for it.
  testWidgets('extension_provider_header_carries_the_extension_badge', (
    tester,
  ) async {
    final gateway = FakeGateway()
      ..modelsResult = [
        haikuModel,
        model('ext-fake', 'OpenAI', 'm1', badge: 'Extension'),
      ];
    await pumpStatusChat(
      tester,
      gateway,
      conv: conversation([]),
      state: live(agent: chatAgent()),
    );
    await tester.tap(statusTap());
    await tester.pumpAndSettle();
    final badge = inSheet(find.text('Extension'));
    expect(inSheet(find.text('OpenAI')), findsOneWidget);
    expect(badge, findsOneWidget);
    expect(framed(badge), isFalse);
    // The built-in's header has no badge.
    expect(inSheet(find.text('Anthropic')), findsOneWidget);
  });

  testWidgets('search_matches_name_id_and_provider', (tester) async {
    final gateway = FakeGateway()
      ..modelsResult = [
        haikuModel,
        sonnetModel,
        model('custom-local', 'Local-AI', 'qwen:7b', badge: 'Custom'),
        model('openrouter', 'Router', 'gpt-x', name: 'GPT Ten'),
      ];
    await pumpStatusChat(
      tester,
      gateway,
      conv: conversation([]),
      state: live(agent: chatAgent()),
    );
    await tester.tap(statusTap());
    await tester.pumpAndSettle();
    final search = inSheet(find.widgetWithText(TextField, 'Search models'));
    expect(search, findsOneWidget);
    Future<void> type(String q) async {
      await tester.enterText(search, q);
      await tester.pumpAndSettle();
    }

    // A model by id (its name differs).
    await type('gpt-x');
    expect(inSheet(find.text('GPT Ten')), findsOneWidget);
    expect(inSheet(find.text('Router')), findsOneWidget);
    expect(inSheet(find.text('Claude Haiku 5.5')), findsNothing);
    expect(inSheet(find.text('qwen:7b')), findsNothing);
    // A custom provider by its name.
    await type('local');
    expect(inSheet(find.text('qwen:7b')), findsOneWidget);
    expect(inSheet(find.text('Local-AI')), findsOneWidget);
    expect(inSheet(find.text('GPT Ten')), findsNothing);
    expect(inSheet(find.text('Anthropic')), findsNothing);
    // A model name typed in upper case.
    await type('CLAUDE SONNET');
    expect(inSheet(find.text('Claude Sonnet 5.5')), findsOneWidget);
    expect(inSheet(find.text('Claude Haiku 5.5')), findsNothing);
    expect(inSheet(find.text('Anthropic')), findsOneWidget);
  });

  testWidgets('no_match_text', (tester) async {
    final gateway = FakeGateway()..modelsResult = [haikuModel, sonnetModel];
    await pumpStatusChat(
      tester,
      gateway,
      conv: conversation([]),
      state: live(agent: chatAgent()),
    );
    await tester.tap(statusTap());
    await tester.pumpAndSettle();
    await tester.enterText(
      inSheet(find.widgetWithText(TextField, 'Search models')),
      'zzz',
    );
    await tester.pumpAndSettle();
    expect(inSheet(find.text('No models match')), findsOneWidget);
    expect(inSheet(find.text('Claude Haiku 5.5')), findsNothing);
  });

  testWidgets('empty_state_opens_providers', (tester) async {
    final gateway = FakeGateway();
    await pumpStatusChat(
      tester,
      gateway,
      conv: conversation([]),
      state: live(agent: chatAgent()),
    );
    await tester.tap(statusTap());
    await tester.pumpAndSettle();
    expect(
      inSheet(find.text('No models yet. Add a provider to choose one.')),
      findsOneWidget,
    );
    await tester.tap(
      inSheet(find.widgetWithText(FilledButton, 'Open Providers')),
    );
    await tester.pumpAndSettle();
    expect(find.byType(ProvidersPage), findsOneWidget);
  });

  testWidgets('required_picker_with_no_models_says_only_that', (tester) async {
    final gateway = FakeGateway();
    await tester.pumpWidget(
      MaterialApp(
        home: Builder(
          builder: (context) => TextButton(
            onPressed: () => pickUnavailableModel(
              context,
              gateway,
              _noDefault,
              conversationId: null,
              host: FakeHost(),
            ),
            child: const Text('pick'),
          ),
        ),
      ),
    );
    await tester.tap(find.text('pick'));
    await tester.pumpAndSettle();
    expect(
      inSheet(find.text('No models yet. Add a provider to choose one.')),
      findsOneWidget,
    );
    expect(inSheet(find.text(_noDefault.message)), findsNothing);
    expect(inSheet(find.byType(SwitchListTile)), findsNothing);
    expect(inSheet(find.text('Continue')), findsNothing);
    expect(inSheet(find.text('Open Providers')), findsOneWidget);
    expect(inSheet(find.text('Cancel')), findsOneWidget);
  });

  // The list is lazy and opens scrolled to the selected row.
  testWidgets('selected_row_visible_on_open', (tester) async {
    final gateway = FakeGateway()
      ..modelsResult = [
        for (var i = 0; i < 200; i++)
          model('anthropic', 'Anthropic', 'm$i', name: 'Model $i'),
      ];
    await pumpStatusChat(
      tester,
      gateway,
      conv: conversation([]),
      state: live(
        agent: chatAgent(modelId: 'm150', modelName: 'Model 150'),
      ),
    );
    await tester.tap(statusTap());
    await tester.pumpAndSettle();
    final row = inSheet(find.text('Model 150'));
    expect(row, findsOneWidget);
    final list = tester.getRect(inSheet(find.byType(ListView)));
    final rect = tester.getRect(row);
    expect(list.top, lessThanOrEqualTo(rect.top));
    expect(list.bottom, greaterThanOrEqualTo(rect.bottom));
    // Lazy: the first rows are not built.
    expect(inSheet(find.text('Model 0')), findsNothing);
    expect(radios(tester).groupValue, (provider: 'anthropic', id: 'm150'));
  });

  // A row is (provider, id): the same id under two providers stays two rows, and the pick
  // sends the provider of the row tapped, not the first that lists the id.
  testWidgets('same_id_two_providers_distinct', (tester) async {
    final gateway = FakeGateway()
      ..modelsResult = [
        model('custom-b', 'b', 'gpt-x', name: 'GPT X', badge: 'Custom'),
        model('custom-a', 'a', 'gpt-x', name: 'GPT X', badge: 'Custom'),
      ];
    await pumpStatusChat(
      tester,
      gateway,
      conv: conversation([]),
      state: live(agent: chatAgent()),
    );
    await tester.tap(statusTap());
    await tester.pumpAndSettle();
    final rows = inSheet(find.text('GPT X'));
    expect(rows, findsNWidgets(2));
    // custom-a's row is the second (its group follows custom-b's).
    await tester.tap(rows.at(1));
    await tester.pumpAndSettle();
    expect(gateway.calls.last, 'configureConversation(1, gpt-x, off)');
    expect(gateway.lastProvider, 'custom-a');
    expect(radios(tester).groupValue, (provider: 'custom-a', id: 'gpt-x'));
    final tiles = tester.widgetList<RadioListTile<ModelKey>>(
      inSheet(find.byType(RadioListTile<ModelKey>)),
    );
    expect([for (final t in tiles) t.value.provider], ['custom-b', 'custom-a']);
  });

  testWidgets('required_picker_is_required', (tester) async {
    final gateway = FakeGateway()
      ..modelsResult = [haikuModel, sonnetModel]
      ..failOn['newConversation'] = _noDefault;
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: FakeHost()));
    await openDrawer(tester);
    await tester.tap(inDrawer('New conversation'));
    await tester.pumpAndSettle();
    expect(inSheet(find.text(_noDefault.message)), findsOneWidget);
    final cont = inSheet(find.widgetWithText(FilledButton, 'Continue'));
    expect(tester.widget<FilledButton>(cont).onPressed, isNull);
    // A tap outside does not close it.
    await tester.tapAt(const Offset(400, 10));
    await tester.pumpAndSettle();
    expect(find.byType(BottomSheet), findsOneWidget);
    // Continue waits for a row (and its level).
    await tester.tap(inSheet(find.text('Claude Haiku 5.5')));
    await tester.pumpAndSettle();
    expect(tester.widget<FilledButton>(cont).onPressed, isNull);
    await tester.tap(find.widgetWithText(ChoiceChip, 'low'));
    await tester.pumpAndSettle();
    expect(tester.widget<FilledButton>(cont).onPressed, isNotNull);
    // Back closes it without a pick.
    await tester.binding.handlePopRoute();
    await tester.pumpAndSettle();
    expect(find.byType(BottomSheet), findsNothing);
    expect(gateway.calls, ['newConversation', 'models']);
    expect(find.text(_noDefault.message), findsOneWidget);
  });

  testWidgets('no_default_switch_on_sets_default', (tester) async {
    final gateway = FakeGateway()
      ..modelsResult = [haikuModel, sonnetModel]
      ..failOnce['newConversation'] = _noDefault;
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: FakeHost()));
    await openDrawer(tester);
    await tester.tap(inDrawer('New conversation'));
    await tester.pumpAndSettle();
    final toggle = inSheet(
      find.widgetWithText(SwitchListTile, 'Also make this the default'),
    );
    expect(tester.widget<SwitchListTile>(toggle).value, isTrue);
    await tester.tap(inSheet(find.text('Claude Sonnet 5.5')));
    await tester.pumpAndSettle();
    await tester.tap(find.widgetWithText(ChoiceChip, 'high'));
    await tester.pumpAndSettle();
    await tester.tap(inSheet(find.widgetWithText(FilledButton, 'Continue')));
    await tester.pumpAndSettle();
    expect(gateway.calls, [
      'newConversation',
      'models',
      'setDefaultAgent(claude-sonnet-5-5, high)',
      'newConversation',
    ]);
    expect(gateway.lastProvider, 'anthropic');
    // The retry starts from the default just stored.
    expect(gateway.lastNewConversationAgent, isNull);
    expect(appBarText('Chat'), findsOneWidget);
  });

  testWidgets('no_default_switch_off_starts_with_choice', (tester) async {
    final gateway = FakeGateway()
      ..modelsResult = [
        haikuModel,
        model('custom-a', 'a', 'gpt-x', name: 'GPT X', badge: 'Custom'),
      ]
      ..failOnce['newConversation'] = _noDefault;
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: FakeHost()));
    await openDrawer(tester);
    await tester.tap(inDrawer('New conversation'));
    await tester.pumpAndSettle();
    await tester.tap(
      inSheet(
        find.widgetWithText(SwitchListTile, 'Also make this the default'),
      ),
    );
    await tester.pumpAndSettle();
    // The test screen is short: the list shows its second group once scrolled.
    await tester.ensureVisible(inSheet(find.text('GPT X')));
    await tester.pumpAndSettle();
    await tester.tap(inSheet(find.text('GPT X')));
    await tester.pumpAndSettle();
    await tester.tap(find.widgetWithText(ChoiceChip, 'high'));
    await tester.pumpAndSettle();
    await tester.tap(inSheet(find.widgetWithText(FilledButton, 'Continue')));
    await tester.pumpAndSettle();
    expect(gateway.calls, ['newConversation', 'models', 'newConversation']);
    expect(
      gateway.lastNewConversationAgent,
      const UiAgentChoice(
        provider: 'custom-a',
        modelId: 'gpt-x',
        thinkingLevel: 'high',
        available: true,
      ),
    );
    expect(appBarText('Chat'), findsOneWidget);
  });

  testWidgets('existing_conversation_continue_configures', (tester) async {
    final gateway = FakeGateway()
      ..current = const UiStatus(status: 'running', service: true)
      ..modelsResult = [
        haikuModel,
        model('custom-a', 'a', 'gpt-x', name: 'GPT X', badge: 'Custom'),
      ]
      ..failOnce['submit'] = _gone;
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: FakeHost()));
    gateway.conversationController.add(conversation([], conversationId: '1'));
    await tester.pump();
    gateway.calls.clear();
    await tester.enterText(find.byType(TextField), 'hello');
    await tester.tap(find.byTooltip('Send'));
    await tester.pumpAndSettle();
    // A default is stored: the pick is this conversation's only.
    expect(
      find.widgetWithText(SwitchListTile, 'Also make this the default'),
      findsNothing,
    );
    await tester.tap(inSheet(find.text('GPT X')));
    await tester.pumpAndSettle();
    await tester.tap(find.widgetWithText(ChoiceChip, 'high'));
    await tester.pumpAndSettle();
    await tester.tap(inSheet(find.widgetWithText(FilledButton, 'Continue')));
    await tester.pumpAndSettle();
    expect(gateway.calls, [
      'submit(hello)',
      'models',
      'defaultAgent',
      'configureConversation(1, gpt-x, high)',
      'submit(hello)',
    ]);
    expect(gateway.lastProvider, 'custom-a');
  });

  // A conversation's first send with no default stored (J1): the switch is offered there
  // too, so one pick sets the conversation's model and the default.
  testWidgets('existing_conversation_no_default_offers_switch', (tester) async {
    final gateway = FakeGateway()
      ..current = const UiStatus(status: 'running', service: true)
      ..modelsResult = [haikuModel, sonnetModel]
      ..nextDefaultAgent = _unset
      ..failOnce['submit'] = _noDefault;
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: FakeHost()));
    gateway.conversationController.add(conversation([], conversationId: '1'));
    await tester.pump();
    gateway.calls.clear();
    await tester.enterText(find.byType(TextField), 'hello');
    await tester.tap(find.byTooltip('Send'));
    await tester.pumpAndSettle();
    final toggle = inSheet(
      find.widgetWithText(SwitchListTile, 'Also make this the default'),
    );
    expect(tester.widget<SwitchListTile>(toggle).value, isTrue);
    await tester.tap(inSheet(find.text('Claude Sonnet 5.5')));
    await tester.pumpAndSettle();
    await tester.tap(find.widgetWithText(ChoiceChip, 'high'));
    await tester.pumpAndSettle();
    await tester.tap(inSheet(find.widgetWithText(FilledButton, 'Continue')));
    await tester.pumpAndSettle();
    expect(gateway.calls, [
      'submit(hello)',
      'models',
      'defaultAgent',
      'configureConversation(1, claude-sonnet-5-5, high)',
      'setDefaultAgent(claude-sonnet-5-5, high)',
      'submit(hello)',
    ]);
  });

  // First run (C5, J1): no default, so Rust shows no conversation. A send from Chat starts one
  // through the required picker (switch on), then sends to it.
  testWidgets('no_conversation_send_starts_one_with_pick', (tester) async {
    final gateway = FakeGateway()
      ..current = const UiStatus(status: 'running', service: true)
      ..modelsResult = [haikuModel, sonnetModel]
      ..failOnce['newConversation'] = _noDefault;
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: FakeHost()));
    gateway.conversationController.add(conversation([], conversationId: ''));
    await tester.pump();
    gateway.calls.clear();
    await tester.enterText(find.byType(TextField), 'hello');
    await tester.tap(find.byTooltip('Send'));
    await tester.pumpAndSettle();
    expect(inSheet(find.text(_noDefault.message)), findsOneWidget);
    final toggle = inSheet(
      find.widgetWithText(SwitchListTile, 'Also make this the default'),
    );
    expect(tester.widget<SwitchListTile>(toggle).value, isTrue);
    await tester.tap(inSheet(find.text('Claude Sonnet 5.5')));
    await tester.pumpAndSettle();
    await tester.tap(find.widgetWithText(ChoiceChip, 'high'));
    await tester.pumpAndSettle();
    await tester.tap(inSheet(find.widgetWithText(FilledButton, 'Continue')));
    await tester.pumpAndSettle();
    expect(gateway.calls, [
      'newConversation',
      'models',
      'setDefaultAgent(claude-sonnet-5-5, high)',
      'newConversation',
      'submit(hello)',
    ]);
    expect(gateway.lastNewConversationAgent, isNull);
  });

  // Cancelling that picker sends nothing and keeps the text in the composer.
  testWidgets('no_conversation_send_cancelled_keeps_text', (tester) async {
    final gateway = FakeGateway()
      ..current = const UiStatus(status: 'running', service: true)
      ..modelsResult = [haikuModel, sonnetModel]
      ..failOn['newConversation'] = _noDefault;
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: FakeHost()));
    gateway.conversationController.add(conversation([], conversationId: ''));
    await tester.pump();
    gateway.calls.clear();
    await tester.enterText(find.byType(TextField), 'hello');
    await tester.tap(find.byTooltip('Send'));
    await tester.pumpAndSettle();
    await tester.binding.handlePopRoute();
    await tester.pumpAndSettle();
    expect(find.byType(BottomSheet), findsNothing);
    expect(gateway.calls, ['newConversation', 'models']);
    expect(find.widgetWithText(TextField, 'hello'), findsOneWidget);
  });

  // With the chat list full, a send that would start a chat sends nothing, says why and keeps
  // the text.
  testWidgets('no_conversation_send_with_a_full_list_keeps_text', (
    tester,
  ) async {
    const full =
        "The chat list is full, so a new chat can't be started. Your existing "
        'chats still work.';
    final gateway = FakeGateway()
      ..current = const UiStatus(status: 'running', service: true)
      ..failOn['newConversation'] = const UiError(code: 'limit', message: full);
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: FakeHost()));
    gateway.conversationController.add(conversation([], conversationId: ''));
    await tester.pump();
    gateway.calls.clear();
    await tester.enterText(find.byType(TextField), 'hello');
    await tester.tap(find.byTooltip('Send'));
    await tester.pumpAndSettle();
    expect(find.text(full), findsOneWidget);
    expect(gateway.calls, ['newConversation']);
    expect(find.widgetWithText(TextField, 'hello'), findsOneWidget);
  });

  // The provider's name and the model text are both extension text, in the surface's agent box;
  // the name comes first.
  testWidgets('stats_line_badge', (tester) async {
    await pumpStatusChat(
      tester,
      FakeGateway(),
      conv: conversation([]),
      state: live(agent: chatAgent()),
    );
    final badge = statsText('Anthropic');
    expect(badge, findsOneWidget);
    final text = statsText('Claude Haiku 5.5 · thinking off · 1%');
    expect(framed(badge), isTrue);
    expect(framed(text), isTrue);
    expect(tester.getTopLeft(badge).dx, lessThan(tester.getTopLeft(text).dx));
  });

  testWidgets('status_row_takes_no_height_without_a_segment', (tester) async {
    await pumpChat(
      tester,
      FakeGateway(),
      conv: conversation([]),
      state: live(agent: chatAgent()),
    );
    expect(tester.getSize(statusRow()).height, 0);
    expect(find.text('Choose model'), findsNothing);
  });
}
