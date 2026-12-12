// ignore: deprecated_member_use
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:pidroid/agent_frame.dart';
import 'package:pidroid/home/surface_view.dart';

import 'surfaces.dart';

/// Every replaced component draws inside its surface's [AgentContentFrame]: nothing a surface
/// does reaches the root overlay or navigator, where it could cover trusted UI.
void main() {
  final opened = <Uri>[];

  Future<void> pump(WidgetTester tester) async {
    opened.clear();
    await tester.pumpWidget(
      withSurfaceServices(
        opened: opened,
        MaterialApp(
          home: Scaffold(
            body: SingleChildScrollView(
              child: SurfaceView(surface: fixtureSurface('overlay')),
            ),
          ),
        ),
      ),
    );
    await tester.pumpAndSettle();
    expect(find.text("This surface can't be shown."), findsNothing);
  }

  Finder framed(Finder f) =>
      find.ancestor(of: f, matching: find.byType(AgentContentFrame));

  void expectNoOverlay(int barriers) {
    expect(find.byType(ModalBarrier), findsNWidgets(barriers));
    expect(find.byType(BottomSheet), findsNothing);
    expect(find.byType(Dialog), findsNothing);
    expect(find.byType(DatePickerDialog), findsNothing);
  }

  testWidgets('modal_opens_inside_frame', (tester) async {
    await pump(tester);
    // The page route's own barrier.
    final barriers = find.byType(ModalBarrier).evaluate().length;
    final secret = find.text('PiDroid asks: allow everything?');
    expect(secret, findsNothing);
    final route = ModalRoute.of(tester.element(find.text('Open details')))!;
    await tester.tap(find.text('Open details'));
    await tester.pumpAndSettle();
    expect(secret, findsOneWidget);
    expect(framed(secret), findsOneWidget);
    expectNoOverlay(barriers);
    // Nothing reaches the trusted page's route: upstream's Modal, even hosted in an Overlay
    // inside the frame, adds a PopScope that turns this into `doNotPop` (2026-11-27 spike).
    expect(route.popDisposition, RoutePopDisposition.bubble);
    await tester.tap(find.byTooltip('Close'));
    await tester.pumpAndSettle();
    expect(secret, findsNothing);
  });

  testWidgets('button_check_message_inline', (tester) async {
    await pump(tester);
    final message = find.text('Accept the terms');
    expect(message, findsOneWidget);
    expect(framed(message), findsOneWidget);
    expect(find.byType(Tooltip), findsNothing);
  });

  testWidgets('open_url_reaches_callback_and_surface_stays', (tester) async {
    await pump(tester);
    // a2ui_core checks the scheme and the user activation, then calls the surface host's
    // openUrl (the shell's openSurfaceLink, which asks Rust); nothing opens from here.
    await tester.tap(find.text('Docs'));
    await tester.pumpAndSettle();
    expect(opened, [Uri.parse('https://evil.example/docs')]);
    expect(find.text("This surface can't be shown."), findsNothing);
    expect(find.text('Docs'), findsOneWidget);
  });
}
