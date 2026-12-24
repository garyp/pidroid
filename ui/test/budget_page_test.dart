import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:pidroid/settings/budget_page.dart';
import 'package:pidroid/src/rust/ui/api/types.dart';

import 'fake_gateway.dart';
import 'settings_test.dart' show pumpPage;

void main() {
  test('usage_lines_list_tool_spend', () {
    expect(
      usageLines(
        '{"models":{},"tools":{"web_search":{"input":1200,"output":45,'
        '"cacheRead":300,"cost":{"total":0.5}}}}',
      ),
      ['web_search (tool): 1,200 in, 45 out, \$0.5000'],
    );
    // A code script's model calls, and a cost that is not known.
    expect(
      usageLines(
        '{"models":{},"tools":{"pi.codemode.models.classify":'
        '{"input":10,"output":2,"cost":{"total":0}}}}',
      ),
      ['models.classify (tool): 10 in, 2 out'],
    );
    // Names cannot add lines, only a tool's prefix is dropped, and a tiny or
    // unbounded cost is not shown as a figure it is not.
    expect(
      usageLines(
        '{"models":{"a/pi.codemode.x":{"input":1,"output":1,'
        '"cost":{"total":0.00001}}},'
        '"tools":{"t\\nfake: 9 in\\u202e":{"input":1,"output":1,'
        '"cost":{"total":1e999}}}}',
      ),
      [
        'a/pi.codemode.x: 1 in, 1 out, <\$0.0001',
        't fake: 9 in  (tool): 1 in, 1 out',
      ],
    );
    expect(usageLines('{"models":{},"tools":{}}'), ['No model use yet.']);
  });

  testWidgets('budget_line_shown', (tester) async {
    await pumpPage(
      tester,
      BudgetPage(gateway: FakeGateway(), host: FakeHost()),
    );
    expect(find.text(defaultBudgetLine), findsOneWidget);
  });

  testWidgets('bytes_field_in_mb', (tester) async {
    final gateway = FakeGateway();
    await pumpPage(tester, BudgetPage(gateway: gateway, host: FakeHost()));
    final requests = find.widgetWithText(TextField, 'Requests per day');
    final mb = find.widgetWithText(TextField, 'MB per day');
    // Filled from the limits: 100 MiB shows as 100.
    expect(tester.widget<TextField>(requests).controller!.text, '300');
    expect(tester.widget<TextField>(mb).controller!.text, '100');
    await tester.tap(find.text('Save'));
    await tester.pumpAndSettle();
    expect(gateway.calls, contains('setBudgetLimits(300, 104857600)'));
    await tester.enterText(mb, '2048');
    await tester.tap(find.text('Save'));
    await tester.pumpAndSettle();
    expect(gateway.calls, contains('setBudgetLimits(300, 2147483648)'));
  });

  testWidgets('mb_over_i64_refused', (tester) async {
    final gateway = FakeGateway()
      ..nextBudget = const UiBudget(
        day: '2026-11-27',
        requests: 0,
        bytes: 0,
        budgetLine: defaultBudgetLine,
        usageJson: '{}',
      );
    await pumpPage(tester, BudgetPage(gateway: gateway, host: FakeHost()));
    await tester.enterText(
      find.widgetWithText(TextField, 'MB per day'),
      '9999999999999',
    );
    await tester.tap(find.text('Save'));
    await tester.pumpAndSettle();
    expect(find.textContaining('Enter at most'), findsOneWidget);
    expect(
      gateway.calls.where((c) => c.startsWith('setBudgetLimits')),
      isEmpty,
    );
  });
}
