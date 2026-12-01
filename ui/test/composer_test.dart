import 'dart:async';

// ignore: deprecated_member_use
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:pidroid/host.dart' show StagedFile;
import 'package:pidroid/shell.dart';
import 'package:pidroid/src/rust/ui/api.dart';

import 'chat_fixtures.dart';
import 'fake_gateway.dart';

/// The composer's text field (the only one on Home).
TextEditingController composerText(WidgetTester tester) =>
    tester.widget<TextField>(find.byType(TextField)).controller!;

/// Rust shows conversation [id] (attachments are imported for it).
void show(FakeGateway gateway, String id) =>
    gateway.conversationController.add(conversation([], conversationId: id));

Future<void> pickFiles(WidgetTester tester) async {
  await tester.tap(find.byTooltip('Attach'));
  await tester.pumpAndSettle();
  await tester.tap(find.text('Files'));
  await tester.pumpAndSettle();
}

void main() {
  testWidgets('failed_turn_does_not_restore', (tester) async {
    final gateway = FakeGateway()
      ..nextSubmit = const UiSubmitResult(
        status: UiSubmitStatus.failed,
        error: 'model_error: Server Busy',
      );
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: FakeHost()));
    await tester.enterText(find.byType(TextField), 'hello');
    await tester.tap(find.byTooltip('Send'));
    await tester.pump();
    expect(gateway.calls, contains('submit(hello)'));
    // Fixed text: the reason is runtime text, shown in the feed's agent box only.
    expect(find.text('The turn failed; see the conversation.'), findsOneWidget);
    expect(find.textContaining('Server Busy'), findsNothing);
    expect(composerText(tester).text, isEmpty);
  });

  testWidgets('refusal_restores', (tester) async {
    final gateway = FakeGateway()
      ..failOn['submit'] = const UiError(
        code: 'not_running',
        message: 'PiDroid is not running.',
      );
    final host = FakeHost()
      ..nextAttachments = [
        StagedFile(name: 'a.txt', path: '/stage/att1', mime: 'text/plain'),
      ];
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: host));
    show(gateway, '2');
    await pickFiles(tester);
    await tester.enterText(find.byType(TextField), 'hello');
    await tester.tap(find.byTooltip('Send'));
    await tester.pump();
    expect(find.text('PiDroid is not running.'), findsOneWidget);
    expect(composerText(tester).text, 'hello');
    expect(find.widgetWithText(InputChip, 'a.txt'), findsOneWidget);
  });

  testWidgets('refusal_keeps_newer_text', (tester) async {
    final gateway = FakeGateway()
      ..hold = Completer<void>()
      ..failWith = const UiError(code: 'not_running', message: 'no');
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: FakeHost()));
    await tester.enterText(find.byType(TextField), 'first');
    await tester.tap(find.byTooltip('Send'));
    await tester.pump();
    await tester.enterText(find.byType(TextField), 'second');
    gateway.hold!.complete();
    await tester.pump();
    expect(composerText(tester).text, 'second');
  });

  testWidgets('text_survives_settings', (tester) async {
    await tester.pumpWidget(
      PidroidApp(gateway: FakeGateway(), host: FakeHost()),
    );
    await tester.enterText(find.byType(TextField), 'half a thought');
    await tester.tap(find.text('Settings'));
    await tester.pump();
    expect(find.byTooltip('Send'), findsNothing);
    await tester.tap(find.text('Home'));
    await tester.pump();
    expect(composerText(tester).text, 'half a thought');
  });

  testWidgets('attachments_sent_and_cleared', (tester) async {
    final gateway = FakeGateway();
    final host = FakeHost()
      ..nextAttachments = [
        StagedFile(name: 'a.txt', path: '/stage/att1', mime: 'text/plain'),
        StagedFile(name: 'b.png', path: '/stage/att2', mime: 'image/png'),
      ];
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: host));
    show(gateway, '2');
    await pickFiles(tester);
    expect(host.calls, contains('pickAttachments(files)'));
    expect(gateway.calls, [
      'importAttachment(attachments, 2, a.txt, /stage/att1)',
      'importAttachment(attachments, 2, b.png, /stage/att2)',
    ]);
    expect(find.byType(InputChip), findsNWidgets(2));
    await tester.enterText(find.byType(TextField), 'look');
    await tester.tap(find.byTooltip('Send'));
    await tester.pump();
    expect(
      gateway.calls,
      contains(
        'submit(look, /inbox/attachments/2/s/a.txt, /inbox/attachments/2/s/b.png)',
      ),
    );
    expect(find.byType(InputChip), findsNothing);
  });

  testWidgets('chip_removes_attachment', (tester) async {
    final gateway = FakeGateway();
    final host = FakeHost()
      ..nextAttachments = [
        StagedFile(name: 'a.txt', path: '/stage/att1', mime: 'text/plain'),
        StagedFile(name: 'b.txt', path: '/stage/att2', mime: 'text/plain'),
      ];
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: host));
    show(gateway, '2');
    await pickFiles(tester);
    await tester.tap(
      find.descendant(
        of: find.widgetWithText(InputChip, 'a.txt'),
        matching: find.byTooltip('Delete'),
      ),
    );
    await tester.pump();
    expect(find.byType(InputChip), findsOneWidget);
    // Attachments alone can be sent.
    await tester.tap(find.byTooltip('Send'));
    await tester.pump();
    expect(gateway.calls, contains('submit(, /inbox/attachments/2/s/b.txt)'));
  });

  // HEIC/AVIF convert on Android (the platform's media service decodes them; owner
  // 2026-11-28), so their chips look like any other: no warning.
  testWidgets('heic_chip_plain', (tester) async {
    final host = FakeHost()
      ..nextAttachments = [
        StagedFile(name: 'IMG_1.HEIC', path: '/stage/att1', mime: 'image/heic'),
      ];
    final gateway = FakeGateway();
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: host));
    show(gateway, '2');
    await tester.tap(find.byTooltip('Attach'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Photos and videos'));
    await tester.pumpAndSettle();
    expect(host.calls, contains('pickAttachments(media)'));
    expect(
      find.descendant(
        of: find.widgetWithText(InputChip, 'IMG_1.HEIC'),
        matching: find.byIcon(Icons.attach_file),
      ),
      findsOneWidget,
    );
    expect(find.byIcon(Icons.warning_amber), findsNothing);
    expect(
      find.textContaining('HEIC'),
      findsOneWidget,
    ); // the chip's own name only
  });

  testWidgets('import_refusal_shows_message', (tester) async {
    final gateway = FakeGateway()
      ..failOn['importAttachment'] = const UiError(
        code: 'invalid',
        message: 'The file is over 64 MiB.',
      );
    final host = FakeHost()
      ..nextAttachments = [
        StagedFile(name: 'big.bin', path: '/stage/att1', mime: 'x/y'),
      ];
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: host));
    show(gateway, '2');
    await pickFiles(tester);
    expect(find.text('The file is over 64 MiB.'), findsOneWidget);
    expect(find.byType(InputChip), findsNothing);
  });

  testWidgets('other_refusal_shows_fixed_text', (tester) async {
    final gateway = FakeGateway()
      ..failOn['submit'] = const UiError(
        code: 'failed',
        message: 'js error: something internal',
      );
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: FakeHost()));
    await tester.enterText(find.byType(TextField), 'hello');
    await tester.tap(find.byTooltip('Send'));
    await tester.pump();
    expect(find.text("Couldn't send that; try again."), findsOneWidget);
    expect(find.textContaining('internal'), findsNothing);
    expect(composerText(tester).text, 'hello');
  });

  testWidgets('at_most_eight_staged', (tester) async {
    final gateway = FakeGateway();
    final host = FakeHost()
      ..nextAttachments = [
        for (var i = 0; i < 6; i++)
          StagedFile(name: 'f$i.txt', path: '/stage/a$i', mime: 'text/plain'),
      ];
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: host));
    show(gateway, '2');
    await pickFiles(tester);
    await pickFiles(tester);
    expect(find.byType(InputChip), findsNWidgets(8));
    expect(
      gateway.calls.where((c) => c.startsWith('importAttachment')).length,
      8,
    );
    expect(find.text('At most 8 attachments per message.'), findsOneWidget);
  });

  // Task 0: attachments belong to the conversation they were imported for.
  testWidgets('attach_needs_a_conversation', (tester) async {
    final gateway = FakeGateway();
    final host = FakeHost()
      ..nextAttachments = [
        StagedFile(name: 'a.txt', path: '/stage/att1', mime: 'text/plain'),
      ];
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: host));
    await pickFiles(tester);
    expect(find.text('Open a conversation first.'), findsOneWidget);
    expect(host.calls, isNot(contains('pickAttachments(files)')));
    expect(gateway.calls, isEmpty);
  });

  testWidgets('staged_dropped_on_switch', (tester) async {
    final gateway = FakeGateway();
    final host = FakeHost()
      ..nextAttachments = [
        StagedFile(name: 'a.txt', path: '/stage/att1', mime: 'text/plain'),
      ];
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: host));
    show(gateway, '7');
    await pickFiles(tester);
    expect(gateway.calls, [
      'importAttachment(attachments, 7, a.txt, /stage/att1)',
    ]);
    expect(find.byType(InputChip), findsOneWidget);
    // The same conversation again keeps it; another drops it.
    show(gateway, '7');
    await tester.pump();
    expect(find.byType(InputChip), findsOneWidget);
    show(gateway, '8');
    await tester.pump();
    expect(find.byType(InputChip), findsNothing);
  });

  // Task 0 review: a request for another conversation drops the staged files at once, before
  // Rust shows it, so a quick send cannot carry them there.
  testWidgets('staged_dropped_on_request', (tester) async {
    final gateway = FakeGateway();
    final host = FakeHost()
      ..nextAttachments = [
        StagedFile(name: 'a.txt', path: '/stage/att1', mime: 'text/plain'),
      ];
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: host));
    show(gateway, '7');
    await pickFiles(tester);
    expect(find.byType(InputChip), findsOneWidget);
    // Opening the one shown keeps them.
    host.routeController.add('chat:7');
    await tester.pump();
    expect(find.byType(InputChip), findsOneWidget);
    host.routeController.add('chat:8');
    await tester.pump();
    expect(gateway.calls, contains('openConversation(8)'));
    expect(find.byType(InputChip), findsNothing);
    // Nothing is imported until Rust shows a conversation again.
    await pickFiles(tester);
    expect(find.text('Open a conversation first.'), findsOneWidget);
    expect(
      gateway.calls.where((c) => c.startsWith('importAttachment')).length,
      1,
    );
  });
  // Plan 2a final fix wave (Task 0 ruling): a requested switch that fails leaves Rust on the
  // conversation shown, so its staged files come back and attaching works again.
  testWidgets('staged_restored_when_open_fails', (tester) async {
    final gateway = FakeGateway()
      ..failOn['openConversation'] = const UiError(
        code: 'invalid',
        message: 'no such conversation',
      );
    final host = FakeHost()
      ..nextAttachments = [
        StagedFile(name: 'a.txt', path: '/stage/att1', mime: 'text/plain'),
      ];
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: host));
    show(gateway, '7');
    await pickFiles(tester);
    expect(find.byType(InputChip), findsOneWidget);
    host.routeController.add('chat:8');
    await tester.pumpAndSettle();
    expect(gateway.calls, contains('openConversation(8)'));
    expect(find.byType(InputChip), findsOneWidget);
    // Still conversation 7's: a second file is imported for it.
    await pickFiles(tester);
    expect(
      gateway.calls.where((c) => c.startsWith('importAttachment')).toList(),
      [
        'importAttachment(attachments, 7, a.txt, /stage/att1)',
        'importAttachment(attachments, 7, a.txt, /stage/att1)',
      ],
    );
  });

  testWidgets('staged_restored_when_new_conversation_fails', (tester) async {
    final gateway = FakeGateway()
      ..failOn['newConversation'] = const UiError(
        code: 'failed',
        message: 'no new conversation',
      );
    final host = FakeHost()
      ..nextAttachments = [
        StagedFile(name: 'a.txt', path: '/stage/att1', mime: 'text/plain'),
      ];
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: host));
    gateway.pushStatus(const UiStatus(status: 'running', service: true));
    show(gateway, '7');
    host.routeController.add('chat:7');
    await tester.pumpAndSettle();
    await pickFiles(tester);
    expect(find.byType(InputChip), findsOneWidget);
    await tester.tap(find.byType(BackButton));
    await tester.pumpAndSettle();
    await tester.tap(find.text('New conversation'));
    await tester.pumpAndSettle();
    expect(gateway.calls, contains('newConversation'));
    expect(find.text('no new conversation'), findsOneWidget);
    // Back on conversation 7 (still the one Rust shows): its file is staged again.
    host.routeController.add('chat:7');
    await tester.pumpAndSettle();
    expect(find.byType(InputChip), findsOneWidget);
  });
}
