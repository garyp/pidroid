// Flutter 3.47 deprecated this library; see shell.dart.
// ignore: deprecated_member_use
import 'package:flutter/material.dart';
import 'package:intl/intl.dart';

import '../agent_frame.dart';
import '../conversation/model_picker.dart' show showDefaultModelPicker;
import '../gateway/gateway.dart';
import '../host.dart';
import '../src/rust/ui/api.dart';
import '../src/rust/ui/api/types.dart';
import 'about_page.dart';
import 'activity_page.dart';
import 'backup_page.dart';
import 'budget_page.dart';
import 'device_access_page.dart';
import 'diagnostics_page.dart';
import 'extensions_page.dart';
import 'folders_page.dart';
import 'grants_page.dart';
import 'instructions_page.dart';
import 'mcp_servers_page.dart';
import 'providers_page.dart';
import 'secrets_page.dart';
import 'skills_page.dart';
import 'source_page.dart';

/// The Settings tab: the default model and thinking level new conversations start from
/// ([DefaultAgentTiles]), then one tile per section; each opens its own page.
///
/// Every section renders what it shows (names, targets, audit details, usage) as plain text:
/// much of it is influenced by the runtime, so none of it sits in a trusted frame.
class SettingsPage extends StatelessWidget {
  const SettingsPage({
    super.key,
    required this.gateway,
    required this.host,
    required this.running,
    this.shown = true,
  });

  final Gateway gateway;
  final Host host;

  /// The runtime is running: the default model rows need it (pi-ai's models).
  final bool running;

  /// The Settings tab is the one shown (the shell keeps hidden tabs built).
  final bool shown;

  @override
  Widget build(BuildContext context) {
    final tiles = <(IconData, String, String, WidgetBuilder)>[
      (
        Icons.key_outlined,
        'Providers',
        'API keys and custom providers',
        (_) => ProvidersPage(gateway: gateway, host: host),
      ),
      (
        Icons.verified_user_outlined,
        'Permissions',
        'What you allowed or denied',
        (_) => GrantsPage(gateway: gateway, host: host),
      ),
      (
        Icons.phonelink_lock_outlined,
        'Device access',
        "Android permissions for the phone's data",
        (_) => DeviceAccessPage(gateway: gateway, host: host),
      ),
      (
        Icons.history,
        'Activity',
        'What PiDroid did, newest first',
        (_) => ActivityPage(gateway: gateway),
      ),
      (
        Icons.speed,
        'Budgets',
        'Daily model limits and spend',
        (_) => BudgetPage(gateway: gateway, host: host),
      ),
      (
        Icons.lock_outline,
        'Secrets',
        'Keys that tools may use',
        (_) => SecretsPage(gateway: gateway, host: host),
      ),
      (
        Icons.extension_outlined,
        'Extensions',
        'Installed extensions and their versions',
        (_) => ExtensionsPage(gateway: gateway),
      ),
      (
        Icons.menu_book_outlined,
        'Skills',
        'Instructions the agent can load when a task needs them',
        (_) => SkillsPage(gateway: gateway, host: host),
      ),
      (
        Icons.hub_outlined,
        'MCP servers',
        'Tools from servers you connect',
        (_) => McpServersPage(gateway: gateway, host: host),
      ),
      (
        Icons.edit_note,
        'Instructions',
        'Standing instructions for PiDroid',
        (_) => InstructionsPage(gateway: gateway),
      ),
      (
        Icons.folder_outlined,
        'Folders',
        'Folders PiDroid can read',
        (_) => FoldersPage(host: host),
      ),
      (
        Icons.code,
        "PiDroid's own code",
        'Changes you approved, and going back to the original',
        (_) => SourcePage(gateway: gateway, host: host),
      ),
      (
        Icons.backup_outlined,
        'Backup',
        'Export or restore all data',
        (_) => BackupPage(gateway: gateway, host: host),
      ),
      (
        Icons.monitor_heart_outlined,
        'Diagnostics',
        'Status, versions, build and wake plan',
        (_) => DiagnosticsPage(gateway: gateway, host: host),
      ),
      (
        Icons.info_outline,
        'About',
        'Version, known limits and notices',
        (_) => AboutPage(host: host, gateway: gateway),
      ),
    ];
    return ListView(
      children: [
        DefaultAgentTiles(
          gateway: gateway,
          host: host,
          running: running,
          shown: shown,
        ),
        for (final (icon, title, subtitle, builder) in tiles)
          ListTile(
            leading: Icon(icon),
            title: Text(title),
            subtitle: Text(subtitle),
            trailing: const Icon(Icons.chevron_right),
            onTap: () =>
                Navigator.of(context)
                    .push(MaterialPageRoute<void>(builder: builder)),
          ),
      ],
    );
  }
}

/// `Default model` and `Default thinking level` (owner answer A1): the default new
/// conversations start from ([Gateway.defaultAgent]); either row opens the picker
/// ([showDefaultModelPicker]), and the rows read the default again when it closes and each time
/// the tab is shown (the required picker can set it from a new conversation). The model row
/// reads `<provider> · <model>`: the provider's name is Rust text, the model's name pi-ai's
/// (runtime) text in an [AgentContentFrame]. With no default stored it reads `Not set` (C5); a
/// default that cannot be used is flagged, and a new conversation then asks for a pick too.
/// Disabled while the runtime is not running (preflight Q10).
class DefaultAgentTiles extends StatefulWidget {
  const DefaultAgentTiles({
    super.key,
    required this.gateway,
    required this.host,
    required this.running,
    this.shown = true,
  });

  final Gateway gateway;
  final Host host;
  final bool running;

  /// The rows are on screen: becoming shown reads the default again.
  final bool shown;

  @override
  State<DefaultAgentTiles> createState() => _DefaultAgentTilesState();
}

class _DefaultAgentTilesState extends State<DefaultAgentTiles> {
  UiAgentChoice? _choice;
  List<UiModel> _models = const [];
  String? _error;

  @override
  void initState() {
    super.initState();
    if (widget.running) _load();
  }

  @override
  void didUpdateWidget(DefaultAgentTiles old) {
    super.didUpdateWidget(old);
    if (widget.running && widget.shown && !(old.running && old.shown)) _load();
  }

  Future<void> _load() async {
    try {
      final choice = await widget.gateway.defaultAgent();
      final models = await widget.gateway.models();
      if (mounted) {
        setState(() {
          _choice = choice;
          _models = models;
          _error = null;
        });
      }
    } catch (e) {
      if (mounted) setState(() => _error = errorText(e));
    }
  }

  Future<void> _pick() async {
    final choice = _choice;
    if (choice == null) return;
    await showDefaultModelPicker(context, widget.gateway, widget.host, choice);
    if (mounted) await _load();
  }

  @override
  Widget build(BuildContext context) {
    final error = TextStyle(color: Theme.of(context).colorScheme.error);
    final choice = widget.running ? _choice : null;
    final enabled = choice != null;
    final Widget model;
    final Widget level;
    if (!widget.running) {
      model = level = const Text('Available while PiDroid is running');
    } else if (_error case final e?) {
      model = level = Text(e, style: error);
    } else if (choice == null) {
      model = level = const Text('Loading…');
    } else if (choice.modelId.isEmpty) {
      model = level = const Text('Not set');
    } else if (!choice.available) {
      model = Text(
        'The default model is no longer available; choose another',
        style: error,
      );
      level = Text(choice.thinkingLevel);
    } else {
      final listed = _models
          .where((m) => m.provider == choice.provider && m.id == choice.modelId)
          .firstOrNull;
      model = Row(
        children: [
          if (listed != null) ...[
            Flexible(
              child: Text(
                listed.providerName,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
              ),
            ),
            const Padding(
              padding: EdgeInsets.symmetric(horizontal: 6),
              child: Text('·'),
            ),
          ],
          Flexible(
            flex: 2,
            child: AgentContentFrame(
              capped: false,
              child: Text(
                listed?.name ?? choice.modelId,
                maxLines: 1,
                softWrap: false,
                overflow: TextOverflow.ellipsis,
              ),
            ),
          ),
        ],
      );
      level = Text(choice.thinkingLevel);
    }
    return Column(
      children: [
        ListTile(
          enabled: enabled,
          leading: const Icon(Icons.smart_toy_outlined),
          title: const Text('Default model'),
          subtitle: model,
          trailing: const Icon(Icons.chevron_right),
          onTap: _pick,
        ),
        ListTile(
          enabled: enabled,
          leading: const Icon(Icons.psychology_outlined),
          title: const Text('Default thinking level'),
          subtitle: level,
          trailing: const Icon(Icons.chevron_right),
          onTap: _pick,
        ),
      ],
    );
  }
}

/// A Settings section page: an app bar with [title] over [body].
class SectionScaffold extends StatelessWidget {
  const SectionScaffold({
    super.key,
    required this.title,
    required this.body,
    this.actions,
  });

  final String title;
  final Widget body;
  final List<Widget>? actions;

  @override
  Widget build(BuildContext context) => Scaffold(
    appBar: AppBar(title: Text(title), actions: actions),
    body: SafeArea(child: body),
  );
}

/// The user-facing text of a failed call.
String errorText(Object e) => switch (e) {
  UiError(:final message) => message,
  HostError(:final message) => message,
  _ => '$e',
};

/// An epoch-ms time as local `yyyy-MM-dd HH:mm:ss` (P4).
String formatTime(int ms) =>
    DateFormat('yyyy-MM-dd HH:mm:ss')
        .format(DateTime.fromMillisecondsSinceEpoch(ms));

/// A message line in the error color.
class ErrorLine extends StatelessWidget {
  const ErrorLine(this.text, {super.key});

  final String text;

  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.symmetric(vertical: 8),
    child: Text(
      text,
      style: TextStyle(color: Theme.of(context).colorScheme.error),
    ),
  );
}
