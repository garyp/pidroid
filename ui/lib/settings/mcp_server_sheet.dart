// Flutter 3.47 deprecated this library; see shell.dart.
// ignore: deprecated_member_use
import 'package:flutter/material.dart';

import '../gateway/gateway.dart';
import '../src/rust/ui/api/types.dart';
import 'settings_page.dart';

/// Opens the add sheet, or the edit sheet for [editing].
Future<void> showMcpServerSheet(
  BuildContext context,
  Gateway gateway, {
  UiMcpServer? editing,
}) => showModalBottomSheet<void>(
  context: context,
  isScrollControlled: true,
  useSafeArea: true,
  builder: (_) => McpServerSheet(gateway: gateway, editing: editing),
);

/// Add or edit one MCP server. `Authentication` is `None`, `Token` or `Sign in` (an Anytype
/// server is never edited here). `Token` shows the token fields: the token field is never
/// prefilled, and Rust keeps the saved token unless a new one is typed or **Remove token** is
/// chosen. `Sign in` shows an optional `Client ID`; the sign-in itself starts from the server's
/// page. A refused save shows Rust's text under the form. Every tool of a new server asks;
/// read-only tools are allowed on the server page, once its tools are listed (Phase 4 F5).
class McpServerSheet extends StatefulWidget {
  const McpServerSheet({super.key, required this.gateway, this.editing});

  final Gateway gateway;
  final UiMcpServer? editing;

  @override
  State<McpServerSheet> createState() => _McpServerSheetState();
}

class _McpServerSheetState extends State<McpServerSheet> {
  late final _name = TextEditingController(text: widget.editing?.name);
  late final _url = TextEditingController(text: widget.editing?.url);
  late final _description = TextEditingController(
    text: widget.editing?.description,
  );
  final _token = TextEditingController();
  late final _header = TextEditingController(
    text: widget.editing?.authHeader ?? 'Authorization',
  );
  late final _clientId = TextEditingController(text: widget.editing?.clientId);

  /// `none`, `token` or `oauth` (`Sign in`).
  late String _auth = switch (widget.editing?.authKind) {
    final k? when _authChoices.containsKey(k) => k,
    _ => 'none',
  };
  late bool _on = widget.editing?.on_ ?? true;
  late bool _local = widget.editing?.localNetwork ?? false;
  bool _clearToken = false;
  bool _busy = false;
  String? _error;

  @override
  void dispose() {
    _name.dispose();
    _url.dispose();
    _description.dispose();
    _token.dispose();
    _header.dispose();
    _clientId.dispose();
    super.dispose();
  }

  Future<void> _save() async {
    if (_busy) return;
    setState(() {
      _busy = true;
      _error = null;
    });
    final auth = _auth;
    // Only the chosen kind's fields are sent: a token typed before switching away is dropped.
    final token = auth == 'token' ? _token.text : '';
    final clearToken = auth == 'token' && _clearToken && token.isEmpty;
    final clientId = _clientId.text.trim();
    try {
      await widget.gateway.saveMcpServer(
        UiMcpServerInput(
          originalName: widget.editing?.name,
          name: _name.text.trim(),
          url: _url.text.trim(),
          description: _description.text.trim(),
          on_: _on,
          localNetwork: _local,
          authKind: auth,
          authHeader: _header.text.trim(),
          clientId: auth == 'oauth' && clientId.isNotEmpty ? clientId : null,
          token: token.isEmpty ? null : token,
          clearToken: clearToken,
        ),
      );
      if (mounted) Navigator.of(context).pop();
    } catch (e) {
      // A refusal is Rust's text; anything else (a bridge failure) is shown too.
      if (mounted) setState(() => _error = errorText(e));
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final editing = widget.editing;
    // A token is stored only for a Token server: an oauth server's `hasToken` is its sign-in,
    // which a switch to Token replaces (Rust deletes it on save).
    final savedToken =
        editing != null && editing.authKind == 'token' && editing.hasToken;
    final header = _header.text.trim().isEmpty
        ? 'Authorization'
        : _header.text.trim();
    return Padding(
      padding: EdgeInsets.only(bottom: MediaQuery.viewInsetsOf(context).bottom),
      child: SingleChildScrollView(
        padding: const EdgeInsets.all(16),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Text(
              editing == null ? 'Add MCP server' : 'Edit ${editing.name}',
              style: Theme.of(context).textTheme.titleMedium,
            ),
            const SizedBox(height: 12),
            TextField(
              controller: _name,
              readOnly: editing != null,
              autocorrect: false,
              decoration: const InputDecoration(
                labelText: 'Name',
                helperText: 'Letters, digits, - and _. Tools appear as mcp__<name>__<tool>.',
                helperMaxLines: 2,
              ),
            ),
            TextField(
              controller: _url,
              autocorrect: false,
              keyboardType: TextInputType.url,
              decoration: const InputDecoration(labelText: 'Server URL'),
            ),
            TextField(
              controller: _description,
              decoration: const InputDecoration(
                labelText: 'Description (optional)',
                helperText:
                    'One line telling the agent what this server is for.',
                helperMaxLines: 2,
              ),
            ),
            const SizedBox(height: 16),
            Text(
              'Authentication',
              style: Theme.of(context).textTheme.labelLarge,
            ),
            const SizedBox(height: 8),
            SegmentedButton<String>(
              key: const ValueKey('authentication'),
              showSelectedIcon: false,
              segments: [
                for (final MapEntry(:key, :value) in _authChoices.entries)
                  ButtonSegment(value: key, label: Text(value)),
              ],
              selected: {_auth},
              onSelectionChanged: (v) => setState(() => _auth = v.single),
            ),
            if (_auth == 'token') ...[
              if (savedToken)
                Row(
                  children: [
                    Expanded(
                      child: Text(
                        _clearToken
                            ? 'The saved token is removed when you save'
                            : 'A token is saved',
                      ),
                    ),
                    TextButton(
                      onPressed: () =>
                          setState(() => _clearToken = !_clearToken),
                      child: Text(_clearToken ? 'Keep token' : 'Remove token'),
                    ),
                  ],
                ),
              TextField(
                controller: _token,
                obscureText: true,
                autocorrect: false,
                enableSuggestions: false,
                decoration: InputDecoration(
                  labelText: 'Token (optional)',
                  helperText: savedToken
                      ? 'Sent only to this server, in the $header header. '
                            'Leave empty to keep the saved token.'
                      : 'Sent only to this server, in the $header header.',
                  helperMaxLines: 3,
                ),
              ),
              TextField(
                controller: _header,
                autocorrect: false,
                onChanged: (_) => setState(() {}),
                decoration: const InputDecoration(labelText: 'Token header'),
              ),
            ],
            if (_auth == 'oauth')
              TextField(
                controller: _clientId,
                autocorrect: false,
                enableSuggestions: false,
                decoration: const InputDecoration(
                  labelText: 'Client ID',
                  helperText:
                      "Optional. A client ID you registered with the server's sign-in "
                      'service for the redirect address http://127.0.0.1/callback.',
                  helperMaxLines: 3,
                ),
              ),
            SwitchListTile(
              contentPadding: EdgeInsets.zero,
              title: const Text('On'),
              value: _on,
              onChanged: (v) => setState(() => _on = v),
            ),
            SwitchListTile(
              contentPadding: EdgeInsets.zero,
              title: const Text('On my local network'),
              subtitle: const Text(
                'Lets PiDroid reach this URL on a private or local address.',
              ),
              value: _local,
              onChanged: (v) => setState(() => _local = v),
            ),
            if (_error case final e?) ErrorLine(e),
            const SizedBox(height: 8),
            Row(
              mainAxisAlignment: MainAxisAlignment.end,
              children: [
                TextButton(
                  onPressed: () => Navigator.of(context).pop(),
                  child: const Text('Cancel'),
                ),
                const SizedBox(width: 8),
                FilledButton(
                  onPressed: _busy ? null : _save,
                  child: const Text('Save'),
                ),
              ],
            ),
          ],
        ),
      ),
    );
  }
}

/// The sheet's `Authentication` choices (Copy), by `auth_kind`.
const _authChoices = {'none': 'None', 'token': 'Token', 'oauth': 'Sign in'};
