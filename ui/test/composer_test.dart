import 'dart:async';

import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:pidroid/agent_frame.dart';
import 'package:pidroid/composer.dart';
import 'package:pidroid/conversation/conversation_page.dart';
import 'package:pidroid/host.dart' show StagedFile;
import 'package:pidroid/shell.dart';
import 'package:pidroid/src/rust/ui/api.dart';
import 'package:pidroid/src/rust/ui/api/types.dart';

import 'chat_fixtures.dart';
import 'drawer_helpers.dart';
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

/// A Settings → Skills row in [state] (`on`, `needs_review`, …).
UiSkill skill(String name, {String state = 'on', String source = 'user'}) =>
    UiSkill(
      key: source == 'builtin' ? 'builtin/$name' : 'user/$name',
      name: name,
      description: 'About $name.',
      source: source,
      sourceText: source == 'builtin' ? 'Built in' : 'Your skill',
      state: state,
      stateText: state,
      diagnostics: const [],
      scripts: 0,
    );

/// The composer's skill chip, if shown.
Finder skillChip(String name) => find.widgetWithText(InputChip, 'Skill: $name');

/// A prompt template row as `promptTemplates()` lists it.
UiTemplate template(String name, {String? hint}) => UiTemplate(
  name: name,
  description: 'About the $name prompt.',
  argumentHint: hint,
);

/// The composer's prompt chip, if shown.
Finder promptChip(String name) =>
    find.widgetWithText(InputChip, 'Prompt: $name');

/// The composer field's hint text.
String? fieldHint(WidgetTester tester) =>
    tester.widget<TextField>(find.byType(TextField)).decoration!.hintText;

/// Opens the composer's `/` sheet and lets it load.
Future<void> openSlashSheet(WidgetTester tester) async {
  await tester.tap(find.byTooltip('Prompts and skills'));
  await tester.pumpAndSettle();
}

void main() {
  // Plan 2d Task 4 (owner answer 6): the Skills button opens a picker of the skills that are
  // on; the chosen one is a chip above the text, sent with it and cleared with it.
  testWidgets('composer_skill_chip_sends_and_clears', (tester) async {
    final gateway = FakeGateway()
      ..nextSkills = [
        skill('a2ui', source: 'builtin'),
        skill('notes'),
        skill('draft', state: 'needs_review'),
        skill('old', state: 'off'),
      ];
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: FakeHost()));
    await tester.tap(find.byTooltip('Prompts and skills'));
    await tester.pumpAndSettle();
    expect(gateway.calls, contains('skills'));
    expect(find.text('Prompts and skills'), findsOneWidget);
    // Only skills that are on, built-ins included.
    expect(find.text('a2ui'), findsOneWidget);
    expect(find.text('notes'), findsOneWidget);
    expect(find.text('draft'), findsNothing);
    expect(find.text('old'), findsNothing);
    await tester.tap(find.text('notes'));
    await tester.pumpAndSettle();
    expect(skillChip('notes'), findsOneWidget);
    // Removable, then chosen again.
    await tester.tap(
      find.descendant(
        of: skillChip('notes'),
        matching: find.byTooltip('Remove skill'),
      ),
    );
    await tester.pump();
    expect(skillChip('notes'), findsNothing);
    await tester.tap(find.byTooltip('Prompts and skills'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('notes'));
    await tester.pumpAndSettle();
    await tester.enterText(find.byType(TextField), 'summarise');
    await tester.tap(find.byTooltip('Send'));
    await tester.pump();
    expect(gateway.calls, contains('submit(summarise, skill: notes)'));
    expect(skillChip('notes'), findsNothing);
    expect(composerText(tester).text, isEmpty);
    // A skill alone can be sent.
    await tester.tap(find.byTooltip('Prompts and skills'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('a2ui'));
    await tester.pumpAndSettle();
    await tester.tap(find.byTooltip('Send'));
    await tester.pump();
    expect(gateway.calls, contains('submit(, skill: a2ui)'));
  });

  testWidgets('skill_refusal_restores_chip', (tester) async {
    final gateway = FakeGateway()
      ..nextSkills = [skill('notes')]
      ..failOn['submit'] = const UiError(
        code: 'invalid',
        message: 'NotFound: no skill named notes is on',
      );
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: FakeHost()));
    await tester.tap(find.byTooltip('Prompts and skills'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('notes'));
    await tester.pumpAndSettle();
    await tester.enterText(find.byType(TextField), 'go');
    await tester.tap(find.byTooltip('Send'));
    await tester.pump();
    expect(find.text('NotFound: no skill named notes is on'), findsOneWidget);
    expect(skillChip('notes'), findsOneWidget);
    expect(composerText(tester).text, 'go');
  });

  testWidgets('slash_opens_picker_only_when_empty', (tester) async {
    final gateway = FakeGateway()..nextSkills = [skill('notes')];
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: FakeHost()));
    // `/` first in an empty field opens the picker; choosing takes the `/` away.
    await tester.enterText(find.byType(TextField), '/');
    await tester.pumpAndSettle();
    expect(find.text('Prompts and skills'), findsOneWidget);
    await tester.tap(find.text('notes'));
    await tester.pumpAndSettle();
    expect(skillChip('notes'), findsOneWidget);
    expect(composerText(tester).text, isEmpty);
    // Dismissed: the `/` stays as typed.
    await tester.enterText(find.byType(TextField), '/');
    await tester.pumpAndSettle();
    expect(find.text('Prompts and skills'), findsOneWidget);
    await tester.tapAt(const Offset(10, 10));
    await tester.pumpAndSettle();
    expect(find.text('Prompts and skills'), findsNothing);
    expect(composerText(tester).text, '/');
    // Not when the field holds text.
    await tester.enterText(find.byType(TextField), 'a/');
    await tester.pumpAndSettle();
    await tester.enterText(find.byType(TextField), 'see /b');
    await tester.pumpAndSettle();
    expect(find.text('Prompts and skills'), findsNothing);
    expect(gateway.calls.where((c) => c == 'skills').length, 2);
  });

  testWidgets('user_row_shows_skill_chip', (tester) async {
    final gateway = FakeGateway();
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: ConversationPage(gateway: gateway, host: FakeHost()),
        ),
      ),
    );
    gateway.conversationController.add(
      conversation([
        userItem('u1', 'summarise it', skill: 'notes'),
        userItem('u2', '', skill: 'a2ui'),
        userItem('u3', 'plain'),
      ]),
    );
    await tester.pumpAndSettle();
    expect(find.text('Skill: notes'), findsOneWidget);
    expect(find.text('Skill: a2ui'), findsOneWidget);
    expect(
      find.textContaining('summarise it', findRichText: true),
      findsOneWidget,
    );
    // Runtime-reported: the chip sits inside the agent box with the text.
    expect(
      find.ancestor(
        of: find.text('Skill: notes'),
        matching: find.byType(AgentContentFrame),
      ),
      findsOneWidget,
    );
    expect(find.textContaining('Skill:'), findsNWidgets(2));
  });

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

  // What Rust returns for a stored message whose turn a runtime restart cut off: the turn is
  // recovered and still running, so nothing is told and nothing put back.
  testWidgets('interrupted_send_is_not_a_failure', (tester) async {
    final gateway = FakeGateway()
      ..nextSubmit = const UiSubmitResult(status: UiSubmitStatus.parked);
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: FakeHost()));
    await tester.enterText(find.byType(TextField), 'hello');
    await tester.tap(find.byTooltip('Send'));
    await tester.pump();
    expect(find.byType(SnackBar), findsNothing);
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

  // A refused message goes back before what was typed since: neither is lost.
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
    expect(composerText(tester).text, 'first\n\nsecond');
  });

  testWidgets('text_survives_settings', (tester) async {
    await tester.pumpWidget(
      PidroidApp(gateway: FakeGateway(), host: FakeHost()),
    );
    await tester.enterText(find.byType(TextField), 'half a thought');
    await goTo(tester, 'Settings');
    expect(find.byTooltip('Send'), findsNothing);
    await goTo(tester, 'Home');
    expect(composerText(tester).text, 'half a thought');
  });

  testWidgets('the_notice_follows_the_conversations_model', (tester) async {
    final gateway = FakeGateway();
    final host = FakeHost()
      ..nextAttachments = [
        StagedFile(name: 'b.png', path: '/stage/att2', mime: 'image/png'),
      ];
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: host));
    show(gateway, '2');
    await pickFiles(tester);
    final notice = find.textContaining("This model can't see images.");
    for (final (images, shown) in [
      (false, findsOneWidget),
      (null, findsNothing),
      (true, findsNothing),
    ]) {
      gateway.liveController.add(live(agent: chatAgent(images: images)));
      await tester.pumpAndSettle();
      expect(notice, shown, reason: 'images: $images');
    }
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
    await tester.pumpAndSettle();
    expect(find.text('Some files were not attached'), findsOneWidget);
    expect(find.text('big.bin: The file is over 64 MiB.'), findsOneWidget);
    expect(find.byType(InputChip), findsNothing);
    await tester.tap(find.text('OK'));
    await tester.pumpAndSettle();
    expect(find.text('Some files were not attached'), findsNothing);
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

  testWidgets('every_failed_file_is_listed_in_one_dialog', (tester) async {
    final gateway = FakeGateway();
    final host = FakeHost()
      ..nextAttachments = [
        StagedFile(
          name: 'huge.bin',
          path: '',
          mime: '',
          error: 'Not enough free storage.',
        ),
        StagedFile(name: 'a.txt', path: '/stage/att1', mime: 'text/plain'),
        StagedFile(
          name: '',
          path: '',
          mime: '',
          error: 'This file cannot be attached.',
        ),
      ];
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: host));
    show(gateway, '2');
    await pickFiles(tester);
    await tester.pumpAndSettle();
    expect(find.text('Some files were not attached'), findsOneWidget);
    expect(find.text('huge.bin: Not enough free storage.'), findsOneWidget);
    expect(find.text('A file: This file cannot be attached.'), findsOneWidget);
    expect(find.widgetWithText(InputChip, 'a.txt'), findsOneWidget);
    expect(gateway.calls, [
      'importAttachment(attachments, 2, a.txt, /stage/att1)',
    ]);
  });

  testWidgets('any_number_of_files_is_staged_and_sent', (tester) async {
    final gateway = FakeGateway();
    final host = FakeHost()
      ..nextAttachments = [
        for (var i = 0; i < 100; i++)
          StagedFile(name: 'f$i.txt', path: '/stage/a$i', mime: 'text/plain'),
      ];
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: host));
    show(gateway, '2');
    await pickFiles(tester);
    await tester.pumpAndSettle();
    expect(find.byType(InputChip), findsNWidgets(100));
    // One pick is one change to the draft.
    expect(gateway.draftSaves, 1);
    expect(gateway.storedDrafts['2']!.attachments, hasLength(100));
    // The chips scroll in their own box: the field and Send stay on screen.
    final chips = find.ancestor(
      of: find.byType(InputChip).first,
      matching: find.byType(SingleChildScrollView),
    );
    final screen =
        tester.view.physicalSize.height / tester.view.devicePixelRatio;
    expect(tester.getSize(chips.first).height, lessThanOrEqualTo(screen / 4));
    expect(tester.takeException(), isNull);
    await tester.tap(find.byTooltip('Send'));
    await tester.pump();
    final submit = gateway.calls.singleWhere((c) => c.startsWith('submit('));
    expect('/inbox/attachments/2/s/'.allMatches(submit), hasLength(100));
  });

  testWidgets('send_waits_while_files_are_added', (tester) async {
    final gateway = FakeGateway();
    final host = FakeHost()
      ..holdAttachments = Completer<void>()
      ..nextAttachments = [
        StagedFile(name: 'a.txt', path: '/stage/att1', mime: 'text/plain'),
      ];
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: host));
    show(gateway, '2');
    await tester.enterText(find.byType(TextField), 'look');
    await pickFiles(tester);
    final send = find.widgetWithIcon(IconButton, Icons.send);
    expect(find.text('Adding files…'), findsOneWidget);
    expect(tester.widget<IconButton>(send).onPressed, isNull);
    host.holdAttachments!.complete();
    await tester.pumpAndSettle();
    expect(find.text('Adding files…'), findsNothing);
    expect(tester.widget<IconButton>(send).onPressed, isNotNull);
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

  testWidgets('staged_stays_with_its_conversation', (tester) async {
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
    // The same conversation again keeps it; another does not show it.
    show(gateway, '7');
    await tester.pump();
    expect(find.byType(InputChip), findsOneWidget);
    show(gateway, '8');
    await tester.pump();
    expect(find.byType(InputChip), findsNothing);
    show(gateway, '7');
    await tester.pump();
    expect(find.byType(InputChip), findsOneWidget);
  });

  // While another conversation is asked for, nothing is imported.
  testWidgets('attach_waits_for_a_switch', (tester) async {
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
    // Nothing is imported until Rust shows a conversation again.
    await pickFiles(tester);
    expect(find.text('Open a conversation first.'), findsOneWidget);
    expect(
      gateway.calls.where((c) => c.startsWith('importAttachment')).length,
      1,
    );
  });
  // A requested switch that fails leaves Rust on the conversation shown, so attaching works
  // again.
  testWidgets('staged_kept_when_open_fails', (tester) async {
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

  testWidgets('staged_kept_when_new_conversation_fails', (tester) async {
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
    await openDrawer(tester);
    await tester.tap(inDrawer('New conversation'));
    await tester.pumpAndSettle();
    expect(gateway.calls, contains('newConversation'));
    expect(find.text('no new conversation'), findsOneWidget);
    // Back on conversation 7 (still the one Rust shows): its file is staged again.
    host.routeController.add('chat:7');
    await tester.pumpAndSettle();
    expect(find.byType(InputChip), findsOneWidget);
  });

  // Plan 2f Task 3: one `/` sheet lists the prompt templates, then the skills that are on.
  testWidgets('slash_sheet_lists_prompts_then_skills', (tester) async {
    final gateway = FakeGateway()
      ..nextTemplates = [template('review', hint: '<file> [focus]')]
      ..nextSkills = [skill('notes')];
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: FakeHost()));
    await openSlashSheet(tester);
    expect(gateway.calls, containsAll(['promptTemplates', 'skills']));
    expect(find.text('Prompts and skills'), findsOneWidget);
    final prompts = find.text('Prompts');
    final skills = find.text('Skills');
    expect(prompts, findsOneWidget);
    expect(skills, findsOneWidget);
    expect(
      tester.getTopLeft(prompts).dy,
      lessThan(tester.getTopLeft(skills).dy),
    );
    expect(find.text('review'), findsOneWidget);
    expect(find.text('About the review prompt.'), findsOneWidget);
    expect(find.text('<file> [focus]'), findsOneWidget);
    expect(
      tester.getTopLeft(find.text('review')).dy,
      lessThan(tester.getTopLeft(skills).dy),
    );
    expect(
      tester.getTopLeft(find.text('notes')).dy,
      greaterThan(tester.getTopLeft(skills).dy),
    );
  });

  // Spec §5.6 "Commands in the `/` sheet": extensions' commands list first, under Commands.
  testWidgets('slash_sheet_lists_commands_first', (tester) async {
    final gateway = FakeGateway()
      ..nextCommands = const [
        UiCommand(
          id: 'acme/review',
          label: '/review:1',
          description: 'Review the diff',
          ext: 'acme',
        ),
        UiCommand(
          id: 'beta/review',
          label: '/review:2',
          description: "Beta's review",
          ext: 'beta',
        ),
      ]
      ..nextTemplates = [template('draft')]
      ..nextSkills = [skill('notes')];
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: FakeHost()));
    await openSlashSheet(tester);
    expect(find.text('Commands, prompts and skills'), findsOneWidget);
    final commands = find.text('Commands');
    expect(commands, findsOneWidget);
    expect(
      tester.getTopLeft(commands).dy,
      lessThan(tester.getTopLeft(find.text('Prompts')).dy),
    );
    for (final label in ['/review:1', '/review:2']) {
      final row = find.text(label);
      expect(row, findsOneWidget);
      expect(
        tester.getTopLeft(row).dy,
        lessThan(tester.getTopLeft(find.text('Prompts')).dy),
      );
      // The extension's text sits inside the agent content frame.
      expect(
        find.ancestor(of: row, matching: find.byType(AgentContentFrame)),
        findsOneWidget,
      );
    }
    expect(find.text('Review the diff'), findsOneWidget);
    expect(find.text('beta'), findsOneWidget);
    expect(
      tester.getTopLeft(find.text('/review:1')).dy,
      lessThan(tester.getTopLeft(find.text('/review:2')).dy),
    );
  });

  testWidgets('no_commands_no_section', (tester) async {
    final gateway = FakeGateway()..nextSkills = [skill('notes')];
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: FakeHost()));
    await openSlashSheet(tester);
    expect(find.text('Prompts and skills'), findsOneWidget);
    expect(find.text('Commands'), findsNothing);
  });

  testWidgets('choosing_command_runs_it_with_text_as_args', (tester) async {
    final gateway = FakeGateway()
      ..nextCommands = const [
        UiCommand(
          id: 'beta/review',
          label: '/review:2',
          description: "Beta's review",
          ext: 'beta',
        ),
      ];
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: FakeHost()));
    show(gateway, '7');
    await tester.pumpAndSettle();
    await tester.enterText(find.byType(TextField), 'the diff ');
    await openSlashSheet(tester);
    await tester.tap(find.text('/review:2'));
    await tester.pumpAndSettle();
    expect(gateway.calls, contains('runCommand(7, beta/review, the diff)'));
    expect(composerText(tester).text, isEmpty);
    expect(gateway.calls.where((c) => c.startsWith('submit(')), isEmpty);
    // Opened by typing `/` into the empty field: the `/` is no argument.
    await tester.enterText(find.byType(TextField), '/');
    await tester.pumpAndSettle();
    await tester.tap(find.text('/review:2'));
    await tester.pumpAndSettle();
    expect(gateway.calls, contains('runCommand(7, beta/review, )'));
    expect(composerText(tester).text, isEmpty);
  });

  testWidgets('command_refusal_is_told', (tester) async {
    final gateway = FakeGateway()
      ..nextCommands = const [
        UiCommand(id: 'acme/x', label: '/x', description: '', ext: 'acme'),
      ]
      ..failOn['runCommand'] = const UiError(
        code: 'invalid',
        message: 'That command is not available any more',
      );
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: FakeHost()));
    show(gateway, '7');
    await tester.pumpAndSettle();
    await openSlashSheet(tester);
    await tester.tap(find.text('/x'));
    await tester.pumpAndSettle();
    expect(find.text('That command is not available any more'), findsOneWidget);
  });

  Future<FakeGateway> refusing(WidgetTester tester) async {
    final gateway = FakeGateway()
      ..nextCommands = const [
        UiCommand(id: 'acme/x', label: '/x', description: '', ext: 'acme'),
      ]
      ..failOn['runCommand'] = const UiError(code: 'invalid', message: 'no');
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: FakeHost()));
    show(gateway, '7');
    await tester.pumpAndSettle();
    await tester.enterText(find.byType(TextField), 'the diff ');
    return gateway;
  }

  testWidgets('a_refused_command_keeps_the_typed_text', (tester) async {
    await refusing(tester);
    await openSlashSheet(tester);
    await tester.tap(find.text('/x'));
    await tester.pumpAndSettle();
    expect(composerText(tester).text, 'the diff ');
  });

  testWidgets('a_refused_command_never_replaces_newer_text', (tester) async {
    final gateway = await refusing(tester);
    await openSlashSheet(tester);
    // Held once the sheet has its rows, so only the command waits.
    gateway.hold = Completer<void>();
    await tester.tap(find.text('/x'));
    await tester.pumpAndSettle();
    await tester.enterText(find.byType(TextField), 'typed since');
    gateway.hold!.complete();
    await tester.pumpAndSettle();
    expect(composerText(tester).text, 'typed since');
  });

  testWidgets('a_refused_command_text_returns_to_its_conversation', (
    tester,
  ) async {
    final gateway = await refusing(tester);
    await openSlashSheet(tester);
    // Held once the sheet has its rows, so only the command waits.
    gateway.hold = Completer<void>();
    await tester.tap(find.text('/x'));
    await tester.pumpAndSettle();
    show(gateway, '8');
    await tester.pumpAndSettle();
    gateway.hold!.complete();
    await tester.pumpAndSettle();
    expect(composerText(tester).text, isEmpty);
    show(gateway, '7');
    await tester.pumpAndSettle();
    expect(composerText(tester).text, 'the diff ');
  });

  testWidgets('empty_prompts_text', (tester) async {
    final gateway = FakeGateway()..nextSkills = [skill('notes')];
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: FakeHost()));
    await openSlashSheet(tester);
    expect(
      find.text(
        'No prompts yet. Ask the agent to make one, or add a .md file to /files/prompts.',
      ),
      findsOneWidget,
    );
    expect(find.text('notes'), findsOneWidget);
    expect(find.text('Starting…'), findsNothing);
  });

  testWidgets('prompts_starting_when_not_running', (tester) async {
    final gateway = FakeGateway()
      ..failOn['promptTemplates'] = const UiError(
        code: 'not_running',
        message: 'not running',
      );
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: FakeHost()));
    await openSlashSheet(tester);
    expect(find.text('Starting…'), findsOneWidget);
    expect(find.textContaining('No prompts yet'), findsNothing);
    expect(
      find.text('No skills are on. Review them in Settings → Skills.'),
      findsOneWidget,
    );
  });

  testWidgets('prompt_chip_and_hint', (tester) async {
    final gateway = FakeGateway()
      ..nextTemplates = [template('review', hint: '<file> [focus]')];
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: FakeHost()));
    expect(fieldHint(tester), 'Message PiDroid');
    await openSlashSheet(tester);
    await tester.tap(find.text('review'));
    await tester.pumpAndSettle();
    expect(find.byType(BottomSheet), findsNothing);
    expect(promptChip('review'), findsOneWidget);
    expect(fieldHint(tester), '<file> [focus]');
    await tester.tap(
      find.descendant(
        of: promptChip('review'),
        matching: find.byTooltip('Remove prompt'),
      ),
    );
    await tester.pump();
    expect(promptChip('review'), findsNothing);
    expect(fieldHint(tester), 'Message PiDroid');
    // `/` typed first picks a prompt too, and the `/` goes.
    await tester.enterText(find.byType(TextField), '/');
    await tester.pumpAndSettle();
    await tester.tap(find.text('review'));
    await tester.pumpAndSettle();
    expect(promptChip('review'), findsOneWidget);
    expect(composerText(tester).text, isEmpty);
  });

  testWidgets('both_chips_sent', (tester) async {
    final state = ComposerState();
    addTearDown(state.dispose);
    final sent = <List<Object?>>[];
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: Align(
            alignment: Alignment.bottomCenter,
            child: Composer(
              state: state,
              onSend: (text, files, skill, template) async =>
                  sent.add([text, files, skill, template]),
              onAttach: ({required media}) async {},
              skills: () async => [skill('notes')],
              templates: () async => [template('review')],
            ),
          ),
        ),
      ),
    );
    await openSlashSheet(tester);
    await tester.tap(find.text('review'));
    await tester.pumpAndSettle();
    await openSlashSheet(tester);
    await tester.tap(find.text('notes'));
    await tester.pumpAndSettle();
    expect(promptChip('review'), findsOneWidget);
    expect(skillChip('notes'), findsOneWidget);
    await tester.enterText(find.byType(TextField), 'src/a.rs');
    await tester.tap(find.byTooltip('Send'));
    await tester.pump();
    expect(sent, [
      ['src/a.rs', <StagedAttachment>[], 'notes', 'review'],
    ]);
    expect(promptChip('review'), findsNothing);
    expect(skillChip('notes'), findsNothing);
    expect(state.template.value, isNull);
    expect(state.templateHint.value, isNull);
  });

  testWidgets('send_failure_restores_prompt_chip_and_text', (tester) async {
    final gateway = FakeGateway()
      ..nextTemplates = [template('review', hint: '<file> [focus]')]
      ..nextSkills = [skill('notes')]
      ..failOn['submit'] = const UiError(
        code: 'invalid',
        message: 'NotFound: no prompt named review',
      );
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: FakeHost()));
    await openSlashSheet(tester);
    await tester.tap(find.text('review'));
    await tester.pumpAndSettle();
    await openSlashSheet(tester);
    await tester.tap(find.text('notes'));
    await tester.pumpAndSettle();
    await tester.enterText(find.byType(TextField), 'src/a.rs');
    await tester.tap(find.byTooltip('Send'));
    await tester.pump();
    expect(
      gateway.calls,
      contains('submit(src/a.rs, skill: notes, template: review)'),
    );
    expect(find.text('NotFound: no prompt named review'), findsOneWidget);
    expect(promptChip('review'), findsOneWidget);
    expect(skillChip('notes'), findsOneWidget);
    expect(fieldHint(tester), '<file> [focus]');
    expect(composerText(tester).text, 'src/a.rs');
  });

  testWidgets('prompt_rows_inside_agent_frame', (tester) async {
    final gateway = FakeGateway()
      ..nextTemplates = [
        template('review', hint: '<file> [focus]'),
        template('fix'),
      ]
      ..nextSkills = [skill('notes')];
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: FakeHost()));
    await openSlashSheet(tester);
    for (final text in [
      'review',
      'About the review prompt.',
      '<file> [focus]',
      'fix',
      'About the fix prompt.',
      'notes',
      'About notes.',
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
    // PiDroid's own labels sit outside the frames.
    for (final label in ['Prompts and skills', 'Prompts', 'Skills']) {
      expect(
        find.ancestor(
          of: find.text(label),
          matching: find.byType(AgentContentFrame),
        ),
        findsNothing,
        reason: label,
      );
    }
  });

  // Phase 4b carry a: while a turn runs, Send is Stop, which asks Rust to stop that
  // conversation's turn; a stopped turn is no failure, and Send returns when it ends.
  testWidgets('stop_while_running', (tester) async {
    final turn = Completer<UiSubmitResult>();
    final gateway = _TurnGateway(turn);
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: FakeHost()));
    show(gateway, '7');
    await tester.pump();
    expect(find.byTooltip('Stop'), findsNothing);
    await tester.enterText(find.byType(TextField), 'hello');
    await tester.tap(find.byTooltip('Send'));
    await tester.pump();
    expect(gateway.calls, contains('submit(hello)'));
    // Send stays: what is sent now waits for the reply.
    expect(find.byTooltip('Send'), findsOneWidget);
    expect(find.byTooltip('Stop'), findsOneWidget);
    expect(find.byIcon(Icons.stop), findsOneWidget);
    await tester.tap(find.byTooltip('Stop'));
    await tester.pump();
    expect(gateway.calls, contains('stopTurn(7)'));
    turn.complete(const UiSubmitResult(status: UiSubmitStatus.stopped));
    await tester.pumpAndSettle();
    expect(find.byTooltip('Stop'), findsNothing);
    expect(find.byTooltip('Send'), findsOneWidget);
    expect(find.text('The turn failed; see the conversation.'), findsNothing);
    expect(composerText(tester).text, isEmpty);
  });

  // A send that throws after Stop was never stored: it reads `Stopped.`, not a failure, and the
  // message goes back into the composer.
  testWidgets('stop_discard_reads_stopped', (tester) async {
    final turn = Completer<UiSubmitResult>();
    final gateway = _TurnGateway(turn);
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: FakeHost()));
    show(gateway, '7');
    await tester.enterText(find.byType(TextField), 'hello');
    await tester.tap(find.byTooltip('Send'));
    await tester.pump();
    await tester.tap(find.byTooltip('Stop'));
    await tester.pump();
    turn.completeError(
      const UiError(code: 'failed', message: 'The runtime restarted.'),
    );
    await tester.pumpAndSettle();
    expect(find.byTooltip('Send'), findsOneWidget);
    expect(find.text("Couldn't send that; try again."), findsNothing);
    expect(find.text('Stopped.'), findsOneWidget);
    expect(composerText(tester).text, 'hello');
  });

  // Final review (T4 B-M3): a Stop request that fails does not mark the send as stopped, so a
  // real failure later shows its error and puts the text back.
  testWidgets('failed_stop_then_failure_restores_text', (tester) async {
    final turn = Completer<UiSubmitResult>();
    final gateway = _TurnGateway(turn)
      ..failOn['stopTurn'] = const UiError(
        code: 'failed',
        message: 'The runtime did not answer.',
      );
    await tester.pumpWidget(PidroidApp(gateway: gateway, host: FakeHost()));
    show(gateway, '7');
    await tester.enterText(find.byType(TextField), 'hello');
    await tester.tap(find.byTooltip('Send'));
    await tester.pump();
    await tester.tap(find.byTooltip('Stop'));
    await tester.pump();
    expect(gateway.calls, contains('stopTurn(7)'));
    expect(find.text("Couldn't stop the reply; try again."), findsOneWidget);
    // Let that message go before the next one shows.
    tester
        .state<ScaffoldMessengerState>(find.byType(ScaffoldMessenger))
        .removeCurrentSnackBar();
    await tester.pump();
    turn.completeError(
      const UiError(code: 'failed', message: 'The runtime restarted.'),
    );
    await tester.pumpAndSettle();
    expect(find.text('Stopped.'), findsNothing);
    expect(find.text("Couldn't send that; try again."), findsOneWidget);
    expect(composerText(tester).text, 'hello');
  });

  testWidgets('an_image_for_a_text_only_model_shows_a_notice', (tester) async {
    final state = ComposerState();
    addTearDown(state.dispose);
    Future<void> pump({required bool modelTakesImages}) => tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: Align(
            alignment: Alignment.bottomCenter,
            child: Composer(
              state: state,
              modelTakesImages: modelTakesImages,
              onSend: (text, files, skill, template) async {},
              onAttach: ({required media}) async {},
              skills: () async => [],
              templates: () async => [],
            ),
          ),
        ),
      ),
    );
    const photo = StagedAttachment(
      name: 'p.jpg',
      vfsPath: '/inbox/attachments/1/p.jpg',
      mime: 'image/jpeg',
    );
    const paper = StagedAttachment(
      name: 'a.pdf',
      vfsPath: '/inbox/attachments/1/a.pdf',
      mime: 'application/pdf',
    );
    final notice = find.textContaining("This model can't see images.");

    await pump(modelTakesImages: false);
    expect(notice, findsNothing);
    state.attachments.value = [paper];
    await tester.pump();
    expect(notice, findsNothing);
    // Not an image to the runtime: it goes as a path, with no note.
    state.attachments.value = [
      const StagedAttachment(
        name: 'icon.svg',
        vfsPath: '/inbox/attachments/1/icon.svg',
        mime: 'image/svg+xml',
      ),
    ];
    await tester.pump();
    expect(notice, findsNothing);
    // An image by its extension, whatever the picker called it.
    state.attachments.value = [
      const StagedAttachment(
        name: 'scan.PNG',
        vfsPath: '/inbox/attachments/1/scan.PNG',
        mime: 'application/octet-stream',
      ),
    ];
    await tester.pump();
    expect(notice, findsOneWidget);
    state.attachments.value = [paper, photo];
    await tester.pump();
    expect(notice, findsOneWidget);
    // Sending stays allowed.
    expect(find.byTooltip('Send'), findsOneWidget);
    await pump(modelTakesImages: true);
    expect(notice, findsNothing);
  });
}

/// A [FakeGateway] whose submit lasts until [turn] completes.
class _TurnGateway extends FakeGateway {
  _TurnGateway(this.turn);

  final Completer<UiSubmitResult> turn;

  @override
  Future<UiSubmitResult> submit(
    String text, {
    required String conversationId,
    List<String> attachments = const [],
    String? skill,
    String? template,
  }) {
    calls.add('submit($text)');
    return turn.future;
  }
}
