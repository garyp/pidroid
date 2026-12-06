import 'dart:async';

// ignore: deprecated_member_use
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:pidroid/agent_frame.dart';
import 'package:pidroid/conversation/model_picker.dart';
import 'package:pidroid/shell.dart';
import 'package:pidroid/trusted/notice_card.dart' show retryFailure;
import 'package:pidroid/src/rust/ui/api.dart';

import 'chat_fixtures.dart';
import 'conversation_test.dart' show pumpChat;
import 'drawer_helpers.dart';
import 'fake_gateway.dart';

const _gone = UiError(
  code: 'model_unavailable',
  message: "This conversation's model is no longer available; choose another",
);

/// The stats line's text (one `Text` in the agent box).
Finder statsText(String text) =>
    find.descendant(of: find.byType(ChatStatsLine), matching: find.text(text));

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
    await pumpChat(
      tester,
      FakeGateway(),
      conv: conversation([]),
      state: live(agent: chatAgent()),
    );
    expect(
      statsText('Claude Haiku 5.5 · thinking off · 12.3k / 1M'),
      findsOneWidget,
    );
    // Runtime-reported: inside the agent box (preflight Q12).
    expect(
      find.ancestor(
        of: statsText('Claude Haiku 5.5 · thinking off · 12.3k / 1M'),
        matching: find.byType(AgentContentFrame),
      ),
      findsOneWidget,
    );
  });

  testWidgets('stats_line_unknown_usage', (tester) async {
    await pumpChat(
      tester,
      FakeGateway(),
      conv: conversation([]),
      state: live(agent: chatAgent(contextTokens: null)),
    );
    expect(
      statsText('Claude Haiku 5.5 · thinking off · – / 1M'),
      findsOneWidget,
    );
  });

  // Fix round 1: no stats reported yet still leaves a way to pick a model.
  testWidgets('choose_model_without_agent', (tester) async {
    final gateway = FakeGateway()..modelsResult = [haikuModel, sonnetModel];
    await pumpChat(tester, gateway, conv: conversation([]));
    await tester.tap(find.widgetWithText(ActionChip, 'Choose model'));
    await tester.pumpAndSettle();
    expect(
      tester
          .widget<RadioGroup<String>>(find.byType(RadioGroup<String>))
          .groupValue,
      isNull,
    );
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
    await pumpChat(
      tester,
      gateway,
      conv: conversation([]),
      state: live(agent: chatAgent()),
    );
    await tester.tap(find.byType(ChatStatsLine));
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
          .widget<RadioListTile<String>>(
            find.widgetWithText(RadioListTile<String>, 'Claude Haiku 5.5'),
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

  testWidgets('stats_line_one_line', (tester) async {
    final name = 'N' * 300;
    await pumpChat(
      tester,
      FakeGateway(),
      conv: conversation([]),
      state: live(agent: chatAgent(modelName: name)),
    );
    final texts = tester.widgetList<Text>(
      find.descendant(
        of: find.byType(ChatStatsLine),
        matching: find.byType(Text),
      ),
    );
    expect(texts, hasLength(1));
    expect(texts.single.maxLines, 1);
    expect(texts.single.overflow, TextOverflow.ellipsis);
    expect(texts.single.data, startsWith(name));
    expect(tester.takeException(), isNull);
  });

  testWidgets('picker_lists_models_and_levels', (tester) async {
    final gateway = FakeGateway()..modelsResult = [haikuModel, sonnetModel];
    await pumpChat(
      tester,
      gateway,
      conv: conversation([]),
      state: live(agent: chatAgent()),
    );
    await tester.tap(find.byType(ChatStatsLine));
    await tester.pumpAndSettle();
    expect(find.text('Model'), findsOneWidget);
    expect(find.text('Thinking'), findsOneWidget);
    expect(find.text('Claude Haiku 5.5'), findsOneWidget);
    expect(find.text('Claude Sonnet 5.5'), findsOneWidget);
    expect(
      tester
          .widget<RadioGroup<String>>(find.byType(RadioGroup<String>))
          .groupValue,
      'claude-haiku-5-5',
    );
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
    await pumpChat(
      tester,
      gateway,
      conv: conversation([]),
      state: live(agent: chatAgent()),
    );
    await tester.tap(find.byType(ChatStatsLine));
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
    expect(
      tester
          .widget<RadioGroup<String>>(find.byType(RadioGroup<String>))
          .groupValue,
      'claude-haiku-5-5',
    );
  });

  testWidgets('picker_flags_unlisted_model', (tester) async {
    final gateway = FakeGateway()..modelsResult = [haikuModel, sonnetModel];
    await pumpChat(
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
    expect(statsText('claude-gone · thinking off · 12.3k / –'), findsOneWidget);
    await tester.tap(find.byType(ChatStatsLine));
    await tester.pumpAndSettle();
    expect(find.text('This model is no longer available'), findsOneWidget);
    expect(
      tester
          .widget<RadioGroup<String>>(find.byType(RadioGroup<String>))
          .groupValue,
      isNull,
    );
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
    await pumpChat(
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
      'configureConversation(1, claude-sonnet-5-5, medium)',
      'retryConversation(1)',
    ]);
  });
}
