import 'dart:async';

// Flutter 3.47 deprecated this library; see shell.dart.
// ignore: deprecated_member_use
import 'package:flutter/material.dart';

import '../agent_frame.dart';
import '../gateway/gateway.dart';
import '../host.dart';
import '../src/rust/ui/api/types.dart';
import '../trusted/shield.dart';
import 'anytype_sheet.dart';
import 'anytype_view.dart';
import 'mcp_server_sheet.dart';
import 'settings_page.dart';
import 'sign_in_sheet.dart';

/// Settings → MCP servers: one tile per server (name, URL, state), **Add server**, and a
/// server view with **Sign in** or **Sign in again** (while Rust says it needs a sign-in),
/// **Sign out** (a stored sign-in), **Reconnect**, **Edit**, **Delete**, "Allow read-only
/// tools without asking", its instructions and its tools. Name, URL and description are the
/// user's; the connection error, the instructions and every tool name, title and description
/// come from the runtime or the server (untrusted) and are drawn only inside
/// [AgentContentFrame]; how many characters Rust cut from them is Rust's count, drawn outside.
///
/// The server view holds the overlay shield ([CardShield]) on [host] while open (F5, Decision
/// 15, amended): its read-only toggle lets tools run without asking.
class McpServersPage extends StatefulWidget {
  const McpServersPage({super.key, required this.gateway, required this.host});

  final Gateway gateway;
  final Host host;

  @override
  State<McpServersPage> createState() => _McpServersPageState();
}

/// Keeps a live list of the servers: the initial read, then each watch event.
/// Also used by the Anytype page.
mixin McpServersLive<T extends StatefulWidget> on State<T> {
  Gateway get gateway;
  List<UiMcpServer>? servers;
  String? loadError;
  StreamSubscription<List<UiMcpServer>>? _sub;

  /// Called (inside `setState`) with each list the stream delivers, before it is shown.
  void serversChanged(List<UiMcpServer> servers) {}

  /// A later list clears an earlier load error; nothing changes once the page is gone.
  void startWatching() {
    _sub = gateway.watchMcpServers().listen(
      (l) {
        if (!mounted) return;
        setState(() {
          serversChanged(l);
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
    with McpServersLive<McpServersPage> {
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
            if (list != null && !list.any((s) => s.kind == 'anytype'))
              Align(
                alignment: Alignment.centerLeft,
                child: OutlinedButton.icon(
                  onPressed: () => showAddAnytypeSheet(context, widget.gateway),
                  icon: const Icon(Icons.add),
                  label: const Text('Add Anytype'),
                ),
              ),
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
                      builder: (_) => s.kind == 'anytype'
                          ? AnytypeView(
                              server: s,
                              gateway: widget.gateway,
                              host: widget.host,
                            )
                          : McpServerView(
                              gateway: widget.gateway,
                              host: widget.host,
                              name: s.name,
                            ),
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
                        if (s.kind != 'anytype') Text(s.url),
                        const SizedBox(height: 4),
                        if (s.kind == 'anytype')
                          Text(anytypeLine(s))
                        else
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

/// The state text (Rust's `state` as the Copy table words it), and `Signed in at <host>`
/// under it while a sign-in is stored and usable. A failed server's reason is the runtime's
/// text, so it sits in an [AgentContentFrame] after the trusted `Not reachable:`.
class _StateLine extends StatelessWidget {
  const _StateLine(this.server);

  final UiMcpServer server;

  @override
  Widget build(BuildContext context) {
    final s = server;
    final line = switch (s.state) {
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
      'sign-in-needed' => Text(switch (s.signInNeed) {
        'sign-in-again' => 'Sign in again',
        'more-access' => 'Needs more access',
        _ => 'Sign in needed',
      }),
      'stopped' => const Text('Starts with PiDroid'),
      _ => const Text('Not reachable:'),
    };
    final signedIn = s.signInNeed == null ? s.authHost : null;
    if (signedIn == null) return line;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [line, Text('Signed in at $signedIn')],
    );
  }
}

/// The sign-in action [server] offers: `Sign in` or `Sign in again` while Rust says it needs
/// one ([UiMcpServer.signInNeed]: a server of any kind whose sign-in service asked); `null`
/// otherwise.
String? _signInAction(UiMcpServer server) => switch (server.signInNeed) {
  null => null,
  'sign-in' => 'Sign in',
  _ => 'Sign in again',
};

/// [server] has a stored sign-in to sign out of (usable or not).
bool _canSignOut(UiMcpServer server) =>
    server.authKind == 'oauth' && (server.hasToken || server.authHost != null);

/// One server: state, the actions, "Allow read-only tools without asking" (Phase 4 W3 C1,
/// F5: a standing consent, set here where the tools it covers are listed), the instructions,
/// the skipped count and the tools, each with whether it runs without asking (Rust's verdict).
/// It follows the live list, so a reconnect, or Rust turning auto-allow off after the server
/// changed, shows here.
class McpServerView extends StatefulWidget {
  const McpServerView({
    super.key,
    required this.gateway,
    required this.host,
    required this.name,
  });

  final Gateway gateway;

  /// Holds the overlay shield while the view is open.
  final Host host;
  final String name;

  @override
  State<McpServerView> createState() => _McpServerViewState();
}

class _McpServerViewState extends State<McpServerView>
    with McpServersLive<McpServerView> {
  String? _error;
  bool _busy = false;

  @override
  Gateway get gateway => widget.gateway;

  @override
  void initState() {
    super.initState();
    CardShield.acquire(widget.host);
    startWatching();
  }

  @override
  void didUpdateWidget(covariant McpServerView old) {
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

  /// `Sign in` / `Sign in again`: the finding, confirm and waiting sheets ([startMcpSignIn]),
  /// which show their own outcome.
  Future<void> _signIn(String server) async {
    if (_busy) return;
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      await startMcpSignIn(context, widget.gateway, widget.host, server);
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Future<void> _signOut(String server) async {
    final ok = await showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        content: Text(
          'Sign out of $server? Its tools stop working until you sign in again.',
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(context, false),
            child: const Text('Cancel'),
          ),
          FilledButton(
            onPressed: () => Navigator.pop(context, true),
            child: const Text('Sign out'),
          ),
        ],
      ),
    );
    if (ok != true || !mounted) return;
    final messenger = ScaffoldMessenger.maybeOf(context);
    await _run(() async {
      await widget.gateway.signOutMcpServer(server);
      messenger?.showSnackBar(
        SnackBar(content: Text('Signed out of $server.')),
      );
    });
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
                if (_signInAction(s) case final label?)
                  FilledButton(
                    onPressed: _busy ? null : () => _signIn(s.name),
                    child: Text(label),
                  ),
                if (_canSignOut(s))
                  OutlinedButton(
                    onPressed: _busy ? null : () => _signOut(s.name),
                    child: const Text('Sign out'),
                  ),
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
            McpServerDetails(
              server: s,
              busy: _busy,
              onReadOnlyAuto: (v) => _run(
                () => widget.gateway.setMcpReadOnlyAuto(s.name, v, s.shown),
              ),
            ),
          ],
        ],
      ),
    );
  }
}

/// The read-only toggle, the instructions and the tools of [server]: shared by the HTTP server
/// page and the Anytype page. [onReadOnlyAuto] must send [UiMcpServer.shown], the digest of
/// what is drawn here (final review m1).
class McpServerDetails extends StatelessWidget {
  const McpServerDetails({
    super.key,
    required this.server,
    required this.busy,
    required this.onReadOnlyAuto,
  });

  final UiMcpServer server;
  final bool busy;
  final void Function(bool on) onReadOnlyAuto;

  @override
  Widget build(BuildContext context) {
    final s = server;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        SwitchListTile(
          key: const ValueKey('readOnlyAuto'),
          contentPadding: EdgeInsets.zero,
          title: const Text('Allow read-only tools without asking'),
          subtitle: const Text(
            'Applies to the tools listed now. If the server changes them, '
            'PiDroid asks again.',
          ),
          value: s.readOnlyAuto,
          onChanged: busy ? null : onReadOnlyAuto,
        ),
        if (s.instructions case final text?) ...[
          const SizedBox(height: 8),
          Text('Instructions', style: Theme.of(context).textTheme.titleSmall),
          AgentContentFrame(capped: false, child: Text(text)),
          if (s.instructionsMore > 0) _MoreNote(s.instructionsMore),
        ],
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
                if (t.titleMore > 0) _MoreNote(t.titleMore, what: 'title'),
                if (t.descriptionMore > 0) _MoreNote(t.descriptionMore),
                Text(
                  t.autoAllowed
                      ? 'Runs without asking (the server marks it read-only)'
                      : s.readOnlyTools.contains(t.name)
                      ? 'Asks first (the server marks it read-only)'
                      : 'Asks first',
                  style: Theme.of(context).textTheme.bodySmall,
                ),
              ],
            ),
          ),
      ],
    );
  }
}

/// Rust's count of the characters it cut from the server's text above (trusted).
class _MoreNote extends StatelessWidget {
  const _MoreNote(this.count, {this.what});

  final int count;

  /// What was cut, when not the text right above (a tool's title).
  final String? what;

  @override
  Widget build(BuildContext context) => Text(
    what == null
        ? '$count more characters'
        : '$count more characters of the $what',
    style: Theme.of(context).textTheme.bodySmall,
  );
}
