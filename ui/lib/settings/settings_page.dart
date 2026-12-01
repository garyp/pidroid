// Flutter 3.47 deprecated this library; see shell.dart.
// ignore: deprecated_member_use
import 'package:flutter/material.dart';
import 'package:intl/intl.dart';

import '../gateway/gateway.dart';
import '../host.dart';
import '../src/rust/ui/api.dart';
import 'activity_page.dart';
import 'backup_page.dart';
import 'budget_page.dart';
import 'diagnostics_page.dart';
import 'extensions_page.dart';
import 'folders_page.dart';
import 'grants_page.dart';
import 'instructions_page.dart';
import 'key_page.dart';
import 'secrets_page.dart';

/// The Settings tab: one tile per section; each opens its own page.
///
/// Every section renders what it shows (names, targets, audit details, usage) as plain text:
/// much of it is influenced by the runtime, so none of it sits in a trusted frame.
class SettingsPage extends StatelessWidget {
  const SettingsPage({super.key, required this.gateway, required this.host});

  final Gateway gateway;
  final Host host;

  @override
  Widget build(BuildContext context) {
    final tiles = <(IconData, String, String, WidgetBuilder)>[
      (
        Icons.key_outlined,
        'Provider key',
        'The model provider\'s API key',
        (_) => KeyPage(gateway: gateway),
      ),
      (
        Icons.verified_user_outlined,
        'Permissions',
        'What you allowed or denied',
        (_) => GrantsPage(gateway: gateway),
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
        (_) => BudgetPage(gateway: gateway),
      ),
      (
        Icons.lock_outline,
        'Secrets',
        'Keys that tools may use',
        (_) => SecretsPage(gateway: gateway),
      ),
      (
        Icons.extension_outlined,
        'Extensions',
        'Installed extensions and their versions',
        (_) => ExtensionsPage(gateway: gateway),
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
        Icons.backup_outlined,
        'Backup',
        'Export or restore all data',
        (_) => BackupPage(host: host),
      ),
      (
        Icons.monitor_heart_outlined,
        'Diagnostics',
        'Status, boot time and wake plan',
        (_) => DiagnosticsPage(gateway: gateway),
      ),
    ];
    return ListView(
      children: [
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
