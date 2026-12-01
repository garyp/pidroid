// ignore: deprecated_member_use
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:pidroid/agent_frame.dart';

void main() {
  testWidgets('frame_caps_height', (tester) async {
    tester.view.physicalSize = const Size(400, 800);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: ListView(
            children: [
              AgentContentFrame(
                child: Column(
                  children: [
                    const Text('top'),
                    const SizedBox(height: 3000),
                    const Text('bottom'),
                  ],
                ),
              ),
            ],
          ),
        ),
      ),
    );
    final frame = find.byType(AgentContentFrame);
    final rect = tester.getRect(frame);
    // min(560, 60 % of 800) = 480.
    expect(rect.height, lessThanOrEqualTo(480));
    // The border is drawn by the frame's own box, so its bottom edge is on screen.
    final border = find.descendant(
      of: frame,
      matching: find.byType(DecoratedBox),
    );
    expect(tester.getRect(border.first).bottom, lessThan(800));
    expect(tester.getRect(border.first).height, lessThanOrEqualTo(480));
    // The child scrolls inside the frame.
    final inner = find.descendant(
      of: frame,
      matching: find.byType(SingleChildScrollView),
    );
    expect(inner, findsOneWidget);
    expect(find.text('bottom').hitTestable(), findsNothing);
    await tester.drag(inner, const Offset(0, -3200));
    await tester.pumpAndSettle();
    expect(find.text('bottom').hitTestable(), findsOneWidget);
    expect(tester.getRect(frame), rect);
  });

  testWidgets('uncapped_frame_sizes_to_content', (tester) async {
    tester.view.physicalSize = const Size(400, 800);
    tester.view.devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    await tester.pumpWidget(
      const MaterialApp(
        home: Scaffold(
          body: SingleChildScrollView(
            child: AgentContentFrame(
              capped: false,
              child: Column(
                children: [Text('top'), SizedBox(height: 3000), Text('bottom')],
              ),
            ),
          ),
        ),
      ),
    );
    final frame = find.byType(AgentContentFrame);
    expect(tester.getRect(frame).height, greaterThan(3000));
    expect(
      find.descendant(of: frame, matching: find.byType(SingleChildScrollView)),
      findsNothing,
    );
  });
}
