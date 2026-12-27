import 'dart:async';

import 'package:flutter_test/flutter_test.dart';
import 'package:pidroid/settings/source_page.dart';
import 'package:pidroid/src/rust/ui/api.dart' show UiError;
import 'package:pidroid/src/rust/ui/api/types.dart';

import '../fake_gateway.dart';
import '../settings_test.dart' show pumpPage;

void main() {
  testWidgets('source_page_lists_generations_and_rolls_back', (tester) async {
    final gateway = FakeGateway()
      ..nextJsGenerations = const [
        UiJsGeneration(
          id: 3,
          createdMs: 1760000000000,
          description: 'Add a search tool',
          active: true,
          waiting: false,
        ),
        UiJsGeneration(
          id: 2,
          createdMs: 1750000000000,
          description: 'Change the greeting',
          parked: 'It stopped PiDroid from starting.',
          active: false,
          waiting: false,
        ),
        UiJsGeneration(
          id: 1,
          createdMs: 1740000000000,
          description: 'First change',
          active: false,
          waiting: false,
        ),
      ];
    await pumpPage(tester, SourcePage(gateway: gateway, host: FakeHost()));

    expect(find.text('Add a search tool'), findsOneWidget);
    expect(find.text('Change the greeting'), findsOneWidget);
    expect(find.text('First change'), findsOneWidget);
    expect(find.textContaining('running now'), findsOneWidget);
    expect(
      find.textContaining('It stopped PiDroid from starting.'),
      findsOneWidget,
    );

    // The running version needs no tap.
    await tester.tap(find.text('Add a search tool'));
    await tester.pumpAndSettle();
    expect(
      gateway.calls.where((c) => c.startsWith('setJsGeneration')),
      isEmpty,
    );

    // One tap on an older version turns it on.
    await tester.tap(find.text('First change'));
    await tester.pumpAndSettle();
    expect(gateway.calls, contains('setJsGeneration(1)'));

    // One tap on the original code goes back to it.
    await tester.tap(find.text(originalCodeLabel));
    await tester.pumpAndSettle();
    expect(gateway.calls, contains('setJsGeneration(null)'));
  });

  testWidgets('source_page_says_a_version_waits_to_be_checked', (tester) async {
    final gateway = FakeGateway()
      ..nextJsGenerations = const [
        UiJsGeneration(
          id: 1,
          createdMs: 1740000000000,
          description: 'First change',
          active: false,
          waiting: true,
        ),
      ];
    await pumpPage(tester, SourcePage(gateway: gateway, host: FakeHost()));
    expect(find.textContaining('Waiting to be checked'), findsOneWidget);
  });

  testWidgets('source_page_shows_a_refusal', (tester) async {
    final gateway = FakeGateway()
      ..nextJsGenerations = const [
        UiJsGeneration(
          id: 1,
          createdMs: 1740000000000,
          description: 'First change',
          active: false,
          waiting: false,
        ),
      ]
      ..failOn['setJsGeneration'] = const UiError(
        code: 'invalid',
        message: 'That version is gone.',
      );
    await pumpPage(tester, SourcePage(gateway: gateway, host: FakeHost()));
    await tester.tap(find.text('First change'));
    await tester.pumpAndSettle();
    expect(find.text('That version is gone.'), findsOneWidget);
  });

  testWidgets('a_set_aside_version_is_tried_again_after_asking', (
    tester,
  ) async {
    final gateway = FakeGateway()..nextJsGenerations = const [setAside];
    await pumpPage(tester, SourcePage(gateway: gateway, host: FakeHost()));

    await tester.tap(find.text('Change the greeting'));
    await tester.pumpAndSettle();
    expect(find.text(retryTitle), findsOneWidget);
    expect(find.textContaining('It stopped PiDroid'), findsWidgets);
    await tester.tap(find.text('Cancel'));
    await tester.pumpAndSettle();
    expect(gateway.calls.where((c) => c.startsWith('retry')), isEmpty);

    await tester.tap(find.text('Change the greeting'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Try again'));
    await tester.pumpAndSettle();
    expect(gateway.calls, contains('retryJsGeneration(2)'));
  });

  testWidgets('a_retry_that_fails_says_why', (tester) async {
    final gateway = FakeGateway()
      ..nextJsGenerations = const [setAside]
      ..failOn['retryJsGeneration'] = const UiError(
        code: 'failed',
        message: 'That version does not work with this PiDroid.',
      );
    await pumpPage(tester, SourcePage(gateway: gateway, host: FakeHost()));
    await tester.tap(find.text('Change the greeting'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Try again'));
    await tester.pumpAndSettle();
    expect(
      find.text('That version does not work with this PiDroid.'),
      findsOneWidget,
    );
  });

  testWidgets('the_row_says_it_is_being_tried_and_ignores_taps', (
    tester,
  ) async {
    final done = Completer<void>();
    final gateway = FakeGateway()
      ..nextJsGenerations = const [setAside]
      ..hold = done;
    await pumpPage(tester, SourcePage(gateway: gateway, host: FakeHost()));
    await tester.tap(find.text('Change the greeting'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Try again'));
    await tester.pump();
    await tester.pump(const Duration(seconds: 1));
    expect(find.textContaining(tryingLine), findsOneWidget);
    await tester.tap(find.text('Change the greeting'));
    await tester.pump(const Duration(seconds: 1));
    expect(find.text(retryTitle), findsNothing);
    done.complete();
    await tester.pumpAndSettle();
    expect(gateway.calls.where((c) => c.startsWith('retry')), hasLength(1));
  });

  testWidgets('a_replaced_version_says_what_became_of_it', (tester) async {
    final gateway = FakeGateway()
      ..nextJsGenerations = const [
        UiJsGeneration(
          id: 4,
          createdMs: 1750000000000,
          description: 'Old greeting',
          parked: 'it was made for the earlier PiDroid; …',
          replaced: 'Carried forward into version 5',
          active: false,
          waiting: false,
        ),
      ];
    await pumpPage(tester, SourcePage(gateway: gateway, host: FakeHost()));
    expect(
      find.textContaining('Carried forward into version 5'),
      findsOneWidget,
    );
    expect(find.textContaining('Set aside'), findsNothing);
    await tester.tap(find.text('Old greeting'));
    await tester.pumpAndSettle();
    expect(find.text(retryTitle), findsNothing);
  });
}

const setAside = UiJsGeneration(
  id: 2,
  createdMs: 1750000000000,
  description: 'Change the greeting',
  parked: 'It stopped PiDroid from starting.',
  active: false,
  waiting: false,
);
