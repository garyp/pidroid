// Flutter 3.47 deprecated this library; see shell.dart.
// ignore: deprecated_member_use
import 'package:flutter/material.dart';

import '../gateway/gateway.dart';
import '../host.dart';
import '../src/rust/ui/api/types.dart';
import '../trusted/arming.dart';
import '../trusted/shield.dart';
import 'mcp_servers_page.dart';
import 'settings_page.dart';

/// Copy: "Cooldown".
const anytypeCooldownText =
    'Anytype did not show its approval. Wait half a minute and try again.';

/// Copy: "Scope note".
const anytypeScopeNote =
    'Anytype decides which spaces PiDroid can see and whether it can change them. '
    'PiDroid also asks before each change.';

/// The state line of an Anytype server (Rust's `anytype_line`; the usual connected line for
/// `ready`; `Off` while the server is off).
String anytypeLine(UiMcpServer s) {
  if (!s.on_) return 'Off';
  if (s.anytypeState == 'ready') {
    return 'Connected · ${s.tools.length} ${s.tools.length == 1 ? 'tool' : 'tools'}';
  }
  return s.anytypeLine ?? 'Not connected';
}

/// The Anytype server page: the state and its action, **Manage in Anytype**, the scope note,
/// the **Tool set**, Phase 4's read-only toggle and tools, and **Delete**. There is no URL or
/// token. It holds the overlay shield while open (Approve grants PiDroid access to Anytype's
/// data; Decision 15).
class AnytypeView extends StatefulWidget {
  const AnytypeView({
    super.key,
    required this.server,
    required this.gateway,
    required this.host,
  });

  /// The server when the page opened; the page follows the live list afterwards.
  final UiMcpServer server;
  final Gateway gateway;
  final Host host;

  @override
  State<AnytypeView> createState() => _AnytypeViewState();
}

class _AnytypeViewState extends State<AnytypeView>
    with McpServersLive<AnytypeView> {
  String? _error;
  bool _busy = false;
  bool _cooldown = false;

  @override
  Gateway get gateway => widget.gateway;

  @override
  void initState() {
    super.initState();
    CardShield.acquire(widget.host);
    startWatching();
  }

  @override
  void didUpdateWidget(covariant AnytypeView old) {
    super.didUpdateWidget(old);
    if (old.host != widget.host) {
      CardShield.acquire(widget.host);
      CardShield.release(old.host);
    }
  }

  @override
  void dispose() {
    stopWatching();
    CardShield.release(widget.host);
    super.dispose();
  }

  UiMcpServer get _server =>
      servers?.where((s) => s.name == widget.server.name).firstOrNull ??
      widget.server;

  Future<void> _run(Future<void> Function() action) async {
    if (_busy) return;
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      await action();
    } catch (e) {
      if (mounted) setState(() => _error = errorText(e));
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  /// Opens Anytype's approval screen. Whatever it answers (or if it fails), Rust is told, since
  /// it connects either way. The page may be gone by then: the Rust call still goes out, and the
  /// widget is touched only while mounted.
  Future<void> _approve(UiMcpServer s) async {
    if (_busy) return;
    final pkg = s.package ?? '';
    final name = s.name;
    final host = widget.host;
    final gateway = widget.gateway;
    setState(() {
      _busy = true;
      _error = null;
      _cooldown = false;
    });
    final watch = Stopwatch()..start();
    var ok = false;
    String? hostError;
    try {
      ok = await host.anytypeApprove(pkg);
    } catch (e) {
      hostError = errorText(e);
    }
    watch.stop();
    String? doneError;
    try {
      await gateway.anytypeApprovalDone(name, ok);
    } catch (e) {
      doneError = errorText(e);
    }
    if (!mounted) return;
    setState(() {
      _busy = false;
      // A refusal that comes back at once is Anytype's denial cooldown.
      _cooldown = !ok && hostError == null && watch.elapsedMilliseconds < 1000;
      _error = hostError ?? doneError;
    });
  }

  Future<void> _open(String pkg, String kind) async {
    try {
      await widget.host.anytypeOpen(pkg, kind);
    } catch (e) {
      if (mounted) setState(() => _error = errorText(e));
    }
  }

  Future<void> _setTier(UiMcpServer s, String tier) async {
    if (tier == s.tier || s.package == null) return;
    final ok = await showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        title: const Text('Change the tool set?'),
        content: const Text(
          "PiDroid forgets this server's allowed tools and asks again.",
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(context, false),
            child: const Text('Cancel'),
          ),
          FilledButton(
            onPressed: () => Navigator.pop(context, true),
            child: const Text('Change'),
          ),
        ],
      ),
    );
    if (ok != true || !mounted) return;
    await _run(
      () => widget.gateway.saveAnytypeServer(
        UiAnytypeServerInput(
          originalName: s.name,
          name: s.name,
          description: s.description,
          on_: s.on_,
          package: s.package!,
          tier: tier,
        ),
      ),
    );
  }

  Future<void> _delete(UiMcpServer s) async {
    final ok = await showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        title: Text('Delete ${s.name}?'),
        content: Text('Delete ${s.name}? Its permissions are removed too.'),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(context, false),
            child: const Text('Cancel'),
          ),
          FilledButton(
            onPressed: () => Navigator.pop(context, true),
            child: const Text('Delete'),
          ),
        ],
      ),
    );
    if (ok != true || !mounted) return;
    await _run(() async {
      await widget.gateway.removeMcpServer(s.name);
      if (mounted) Navigator.of(context).pop();
    });
  }

  @override
  Widget build(BuildContext context) {
    final s = _server;
    final state = s.anytypeState;
    final pkg = s.package ?? '';
    final reconnect =
        s.on_ &&
        const {
          'idle',
          'failed',
          'not-installed',
          'untrusted',
          'not-signed-in',
        }.contains(state);
    final tier = s.tier ?? 'small';
    return SectionScaffold(
      title: s.name,
      body: ListView(
        padding: const EdgeInsets.all(16),
        children: [
          if (loadError case final e?) ErrorLine(e),
          if (_error case final e?) ErrorLine(e),
          if (s.description.isNotEmpty) Text(s.description),
          const SizedBox(height: 8),
          Text(anytypeLine(s), key: const ValueKey('anytypeLine')),
          if (_cooldown) const Text(anytypeCooldownText),
          const SizedBox(height: 8),
          if (s.on_ && state == 'approval-needed')
            ArmedButtons(
              // The page holds the shield itself.
              contentKey: 'anytype-approve:$pkg',
              builder: (context, armed) => Align(
                alignment: Alignment.centerLeft,
                child: FilledButton(
                  onPressed: armed && !_busy ? () => _approve(s) : null,
                  child: const Text('Allow PiDroid in Anytype'),
                ),
              ),
            ),
          Wrap(
            spacing: 8,
            children: [
              if (s.on_ && state == 'not-signed-in')
                OutlinedButton(
                  onPressed: _busy ? null : () => _open(pkg, 'launch'),
                  child: const Text('Open Anytype'),
                ),
              if (reconnect)
                OutlinedButton(
                  onPressed: _busy
                      ? null
                      : () => _run(
                          () => widget.gateway.reconnectMcpServer(s.name),
                        ),
                  child: const Text('Reconnect'),
                ),
              OutlinedButton(
                onPressed: _busy ? null : () => _open(pkg, 'manage'),
                child: const Text('Manage in Anytype'),
              ),
              OutlinedButton(
                onPressed: _busy ? null : () => _delete(s),
                child: const Text('Delete'),
              ),
            ],
          ),
          const SizedBox(height: 8),
          const Text(anytypeScopeNote),
          const SizedBox(height: 16),
          Text('Tool set', style: Theme.of(context).textTheme.titleSmall),
          RadioGroup<String>(
            groupValue: tier,
            onChanged: (v) {
              if (v != null && !_busy) _setTier(s, v);
            },
            child: const Column(
              children: [
                RadioListTile<String>(
                  key: ValueKey('tier:small'),
                  contentPadding: EdgeInsets.zero,
                  title: Text('Small (recommended)'),
                  value: 'small',
                ),
                RadioListTile<String>(
                  key: ValueKey('tier:large'),
                  contentPadding: EdgeInsets.zero,
                  title: Text('Large'),
                  value: 'large',
                ),
                RadioListTile<String>(
                  key: ValueKey('tier:full'),
                  contentPadding: EdgeInsets.zero,
                  title: Text('Full'),
                  value: 'full',
                ),
              ],
            ),
          ),
          McpServerDetails(
            server: s,
            busy: _busy,
            onReadOnlyAuto: (v) => _run(
              () => widget.gateway.setMcpReadOnlyAuto(s.name, v, s.shown),
            ),
          ),
        ],
      ),
    );
  }
}
