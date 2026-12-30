import 'dart:io';

import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:pidroid/shell.dart';

import 'chat_fixtures.dart';
import 'drawer_helpers.dart';
import 'fake_gateway.dart';

/// The red label of the menu button's badge.
Finder get _label => find
    .descendant(
      of: find.ancestor(
        of: find.byType(DrawerButton),
        matching: find.byType(Badge),
      ),
      matching: find.byType(Container),
    )
    .first;

Finder get _icon =>
    find.descendant(of: find.byType(DrawerButton), matching: find.byType(Icon));

Future<FakeGateway> _pump(WidgetTester tester, double scale) async {
  tester.platformDispatcher.textScaleFactorTestValue = scale;
  addTearDown(tester.platformDispatcher.clearTextScaleFactorTestValue);
  tester.view.physicalSize = const Size(360, 720);
  tester.view.devicePixelRatio = 1;
  addTearDown(tester.view.reset);
  final gateway = FakeGateway();
  await tester.pumpWidget(PidroidApp(gateway: gateway, host: FakeHost()));
  await tester.pumpAndSettle();
  return gateway;
}

void main() {
  // The test font draws every glyph a full em wide, which widens the badge; the device's is
  // Roboto. A font stays loaded for the rest of its file's tests, so these have their own.
  setUpAll(() async {
    final root = Platform.environment['FLUTTER_ROOT']!;
    final roboto = FontLoader('Roboto');
    for (final weight in ['Regular', 'Medium']) {
      final bytes = File(
        '$root/bin/cache/artifacts/material_fonts/Roboto-$weight.ttf',
      ).readAsBytesSync();
      roboto.addFont(Future.value(ByteData.sublistView(bytes)));
    }
    await roboto.load();
  });

  for (final scale in [1.0, 2.0]) {
    for (final (count, text) in [(1, '1'), (120, '99+')]) {
      testWidgets('menu badge $text at text scale $scale', (tester) async {
        final gateway = await _pump(tester, scale);
        final iconAlone = tester.getRect(_icon);
        gateway.inboxController.add(
          inboxOf(
            approvals: [
              for (var i = 0; i < count; i++)
                fsApproval(id: 'apr_$i', taskId: 'task_$i'),
            ],
          ),
        );
        await tester.pumpAndSettle();
        expect(
          find.descendant(of: _label, matching: find.text(text)),
          findsOneWidget,
        );
        final bar = tester.getRect(find.byType(AppBar));
        final badge = tester.getRect(_label);
        final icon = tester.getRect(_icon);
        // The badge does not move the icon.
        expect(icon, iconAlone);
        // The app bar clips what leaves it.
        expect(badge.top, greaterThanOrEqualTo(bar.top));
        expect(badge.left, greaterThanOrEqualTo(bar.left));
        expect(badge.bottom, lessThanOrEqualTo(bar.bottom));
        final covered = badge.intersect(icon);
        final area = covered.width <= 0 || covered.height <= 0
            ? 0.0
            : covered.width * covered.height;
        expect(area, lessThanOrEqualTo(icon.width * icon.height / 4));
        final title = find.byWidget(
          tester.widget<AppBar>(find.byType(AppBar)).title!,
        );
        expect(badge.right, lessThanOrEqualTo(tester.getRect(title).left));
      });
    }
  }

  testWidgets('drawer Inbox badge at text scale 2.0', (tester) async {
    final gateway = await _pump(tester, 2);
    gateway.inboxController.add(inboxOf(approvals: [fsApproval()]));
    await tester.pumpAndSettle();
    await openDrawer(tester);
    final badge = tester.getRect(
      find.ancestor(of: inDrawer('1'), matching: find.byType(Container)).first,
    );
    final icon = tester.getRect(
      find.descendant(
        of: find.byType(NavigationDrawer),
        matching: find.byIcon(Icons.inbox_outlined),
      ),
    );
    final covered = badge.intersect(icon);
    expect(
      covered.width * covered.height,
      lessThanOrEqualTo(icon.width * icon.height / 3),
    );
    expect(
      badge.right,
      lessThanOrEqualTo(tester.getRect(inDrawer('Inbox')).left),
    );
  });
}
