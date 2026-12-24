import 'dart:convert';

import 'package:flutter/services.dart';
import 'package:intl/intl.dart';
import 'package:material_ui/material_ui.dart';

import '../gateway/gateway.dart';
import '../host.dart';
import '../src/rust/ui/api.dart';
import '../src/rust/ui/api/types.dart';
import '../trusted/shield.dart';
import 'settings_page.dart';

/// Bytes in one MB of the Budgets field and the budget line (a MiB, `1 << 20`).
const bytesPerMb = 1 << 20;

/// Settings → Budgets: the budget line (Rust's `UiBudget.budgetLine`: what the saved limits stop,
/// and that they are no limit in money), today's model requests and bytes against their limits,
/// the session's spend per model and per tool (from the runtime's `usage_json`: plain text, never trusted),
/// and the two daily limits (empty: unlimited) with **Save**: requests, and whole MB
/// ([bytesPerMb] bytes each, so the line shows the field's number; preflight F19). Holds the
/// overlay shield ([CardShield]) on [host] while open (Decision 15, amended): saving raises a
/// limit.
class BudgetPage extends StatefulWidget {
  const BudgetPage({super.key, required this.gateway, required this.host});

  final Gateway gateway;
  final Host host;

  @override
  State<BudgetPage> createState() => _BudgetPageState();
}

class _BudgetPageState extends State<BudgetPage> {
  final _requests = TextEditingController();
  final _bytes = TextEditingController();
  UiBudget? _budget;
  String? _error;
  String? _saved;
  bool _busy = false;

  @override
  void initState() {
    super.initState();
    CardShield.acquire(widget.host);
    _load(fill: true);
  }

  @override
  void didUpdateWidget(covariant BudgetPage old) {
    super.didUpdateWidget(old);
    if (old.host != widget.host) {
      CardShield.acquire(widget.host);
      CardShield.release(old.host);
    }
  }

  @override
  void dispose() {
    CardShield.release(widget.host);
    _requests.dispose();
    _bytes.dispose();
    super.dispose();
  }

  Future<void> _load({bool fill = false}) async {
    try {
      final b = await widget.gateway.budget();
      if (!mounted) return;
      setState(() {
        _budget = b;
        if (fill) {
          _requests.text = b.limitRequests?.toString() ?? '';
          _bytes.text = switch (b.limitBytes) {
            final bytes? => (bytes ~/ bytesPerMb).toString(),
            null => '',
          };
        }
      });
    } on UiError catch (e) {
      if (mounted) setState(() => _error = e.message);
    }
  }

  static int? _limit(String text) =>
      text.trim().isEmpty ? null : int.tryParse(text.trim());

  Future<void> _save() async {
    if (_busy) return;
    final requests = _limit(_requests.text);
    final mb = _limit(_bytes.text);
    // Over this, the bytes would not fit Rust's i64.
    const maxMb = 0x7fffffffffffffff ~/ bytesPerMb;
    if (mb != null && mb > maxMb) {
      setState(() => _error = 'Enter at most $maxMb MB, or leave it empty.');
      return;
    }
    final bytes = mb == null ? null : mb * bytesPerMb;
    if ((requests == null && _requests.text.trim().isNotEmpty) ||
        (mb == null && _bytes.text.trim().isNotEmpty)) {
      setState(() => _error = 'Enter a whole number, or leave it empty.');
      return;
    }
    setState(() {
      _busy = true;
      _error = null;
      _saved = null;
    });
    try {
      await widget.gateway.setBudgetLimits(requests: requests, bytes: bytes);
      if (mounted) setState(() => _saved = 'Limits saved.');
    } on UiError catch (e) {
      if (mounted) setState(() => _error = e.message);
    } finally {
      if (mounted) setState(() => _busy = false);
    }
    await _load();
  }

  @override
  Widget build(BuildContext context) {
    final b = _budget;
    final theme = Theme.of(context);
    final n = NumberFormat.decimalPattern();
    String of(int used, int? limit) =>
        '${n.format(used)} of ${limit == null ? 'no limit' : n.format(limit)}';
    return SectionScaffold(
      title: 'Budgets',
      body: ListView(
        padding: const EdgeInsets.all(16),
        children: [
          if (b != null) ...[
            Text(b.budgetLine),
            const SizedBox(height: 16),
            Text('Today (${b.day})', style: theme.textTheme.titleMedium),
            const SizedBox(height: 4),
            Text('Requests: ${of(b.requests, b.limitRequests)}'),
            Text('Bytes: ${of(b.bytes, b.limitBytes)}'),
            const SizedBox(height: 16),
            Text('Spend this session', style: theme.textTheme.titleMedium),
            const SizedBox(height: 4),
            for (final line in usageLines(b.usageJson)) Text(line),
          ],
          const SizedBox(height: 16),
          Text('Daily limits', style: theme.textTheme.titleMedium),
          const SizedBox(height: 8),
          for (final (controller, label) in [
            (_requests, 'Requests per day'),
            (_bytes, 'MB per day'),
          ]) ...[
            TextField(
              controller: controller,
              keyboardType: TextInputType.number,
              inputFormatters: [FilteringTextInputFormatter.digitsOnly],
              decoration: InputDecoration(
                labelText: label,
                hintText: 'Empty: no limit',
                border: const OutlineInputBorder(),
              ),
            ),
            const SizedBox(height: 12),
          ],
          Align(
            alignment: AlignmentDirectional.centerEnd,
            child: FilledButton(
              onPressed: _busy ? null : _save,
              child: const Text('Save'),
            ),
          ),
          if (_saved case final saved?) Text(saved),
          if (_error case final error?) ErrorLine(error),
        ],
      ),
    );
  }
}

/// A spend row's name on one line: tools and models name themselves, so control
/// and direction characters are blanked. Codemode's tools lose their prefix.
String _name(String key, String suffix) {
  final name = key.replaceAll(
    RegExp(r'[\x00-\x1f\x7f-\x9f\u2028-\u202e\u2066-\u2069]'),
    ' ',
  );
  const prefix = 'pi.codemode.';
  return suffix.isNotEmpty && name.startsWith(prefix)
      ? name.substring(prefix.length)
      : name;
}

/// The runtime's usage (`{models: {"<provider>/<model>": {input, output, cost: {total}}}}`)
/// as one line per model and per tool. It is untrusted: unexpected shapes are skipped, not trusted.
List<String> usageLines(String json) {
  Object? usage;
  try {
    usage = jsonDecode(json);
  } on FormatException {
    return const ['Spend is not available.'];
  }
  final models = usage is Map<String, Object?> ? usage['models'] : null;
  final tools = usage is Map<String, Object?> ? usage['tools'] : null;
  final n = NumberFormat.decimalPattern();
  String count(Object? v) => v is num ? n.format(v) : '?';
  final lines = [
    for (final (spend, suffix) in [(models, ''), (tools, ' (tool)')])
      if (spend is Map<String, Object?>)
        for (final MapEntry(:key, :value) in spend.entries)
          if (value is Map<String, Object?>)
            '${_name(key, suffix)}$suffix: '
                '${count(value['input'])} in, '
                '${count(value['output'])} out'
                '${switch (value['cost']) {
                  {'total': final num total} when total > 0 && total.isFinite => total < 0.0001 ? ', <\$0.0001' : ', \$${total.toStringAsFixed(4)}',
                  _ => '',
                }}',
  ];
  return lines.isEmpty ? const ['No model use yet.'] : lines;
}
