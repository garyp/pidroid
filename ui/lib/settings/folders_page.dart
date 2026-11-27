// Flutter 3.47 deprecated this library; see shell.dart.
// ignore: deprecated_member_use
import 'package:flutter/material.dart';

import '../host.dart';
import 'settings_page.dart';

/// Settings → Folders: the `/shared` trees. **Add folder** opens the system picker; picking a
/// tree lets PiDroid read it (writes still ask). **Forget** revokes the grants at or under
/// it and drops it.
class FoldersPage extends StatefulWidget {
  const FoldersPage({super.key, required this.host});

  final Host host;

  @override
  State<FoldersPage> createState() => _FoldersPageState();
}

class _FoldersPageState extends State<FoldersPage> {
  List<String>? _folders;
  String? _error;
  bool _busy = false;

  @override
  void initState() {
    super.initState();
    _load();
  }

  Future<void> _load() async {
    try {
      final folders = await widget.host.folders();
      if (mounted) setState(() => _folders = folders);
    } on HostError catch (e) {
      if (mounted) setState(() => _error = e.message);
    }
  }

  Future<void> _run(Future<void> Function() call) async {
    if (_busy) return;
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      await call();
    } on HostError catch (e) {
      if (mounted && !e.cancelled) setState(() => _error = e.message);
    } finally {
      if (mounted) setState(() => _busy = false);
    }
    await _load();
  }

  @override
  Widget build(BuildContext context) {
    final folders = _folders;
    return SectionScaffold(
      title: 'Folders',
      body: ListView(
        padding: const EdgeInsets.all(16),
        children: [
          const Text(
            'PiDroid can read a folder you add, at /shared/<name>. '
            'Writing to it still asks you first.',
          ),
          const SizedBox(height: 12),
          Align(
            alignment: AlignmentDirectional.centerStart,
            child: FilledButton.icon(
              onPressed: _busy ? null : () => _run(widget.host.pickFolder),
              icon: const Icon(Icons.create_new_folder_outlined),
              label: const Text('Add folder'),
            ),
          ),
          if (_error case final error?) ErrorLine(error),
          const SizedBox(height: 8),
          if (folders != null && folders.isEmpty)
            const Text('No folders added.'),
          for (final name in folders ?? const <String>[])
            ListTile(
              key: ValueKey(name),
              contentPadding: EdgeInsets.zero,
              leading: const Icon(Icons.folder_outlined),
              title: Text('/shared/$name'),
              trailing: TextButton(
                onPressed: _busy
                    ? null
                    : () => _run(() => widget.host.forgetFolder(name)),
                child: const Text('Forget'),
              ),
            ),
        ],
      ),
    );
  }
}
