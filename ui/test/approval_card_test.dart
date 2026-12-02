import 'dart:async';

// ignore: deprecated_member_use
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:pidroid/src/rust/ui/api.dart';
import 'package:pidroid/src/rust/ui/api/types.dart';
import 'package:pidroid/trusted/approval_card.dart';
import 'package:pidroid/trusted/trusted_frame.dart';

import 'chat_fixtures.dart';

typedef Answer = Future<void> Function(bool allow, UiScope scope, bool site);

Future<void> pumpCard(
  WidgetTester tester,
  UiApproval approval, {
  Answer? onAnswer,
  Size size = const Size(400, 700),
}) async {
  tester.view.physicalSize = size;
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.reset);
  await tester.pumpWidget(
    MaterialApp(
      theme: ThemeData(colorSchemeSeed: Colors.indigo),
      home: Scaffold(
        body: SingleChildScrollView(
          padding: const EdgeInsets.all(12),
          child: ApprovalCard(
            approval: approval,
            onAnswer: onAnswer ?? (_, _, _) async {},
          ),
        ),
      ),
    ),
  );
  await tester.pumpAndSettle();
}

Finder inCard(Finder f) =>
    find.descendant(of: find.byType(ApprovalCard), matching: f);

FilledButton allowButton(WidgetTester tester) =>
    tester.widget<FilledButton>(find.widgetWithText(FilledButton, 'Allow'));

OutlinedButton denyButton(WidgetTester tester) =>
    tester.widget<OutlinedButton>(find.widgetWithText(OutlinedButton, 'Deny'));

void main() {
  testWidgets('card_fields_and_agent_says', (tester) async {
    await pumpCard(tester, fsApproval());
    expect(inCard(find.byType(TrustedFrame)), findsOneWidget);
    expect(inCard(find.text('PiDroid asks')), findsOneWidget);
    expect(inCard(find.text('Tool: write')), findsOneWidget);
    expect(inCard(find.text('fs:/files:write')), findsOneWidget);
    expect(inCard(find.text('/files/notes.md')), findsOneWidget);
    expect(
      inCard(find.text('Write to /files/notes.md in your files.')),
      findsOneWidget,
    );
    expect(inCard(find.text('The agent says')), findsOneWidget);
    final says = inCard(
      find.text('I am saving the meeting notes you dictated.'),
    );
    expect(says, findsOneWidget);
    // Set apart as the agent's words: italic, in its own inset.
    expect(tester.widget<Text>(says).style?.fontStyle, FontStyle.italic);
    expect(
      find.ancestor(
        of: says,
        matching: find.byKey(const ValueKey('agent-says')),
      ),
      findsOneWidget,
    );
    // The agent's text comes after Rust's description.
    expect(
      tester.getTopLeft(find.text('The agent says')).dy,
      greaterThan(
        tester
            .getTopLeft(find.text('Write to /files/notes.md in your files.'))
            .dy,
      ),
    );
    await expectLater(
      find.byType(ApprovalCard),
      matchesGoldenFile('goldens/approval_card_fs.png'),
    );
  });

  testWidgets('card_shows_full_origin_and_path', (tester) async {
    final approval = netApproval();
    await pumpCard(tester, approval, size: const Size(400, 2700));
    final selectable = inCard(find.byType(SelectableText));
    expect(selectable, findsNWidgets(approval.fields.length));
    final widgets = tester.widgetList<SelectableText>(selectable).toList();
    for (final w in widgets) {
      expect(w.maxLines, isNull);
    }
    // The origin is the first field, bold.
    expect(widgets.first.data, evilOrigin);
    expect(widgets.first.style?.fontWeight, FontWeight.bold);
    final firstDy = tester.getTopLeft(selectable.first).dy;
    for (final f in selectable.evaluate().skip(1)) {
      final box = f.renderObject! as RenderBox;
      expect(box.localToGlobal(Offset.zero).dy, greaterThan(firstDy));
    }
    for (final t in tester.widgetList<Text>(inCard(find.byType(Text)))) {
      expect(t.overflow, isNot(TextOverflow.ellipsis));
      expect(t.maxLines, isNull);
    }
    expect(find.text(longUrl), findsOneWidget);
    await expectLater(
      find.byType(ApprovalCard),
      matchesGoldenFile('goldens/approval_card_net_long.png'),
    );
  });

  testWidgets('field_values_ltr_isolated', (tester) async {
    // Under a right-to-left app, each value is still its own left-to-right paragraph.
    await tester.pumpWidget(
      MaterialApp(
        home: Directionality(
          textDirection: TextDirection.rtl,
          child: Scaffold(
            body: SingleChildScrollView(
              child: ApprovalCard(
                approval: netApproval(),
                onAnswer: (_, _, _) async {},
              ),
            ),
          ),
        ),
      ),
    );
    for (final e in find.byType(SelectableText).evaluate()) {
      expect(Directionality.of(e), TextDirection.ltr);
    }
    expect(find.byType(SelectableText), findsWidgets);
  });

  testWidgets('once_hidden_when_not_allowed', (tester) async {
    UiScope? answered;
    await pumpCard(
      tester,
      fsApproval(onceAllowed: false),
      onAnswer: (allow, scope, site) async => answered = scope,
    );
    expect(inCard(find.text('Once')), findsNothing);
    expect(inCard(find.text('1 hour')), findsOneWidget);
    expect(inCard(find.text('Always')), findsOneWidget);
    final seg = tester.widget<SegmentedButton<UiScope>>(
      find.byType(SegmentedButton<UiScope>),
    );
    expect(seg.selected, {UiScope.oneHour});
    await tester.tap(find.text('Allow'));
    await tester.pumpAndSettle();
    expect(answered, UiScope.oneHour);
  });

  testWidgets('local_network_once_or_deny', (tester) async {
    final answers = <(bool, UiScope, bool)>[];
    await pumpCard(
      tester,
      localApproval(),
      onAnswer: (allow, scope, site) async => answers.add((allow, scope, site)),
    );
    expect(
      inCard(
        find.textContaining(
          'This redirect goes to a device on your local network (192.168.1.10).',
        ),
      ),
      findsOneWidget,
    );
    // No durations and no site: only "Allow once" and "Deny".
    expect(find.byType(SegmentedButton<UiScope>), findsNothing);
    expect(inCard(find.textContaining('Allow this site')), findsNothing);
    expect(inCard(find.text('Allow this page')), findsNothing);
    await tester.tap(find.text('Allow once'));
    await tester.pumpAndSettle();
    expect(answers, [(true, UiScope.once, false)]);
  });

  testWidgets('pinned_same_origin_hop_names_device_and_keeps_site_options', (
    tester,
  ) async {
    await pumpCard(tester, pinnedSameOriginApproval());
    expect(
      inCard(
        find.textContaining(
          'This redirect goes to a device on your local network (192.168.1.10).',
        ),
      ),
      findsOneWidget,
    );
    // The rules are unchanged: the page and site buttons and the durations stay.
    expect(
      find.widgetWithText(FilledButton, 'Allow this page'),
      findsOneWidget,
    );
    expect(
      find.widgetWithText(FilledButton, 'Allow this site'),
      findsOneWidget,
    );
    expect(find.text('Allow once'), findsNothing);
  });

  testWidgets('local_network_deny_is_once', (tester) async {
    final answers = <(bool, UiScope, bool)>[];
    await pumpCard(
      tester,
      localApproval(),
      onAnswer: (allow, scope, site) async => answers.add((allow, scope, site)),
    );
    await tester.tap(find.text('Deny'));
    await tester.pumpAndSettle();
    expect(answers, [(false, UiScope.once, false)]);
  });

  testWidgets('once_is_default_when_allowed', (tester) async {
    final answers = <(bool, UiScope)>[];
    await pumpCard(
      tester,
      fsApproval(),
      onAnswer: (allow, scope, site) async => answers.add((allow, scope)),
    );
    expect(inCard(find.text('Once')), findsOneWidget);
    await tester.tap(find.text('Always'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Deny'));
    await tester.pumpAndSettle();
    expect(answers, [(false, UiScope.always)]);
  });

  testWidgets('card_disables_after_answer', (tester) async {
    final answers = <(bool, UiScope)>[];
    var pending = Completer<void>();
    await pumpCard(
      tester,
      fsApproval(),
      onAnswer: (allow, scope, site) {
        answers.add((allow, scope));
        return pending.future;
      },
    );
    await tester.tap(find.text('Allow'));
    await tester.tap(find.text('Allow'));
    await tester.pump();
    expect(answers, [(true, UiScope.once)]);
    expect(allowButton(tester).onPressed, isNull);
    expect(denyButton(tester).onPressed, isNull);
    // Answered elsewhere first: that counts as done.
    pending.completeError(
      const UiError(code: 'already_answered', message: 'already answered'),
    );
    await tester.pumpAndSettle();
    expect(find.text('already answered'), findsNothing);
    expect(allowButton(tester).onPressed, isNull);

    // Another card: an `invalid` refusal shows its message and re-enables the buttons.
    pending = Completer<void>();
    answers.clear();
    await pumpCard(
      tester,
      fsApproval(id: 'apr_2'),
      onAnswer: (allow, scope, site) {
        answers.add((allow, scope));
        return pending.future;
      },
    );
    await tester.tap(find.text('Allow'));
    await tester.pump();
    pending.completeError(
      const UiError(code: 'invalid', message: 'scope not allowed'),
    );
    await tester.pumpAndSettle();
    expect(find.text('scope not allowed'), findsOneWidget);
    expect(allowButton(tester).onPressed, isNotNull);
    expect(denyButton(tester).onPressed, isNotNull);
    expect(answers, hasLength(1));
  });

  testWidgets('page_request_offers_page_and_site', (tester) async {
    final answers = <(bool, UiScope, bool)>[];
    await pumpCard(
      tester,
      netApproval(),
      onAnswer: (allow, scope, site) async => answers.add((allow, scope, site)),
      size: const Size(320, 3000),
    );
    expect(tester.takeException(), isNull);
    expect(
      find.widgetWithText(FilledButton, 'Allow this page'),
      findsOneWidget,
    );
    expect(
      find.widgetWithText(FilledButton, 'Allow this site'),
      findsOneWidget,
    );
    expect(inCard(find.text('Allow')), findsNothing);
    expect(
      find.ancestor(
        of: find.text('Allow this site'),
        matching: find.byType(Wrap),
      ),
      findsOneWidget,
    );
    // Says what a site grant covers: every request to the origin, not only reads, and for
    // how long (1 hour unless the user picks another duration; owner, 2026-12-02).
    expect(
      inCard(
        find.text(
          '"Allow this site" covers any request to $evilOrigin for 1 hour, '
          'not just this page.',
        ),
      ),
      findsOneWidget,
    );
    Future<void> tapAndReset(String label) async {
      await tester.ensureVisible(find.text(label));
      await tester.tap(find.text(label));
      await tester.pumpAndSettle();
      // The answer leaves the card disabled: a fresh card for the next tap.
      await pumpCard(tester, fsApproval(), size: const Size(320, 3000));
      await pumpCard(
        tester,
        netApproval(),
        onAnswer: (allow, scope, site) async =>
            answers.add((allow, scope, site)),
        size: const Size(320, 3000),
      );
    }

    await tapAndReset('Allow this site');
    await tapAndReset('Allow this page');
    await tapAndReset('Deny');
    expect(answers, [
      (true, UiScope.oneHour, true),
      (true, UiScope.once, false),
      (false, UiScope.once, false),
    ]);
  });

  // Owner, 2026-12-02: "Allow this site" defaults to 1 hour; a duration the user picks on the
  // card wins, and the coverage line says which applies.
  testWidgets('site_defaults_to_one_hour_unless_picked', (tester) async {
    for (final (pick, scope, says) in [
      ('Once', UiScope.once, 'for this call only'),
      ('1 hour', UiScope.oneHour, 'for 1 hour'),
      ('Always', UiScope.always, 'until you revoke it'),
    ]) {
      final answers = <(bool, UiScope, bool)>[];
      await pumpCard(tester, fsApproval());
      await pumpCard(
        tester,
        netApproval(),
        onAnswer: (allow, scope, site) async =>
            answers.add((allow, scope, site)),
        size: const Size(400, 3000),
      );
      // Once is already selected (the page default): picking it means choosing another
      // duration first (a selected segment's tap changes nothing).
      if (pick == 'Once') {
        await tester.tap(find.text('1 hour'));
        await tester.pumpAndSettle();
      }
      await tester.tap(find.text(pick));
      await tester.pumpAndSettle();
      expect(
        inCard(find.textContaining('any request to $evilOrigin $says,')),
        findsOneWidget,
        reason: pick,
      );
      await tester.ensureVisible(find.text('Allow this site'));
      await tester.tap(find.text('Allow this site'));
      await tester.pumpAndSettle();
      expect(answers, [(true, scope, true)], reason: pick);
    }
  });

  testWidgets('other_requests_offer_allow', (tester) async {
    await pumpCard(tester, fsApproval());
    expect(find.widgetWithText(FilledButton, 'Allow'), findsOneWidget);
    expect(inCard(find.text('Allow this page')), findsNothing);
    expect(inCard(find.text('Allow this site')), findsNothing);
    expect(inCard(find.textContaining('any request to')), findsNothing);
  });
}
