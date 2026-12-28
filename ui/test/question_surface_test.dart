// The surface `ask_user` sends must render in the app's own A2UI renderer, which validates more
// strictly than the runtime does.
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:pidroid/catalog.dart';
import 'package:pidroid/conversation/ui_slots.dart';
import 'package:pidroid/src/rust/ui/api/types.dart';

import 'surfaces.dart';

void main() {
  testWidgets('the question surface renders with its choices', (tester) async {
    final surface = fixtureSurface('ask-user');
    await tester.pumpWidget(
      withSurfaceServices(
        MaterialApp(
          home: Scaffold(
            body: UiCustomInputView(
              input: UiCustomInput(
                runId: '1',
                ext: 'ask-user',
                asker: 'Assistant',
                fromTool: false,
                n: 1,
                catalogId: surface.catalogId,
                componentsJson: surface.componentsJson,
                dataJson: surface.dataJson,
              ),
              conversationId: '1',
              onCancel: () {},
              room: 800,
            ),
          ),
        ),
      ),
    );
    await tester.pumpAndSettle();
    expect(find.text("This surface can't be shown."), findsNothing);
    expect(find.text('Which colour?'), findsOneWidget);
    expect(find.text('red'), findsOneWidget);
    expect(find.text('Send'), findsOneWidget);

    OutlinedButton send() => tester.widget<OutlinedButton>(
      find.ancestor(
        of: find.text('Send'),
        matching: find.byType(OutlinedButton),
      ),
    );
    expect(send().onPressed, isNull);
    // A disabled button's label is greyed with its border.
    Opacity label() => tester.widget<Opacity>(
      find
          .ancestor(of: find.text('Send'), matching: find.byType(Opacity))
          .first,
    );
    expect(label().opacity, disabledLabelOpacity);
    await tester.enterText(find.byType(TextField), '  ');
    await tester.pump();
    expect(send().onPressed, isNull);
    expect(find.text('This field is required.'), findsNothing);
    await tester.enterText(find.byType(TextField), 'blue');
    await tester.pump();
    expect(send().onPressed, isNotNull);
    expect(label().opacity, 1);
  });
}
