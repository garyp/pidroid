import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:pidroid/conversation/conversation_list_page.dart';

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

/// Opens the drawer and taps [destination] (`Home`, `Inbox`, `Chat`, `Settings`) in it. For
/// `Chat`, the drawer's Chats opens the conversation list: the shown conversation (else the
/// first) is picked there.
Future<void> goTo(WidgetTester tester, String destination) async {
  await openDrawer(tester);
  await tester.tap(inDrawer(destination == 'Chat' ? 'Chats' : destination));
  await tester.pumpAndSettle();
  final list = find.byType(ConversationListPage);
  if (destination != 'Chat' || list.evaluate().isEmpty) return;
  final tiles = find.descendant(
    of: list,
    matching: find.byType(ConversationTile),
  );
  final shown = find.descendant(
    of: list,
    matching: find.byWidgetPredicate(
      (w) => w is ConversationTile && w.selected,
    ),
  );
  await tester.tap(shown.evaluate().isEmpty ? tiles.first : shown);
  await tester.pumpAndSettle();
}

/// [text] in the shell's app bar (its title).
Finder appBarText(String text) =>
    find.descendant(of: find.byType(AppBar), matching: find.text(text));
