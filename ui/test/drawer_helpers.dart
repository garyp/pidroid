// ignore: deprecated_member_use
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';

/// Opens the shell's drawer with the app bar's hamburger (Material's `Open navigation menu`).
Future<void> openDrawer(WidgetTester tester) async {
  await tester.tap(find.byTooltip('Open navigation menu'));
  await tester.pumpAndSettle();
}

/// [text] in the open drawer.
Finder inDrawer(String text) => find.descendant(
  of: find.byType(NavigationDrawer),
  matching: find.text(text),
);

/// Opens the drawer and taps [destination] (`Home`, `Inbox`, `Chat`, `Settings`) in it.
Future<void> goTo(WidgetTester tester, String destination) async {
  await openDrawer(tester);
  await tester.tap(inDrawer(destination));
  await tester.pumpAndSettle();
}

/// [text] in the shell's app bar (its title).
Finder appBarText(String text) =>
    find.descendant(of: find.byType(AppBar), matching: find.text(text));
