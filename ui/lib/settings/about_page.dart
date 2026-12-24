import 'dart:convert';

import 'package:flutter/foundation.dart';

import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../gateway/gateway.dart';
import '../host.dart';
import '../safe_markdown.dart';
import 'settings_page.dart';
import 'whats_new_page.dart';

/// The bundled copy of `docs/release/known-limits.md`, written by `scripts/gen-notices.mjs` when
/// the APK is built.
const knownLimitsAsset = 'assets/about/known-limits.md';

/// Every third-party license PiDroid ships, written by `scripts/gen-notices.mjs` when the APK is built.
const noticesAsset = 'assets/notices/third_party.txt';

const _textMark = '%%PIDROID-TEXT%% ';
const _packageMark = '%%PIDROID-PACKAGE%% ';

/// Settings → About: the app's version, what's new, the known limits and the third-party
/// notices.
///
/// Nothing here opens a web link: the bundled documents render through [SafeMarkdown], whose
/// links are inert, and the page never calls `Gateway.openLink`.
class AboutPage extends StatefulWidget {
  const AboutPage({super.key, required this.host, required this.gateway});

  final Host host;

  /// Unused today; kept so the page takes the same pair as the other Settings sections.
  final Gateway gateway;

  @override
  State<AboutPage> createState() => _AboutPageState();
}

class _AboutPageState extends State<AboutPage> {
  AppVersion? _version;
  String? _error;

  @override
  void initState() {
    super.initState();
    widget.host.appVersion().then(
      (v) {
        if (mounted) setState(() => _version = v);
      },
      onError: (Object e) {
        if (mounted) setState(() => _error = errorText(e));
      },
    );
  }

  String get _versionText {
    final v = _version;
    return v == null ? '' : '${v.name} (${v.code})';
  }

  @override
  Widget build(BuildContext context) => SectionScaffold(
    title: 'About',
    body: ListView(
      children: [
        ListTile(
          leading: const Icon(Icons.info_outline),
          title: const Text('Version'),
          subtitle: Text(_error ?? _versionText),
        ),
        ListTile(
          leading: const Icon(Icons.new_releases_outlined),
          title: const Text("What's new"),
          subtitle: const Text('Changes in each version'),
          trailing: const Icon(Icons.chevron_right),
          onTap: () => Navigator.of(context).push(
            MaterialPageRoute<void>(builder: (_) => const WhatsNewPage()),
          ),
        ),
        ListTile(
          leading: const Icon(Icons.report_outlined),
          title: const Text('Known limits'),
          subtitle: const Text('What PiDroid does not do yet'),
          trailing: const Icon(Icons.chevron_right),
          onTap: () => Navigator.of(context).push(
            MaterialPageRoute<void>(builder: (_) => const KnownLimitsPage()),
          ),
        ),
        ListTile(
          leading: const Icon(Icons.description_outlined),
          title: const Text('Third-party notices'),
          subtitle: const Text('Licenses of the software PiDroid includes'),
          trailing: const Icon(Icons.chevron_right),
          onTap: () => showLicensePage(
            context: context,
            applicationName: 'PiDroid',
            applicationVersion: _versionText,
          ),
        ),
      ],
    ),
  );
}

/// The bundled known limits, rendered with [SafeMarkdown] (links inert).
class KnownLimitsPage extends StatelessWidget {
  const KnownLimitsPage({super.key, this.bundle});

  /// The asset bundle; [rootBundle] when null.
  final AssetBundle? bundle;

  @override
  Widget build(BuildContext context) => SectionScaffold(
    title: 'Known limits',
    body: FutureBuilder<String>(
      future: (bundle ?? rootBundle).loadString(knownLimitsAsset),
      builder: (context, snap) {
        if (snap.hasError) {
          return Padding(
            padding: const EdgeInsets.all(16),
            child: ErrorLine(
              'The known limits could not be read: ${snap.error}',
            ),
          );
        }
        final text = snap.data;
        if (text == null) {
          return const Center(child: CircularProgressIndicator());
        }
        return SingleChildScrollView(
          padding: const EdgeInsets.all(16),
          child: SafeMarkdown(text),
        );
      },
    ),
  );
}

/// The entries of a `third_party.txt` written by `scripts/gen-notices.mjs`: one per package,
/// with the texts it names. A text block runs from its `%%PIDROID-TEXT%% <n>` line to the
/// next marker; a `%%PIDROID-PACKAGE%% <label>\t<n>[,<n>]` line names a package's texts.
List<LicenseEntry> parseNotices(String data) {
  final texts = <int, String>{};
  final packages = <(String, List<int>)>[];
  int? current;
  final buf = StringBuffer();
  void flush() {
    final id = current;
    if (id != null) {
      texts[id] = buf.toString().replaceFirst(RegExp(r'^\n+'), '').trimRight();
    }
    current = null;
    buf.clear();
  }

  for (final line in const LineSplitter().convert(data)) {
    if (line.startsWith(_textMark)) {
      flush();
      current = int.parse(line.substring(_textMark.length).trim());
    } else if (line.startsWith(_packageMark)) {
      flush();
      final rest = line.substring(_packageMark.length);
      final tab = rest.lastIndexOf('\t');
      if (tab < 0) continue;
      final ids = rest
          .substring(tab + 1)
          .split(',')
          .map((s) => int.parse(s.trim()))
          .toList();
      packages.add((rest.substring(0, tab), ids));
    } else if (current != null) {
      buf.writeln(line);
    }
  }
  flush();
  return [
    for (final (label, ids) in packages)
      LicenseEntryWithLineBreaks([
        label,
      ], ids.map((i) => texts[i] ?? '').join('\n\n')),
  ];
}

/// The bundled notices, for `LicenseRegistry.addLicense`.
Stream<LicenseEntry> bundledNotices() async* {
  final data = await rootBundle.loadString(noticesAsset);
  yield* Stream.fromIterable(parseNotices(data));
}
