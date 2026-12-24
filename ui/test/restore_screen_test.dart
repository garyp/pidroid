import 'package:flutter_test/flutter_test.dart';
// Flutter 3.47 deprecated this library; see lib/shell.dart.
// ignore: deprecated_member_use
import 'package:material_ui/material_ui.dart';
import 'package:pidroid/restore/restore_screen.dart';
import 'package:pidroid/src/host_api.g.dart';
import 'package:pidroid/trusted/trusted_frame.dart';

class FakeRestore extends RestoreHostApi {
  FakeRestore(this.view);

  RestoreView view;
  final calls = <String>[];

  @override
  Future<RestoreView> current() async => view;

  @override
  Future<void> check(String passphrase) async => calls.add('check $passphrase');

  @override
  Future<void> replace() async => calls.add('replace');

  @override
  Future<void> cancel() async => calls.add('cancel');

  @override
  Future<void> setPart(String id, bool ticked) async =>
      calls.add('setPart $id $ticked');
}

RestoreView view({
  bool busy = false,
  bool canReplace = false,
  List<RestorePart>? parts,
}) => RestoreView(
  message: 'Files: 3',
  busy: busy,
  canReplace: canReplace,
  parts: parts ?? [],
);

List<RestorePart> twoParts() => [
  RestorePart(id: 'files', title: 'Files', detail: '12 files', ticked: true),
  RestorePart(
    id: 'skills',
    title: 'Skills',
    detail: 'none in this backup',
    ticked: false,
  ),
];

bool enabled(WidgetTester tester, String label) =>
    tester
        .widget<ButtonStyleButton>(
          find.ancestor(
            of: find.text(label),
            matching: find.bySubtype<ButtonStyleButton>(),
          ),
        )
        .onPressed !=
    null;

void main() {
  testWidgets('checks the typed passphrase, then offers to replace', (
    tester,
  ) async {
    final host = FakeRestore(view());
    await tester.pumpWidget(RestoreApp(host: host));
    await tester.pumpAndSettle();
    expect(enabled(tester, 'Replace ticked parts'), isFalse);
    await tester.enterText(find.byType(TextField), 'secret');
    await tester.tap(find.text('Check backup'));
    expect(host.calls, ['check secret']);

    // Replace all data sits in the trusted frame, with what it would restore.
    host.view = view(canReplace: true);
    await tester.pumpWidget(const SizedBox());
    await tester.pumpWidget(RestoreApp(host: host));
    await tester.pumpAndSettle();
    for (final text in ['Files: 3', 'Replace ticked parts']) {
      expect(
        find.descendant(
          of: find.byType(TrustedFrame),
          matching: find.text(text),
        ),
        findsOneWidget,
      );
    }
    await tester.tap(find.text('Replace ticked parts'));
    expect(host.calls.last, 'replace');
  });

  testWidgets('everything is off while a job runs, Back included', (
    tester,
  ) async {
    final host = FakeRestore(view(busy: true));
    await tester.pumpWidget(RestoreApp(host: host));
    await tester.pumpAndSettle();
    for (final label in ['Check backup', 'Replace ticked parts', 'Cancel']) {
      expect(enabled(tester, label), isFalse, reason: label);
    }
    await tester.binding.handlePopRoute();
    expect(host.calls, isEmpty);
  });

  testWidgets('Back cancels', (tester) async {
    final host = FakeRestore(view());
    await tester.pumpWidget(RestoreApp(host: host));
    await tester.pumpAndSettle();
    await tester.binding.handlePopRoute();
    expect(host.calls, ['cancel']);
  });

  testWidgets('the passphrase stays clear of the keyboard', (tester) async {
    tester.view.physicalSize = const Size(360, 640);
    tester.view.devicePixelRatio = 1;
    tester.view.viewInsets = const FakeViewPadding(bottom: 400);
    addTearDown(tester.view.reset);
    await tester.pumpWidget(RestoreApp(host: FakeRestore(view())));
    await tester.pumpAndSettle();
    await tester.showKeyboard(find.byType(TextField));
    await tester.pumpAndSettle();
    expect(tester.getRect(find.byType(TextField)).bottom, lessThan(240));
  });

  testWidgets('draws what Kotlin sends while it is open', (tester) async {
    await tester.pumpWidget(RestoreApp(host: FakeRestore(view())));
    await tester.pumpAndSettle();
    final screen =
        tester.state(find.byType(RestoreScreen)) as RestoreFlutterApi;
    screen.show(view(busy: true));
    await tester.pump();
    expect(enabled(tester, 'Cancel'), isFalse);
    screen.show(view(canReplace: true));
    await tester.pump();
    expect(enabled(tester, 'Replace ticked parts'), isTrue);
  });

  testWidgets('a part is ticked and unticked in the trusted frame', (
    tester,
  ) async {
    final host = FakeRestore(view(canReplace: true, parts: twoParts()));
    await tester.pumpWidget(RestoreApp(host: host));
    await tester.pumpAndSettle();
    expect(
      find.descendant(
        of: find.byType(TrustedFrame),
        matching: find.byType(CheckboxListTile),
      ),
      findsNWidgets(2),
    );
    bool ticked(String title) => tester
        .widget<CheckboxListTile>(find.widgetWithText(CheckboxListTile, title))
        .value!;
    expect((ticked('Files'), ticked('Skills')), (true, false));
    expect(find.text('none in this backup'), findsOneWidget);
    expect(
      find.text(
        'Ticked parts replace what is on this device. Unticked parts stay '
        'as they are.',
      ),
      findsOneWidget,
    );
    await tester.tap(find.text('Files'));
    await tester.tap(find.text('Skills'));
    expect(host.calls, ['setPart files false', 'setPart skills true']);
  });

  testWidgets('the ticks are off while a job runs', (tester) async {
    await tester.pumpWidget(
      RestoreApp(host: FakeRestore(view(busy: true, parts: twoParts()))),
    );
    await tester.pumpAndSettle();
    for (final tile in tester.widgetList<CheckboxListTile>(
      find.byType(CheckboxListTile),
    )) {
      expect(tile.onChanged, isNull);
    }
  });
}
