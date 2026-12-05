import 'dart:async';

// Flutter 3.47 deprecated this library; see shell.dart.
// ignore: deprecated_member_use
import 'package:flutter/material.dart';

import '../agent_frame.dart';
import '../gateway/gateway.dart';
import '../src/rust/ui/api/types.dart';
import 'mcp_server_sheet.dart';
import 'settings_page.dart';

/// Settings → MCP servers: one tile per server (name, URL, state), **Add server**, and a
/// server view with its tools and **Reconnect**, **Edit**, **Delete**. Name, URL and
/// description are the user's; the connection error and every tool name, title and description
/// come from the runtime or the server (untrusted) and are drawn only inside
/// [AgentContentFrame].
class McpServersPage extends StatefulWidget {
  const McpServersPage({super.key, required this.gateway});

  final Gateway gateway;

  @override
  State<McpServersPage> createState() => _McpServersPageState();
}

/// Keeps a live list of the servers: the initial read, then each watch event.
mixin _McpServersLive<T extends StatefulWidget> on State<T> {
  Gateway get gateway;
  List<UiMcpServer>? servers;
  String? loadError;
  StreamSubscription<List<UiMcpServer>>? _sub;

  /// A later list clears an earlier load error; nothing changes once the page is gone.
  void startWatching() {
    _sub = gateway.watchMcpServers().listen(
      (l) {
        if (!mounted) return;
        setState(() {
          servers = l;
          loadError = null;
        });
      },
      onError: (Object e) {
        if (mounted) setState(() => loadError = errorText(e));
      },
    );
    gateway.mcpServers().then(
      (l) {
        if (mounted && servers == null) {
          setState(() {
            servers = l;
            loadError = null;
          });
        }
      },
      onError: (Object e) {
        if (mounted) setState(() => loadError = errorText(e));
      },
    );
  }

  void stopWatching() => _sub?.cancel();
}

class _McpServersPageState extends State<McpServersPage>
    with _McpServersLive<McpServersPage> {
  @override
  Gateway get gateway => widget.gateway;

  @override
  void initState() {
    super.initState();
    startWatching();
  }

  @override
  void dispose() {
    stopWatching();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final list = servers;
    return Scaffold(
      appBar: AppBar(title: const Text('MCP servers')),
      floatingActionButton: FloatingActionButton.extended(
        onPressed: () => showMcpServerSheet(context, widget.gateway),
        icon: const Icon(Icons.add),
        label: const Text('Add server'),
      ),
      body: SafeArea(
        child: ListView(
          padding: const EdgeInsets.fromLTRB(16, 16, 16, 88),
          children: [
            if (loadError case final e?) ErrorLine(e),
            if (list != null && list.isEmpty)
              const Text(
                'No MCP servers yet. Add one to give the agent its tools.',
              ),
            for (final s in list ?? const <UiMcpServer>[])
              Card(
                key: ValueKey(s.name),
                child: InkWell(
                  onTap: () => Navigator.of(context).push(
                    MaterialPageRoute<void>(
                      builder: (_) =>
                          McpServerView(gateway: widget.gateway, name: s.name),
                    ),
                  ),
                  child: Padding(
                    padding: const EdgeInsets.all(12),
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.stretch,
                      children: [
                        Text(
                          s.name,
                          style: Theme.of(context).textTheme.titleSmall,
                        ),
                        Text(s.url),
                        const SizedBox(height: 4),
                        _StateLine(s),
                      ],
                    ),
                  ),
                ),
              ),
          ],
        ),
      ),
    );
  }
}

/// The state text (Rust's `state` as the Copy table words it). A failed server's reason is
/// the runtime's text, so it sits in an [AgentContentFrame] after the trusted `Not reachable:`.
class _StateLine extends StatelessWidget {
  const _StateLine(this.server);

  final UiMcpServer server;

  @override
  Widget build(BuildContext context) {
    final s = server;
    return switch (s.state) {
      'connected' => Text(
        'Connected · ${s.tools.length} ${s.tools.length == 1 ? 'tool' : 'tools'}',
      ),
      'connecting' => const Text('Connecting…'),
      'failed' => Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Text(
            'Not reachable:',
            style: TextStyle(color: Theme.of(context).colorScheme.error),
          ),
          if (s.error case final e? when e.isNotEmpty)
            AgentContentFrame(capped: false, child: Text(e)),
        ],
      ),
      'off' => const Text('Off'),
      'token-needed' => const Text('Token needed'),
      'stopped' => const Text('Starts with PiDroid'),
      _ => const Text('Not reachable:'),
    };
  }
}

/// One server: state, tools (each with whether it runs without asking), the skipped count and
/// the actions. It follows the live list, so a reconnect shows its result here.
class McpServerView extends StatefulWidget {
  const McpServerView({super.key, required this.gateway, required this.name});

  final Gateway gateway;
  final String name;

  @override
  State<McpServerView> createState() => _McpServerViewState();
}

class _McpServerViewState extends State<McpServerView>
    with _McpServersLive<McpServerView> {
  String? _error;
  bool _busy = false;

  @override
  Gateway get gateway => widget.gateway;

  @override
  void initState() {
    super.initState();
    startWatching();
  }

  @override
  void dispose() {
    stopWatching();
    super.dispose();
  }

  Future<void> _run(Future<void> Function() action) async {
    if (_busy) return;
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      await action();
    } catch (e) {
      // A refusal is Rust's text; anything else (a bridge failure) is shown too.
      if (mounted) setState(() => _error = errorText(e));
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Future<void> _delete() async {
    final ok = await showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        title: Text('Delete ${widget.name}?'),
        content: Text(
          'Delete ${widget.name}? Its token and permissions are removed too.',
        ),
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
      await widget.gateway.removeMcpServer(widget.name);
      if (mounted) Navigator.of(context).pop();
    });
  }

  @override
  Widget build(BuildContext context) {
    final s = servers?.where((s) => s.name == widget.name).firstOrNull;
    return SectionScaffold(
      title: widget.name,
      body: ListView(
        padding: const EdgeInsets.all(16),
        children: [
          if (loadError case final e?) ErrorLine(e),
          if (_error case final e?) ErrorLine(e),
          if (s != null) ...[
            Text(s.url),
            if (s.description.isNotEmpty) Text(s.description),
            const SizedBox(height: 8),
            _StateLine(s),
            const SizedBox(height: 8),
            Wrap(
              spacing: 8,
              children: [
                OutlinedButton(
                  onPressed: _busy
                      ? null
                      : () => _run(
                          () => widget.gateway.reconnectMcpServer(s.name),
                        ),
                  child: const Text('Reconnect'),
                ),
                OutlinedButton(
                  onPressed: _busy
                      ? null
                      : () => showMcpServerSheet(
                          context,
                          widget.gateway,
                          editing: s,
                        ),
                  child: const Text('Edit'),
                ),
                OutlinedButton(
                  onPressed: _busy ? null : _delete,
                  child: const Text('Delete'),
                ),
              ],
            ),
            const SizedBox(height: 16),
            if (s.skipped > 0)
              Padding(
                padding: const EdgeInsets.only(bottom: 8),
                child: Text(
                  '${s.skipped} tools skipped: their names are not supported',
                ),
              ),
            for (final t in s.tools)
              Padding(
                key: ValueKey('tool:${t.name}'),
                padding: const EdgeInsets.only(bottom: 8),
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: [
                    AgentContentFrame(
                      capped: false,
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          Text(
                            t.name,
                            style: Theme.of(context).textTheme.titleSmall,
                          ),
                          if (t.title.isNotEmpty) Text(t.title),
                          if (t.description.isNotEmpty) Text(t.description),
                        ],
                      ),
                    ),
                    Text(
                      t.readOnly && !s.askAlways
                          ? 'Runs without asking (the server marks it read-only)'
                          : 'Asks first',
                      style: Theme.of(context).textTheme.bodySmall,
                    ),
                  ],
                ),
              ),
          ],
        ],
      ),
    );
  }
}
