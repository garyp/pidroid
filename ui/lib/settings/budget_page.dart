import 'dart:convert';

// Flutter 3.47 deprecated this library; see shell.dart.
// ignore: deprecated_member_use
import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:intl/intl.dart';

import '../gateway/gateway.dart';
import '../host.dart';
import '../src/rust/ui/api.dart';
import '../src/rust/ui/api/types.dart';
import '../trusted/shield.dart';
import 'settings_page.dart';

/// Settings → Budgets: today's model requests and bytes against their limits, the session's
/// spend per model (from the runtime's `usage_json`: plain text, never trusted), and the two
/// daily limits (empty: unlimited) with **Save**. Holds the overlay shield ([CardShield]) on
/// [host] while open (Decision 15, amended): saving raises a limit.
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
          _bytes.text = b.limitBytes?.toString() ?? '';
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
    final bytes = _limit(_bytes.text);
    if ((requests == null && _requests.text.trim().isNotEmpty) ||
        (bytes == null && _bytes.text.trim().isNotEmpty)) {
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
            (_bytes, 'Bytes per day'),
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

/// The runtime's usage (`{models: {"<provider>/<model>": {input, output, cost: {total}}}}`)
/// as one line per model. It is untrusted: unexpected shapes are skipped, not trusted.
List<String> usageLines(String json) {
  Object? usage;
  try {
    usage = jsonDecode(json);
  } on FormatException {
    return const ['Spend is not available.'];
  }
  final models = usage is Map<String, Object?> ? usage['models'] : null;
  if (models is! Map<String, Object?> || models.isEmpty) {
    return const ['No model use yet.'];
  }
  final n = NumberFormat.decimalPattern();
  String count(Object? v) => v is num ? n.format(v) : '?';
  return [
    for (final MapEntry(:key, :value) in models.entries)
      if (value is Map<String, Object?>)
        '$key: ${count(value['input'])} in, ${count(value['output'])} out'
            '${switch (value['cost']) {
              {'total': final num total} => ', \$${total.toStringAsFixed(4)}',
              _ => '',
            }}',
  ];
}
