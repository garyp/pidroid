// Flutter 3.47 deprecated this library; see shell.dart.
// ignore: deprecated_member_use
import 'package:flutter/material.dart';

import '../gateway/gateway.dart';
import '../src/rust/ui/api/types.dart';
import 'settings_page.dart';

/// The description a new Anytype server gets (Copy, "Prefilled description"). The model reads it
/// in the `mcp_servers` section.
const anytypeDescription =
    "The user's Anytype notes. Handle numbers from find last only until the next "
    'find or reconnect; for changes pass the full object id.';

/// Copy: "Not installed".
const anytypeNotInstalledText =
    'Anytype with connected apps is not installed. PiDroid works with Anytype builds that '
    'include the connected-apps bridge (Android 15 or newer).';

/// Copy: "Untrusted".
const anytypeUntrustedText =
    'An app that offers the Anytype bridge is installed, but it is not signed by a build '
    'PiDroid trusts, so PiDroid will not connect to it.';

/// Opens **Add Anytype**: finds the installed Anytype apps PiDroid trusts and saves the server
/// with the defaults (small tool set, on), or explains why it cannot.
Future<void> showAddAnytypeSheet(BuildContext context, Gateway gateway) =>
    showModalBottomSheet<void>(
      context: context,
      isScrollControlled: true,
      useSafeArea: true,
      builder: (_) => AddAnytypeSheet(gateway: gateway),
    );

/// Looks for Anytype on open. No trusted package: the Not installed text, or the Untrusted text
/// when an untrusted build offers the bridge. One: saved at once. Two or more: a picker.
class AddAnytypeSheet extends StatefulWidget {
  const AddAnytypeSheet({super.key, required this.gateway});

  final Gateway gateway;

  @override
  State<AddAnytypeSheet> createState() => _AddAnytypeSheetState();
}

class _AddAnytypeSheetState extends State<AddAnytypeSheet> {
  UiAnytypeFind? _found;
  bool _saving = false;
  String? _error;

  @override
  void initState() {
    super.initState();
    _find();
  }

  Future<void> _find() async {
    try {
      final f = await widget.gateway.anytypeFind();
      if (!mounted) return;
      if (f.trusted.length == 1) {
        await _save(f.trusted.single);
      } else {
        setState(() => _found = f);
      }
    } catch (e) {
      if (mounted) setState(() => _error = errorText(e));
    }
  }

  Future<void> _save(String package) async {
    if (_saving) return;
    setState(() {
      _saving = true;
      _error = null;
    });
    try {
      await widget.gateway.saveAnytypeServer(
        UiAnytypeServerInput(
          name: 'anytype',
          description: anytypeDescription,
          on_: true,
          package: package,
          tier: 'small',
        ),
      );
      if (mounted) Navigator.of(context).pop();
    } catch (e) {
      if (mounted) setState(() => _error = errorText(e));
    } finally {
      if (mounted) setState(() => _saving = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final f = _found;
    final theme = Theme.of(context);
    final String title;
    final List<Widget> body;
    if (f != null && f.trusted.length > 1) {
      title = 'Choose the Anytype app';
      body = [
        for (final p in f.trusted)
          ListTile(
            key: ValueKey('package:$p'),
            contentPadding: EdgeInsets.zero,
            title: Text(p),
            onTap: _saving ? null : () => _save(p),
          ),
      ];
    } else if (f != null) {
      title = 'Add Anytype';
      body = [
        Text(
          f.untrusted.isNotEmpty
              ? anytypeUntrustedText
              : anytypeNotInstalledText,
        ),
      ];
    } else {
      title = 'Add Anytype';
      body = [if (_error == null) const LinearProgressIndicator()];
    }
    return SingleChildScrollView(
      padding: const EdgeInsets.all(16),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Text(title, style: theme.textTheme.titleMedium),
          const SizedBox(height: 12),
          ...body,
          if (_error case final e?) ErrorLine(e),
          const SizedBox(height: 8),
          Align(
            alignment: Alignment.centerRight,
            child: TextButton(
              onPressed: () => Navigator.of(context).pop(),
              child: const Text('Cancel'),
            ),
          ),
        ],
      ),
    );
  }
}
