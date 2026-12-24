// Flutter 3.47 deprecated this library; see ../shell.dart.
// ignore: deprecated_member_use
import 'package:material_ui/material_ui.dart';

import '../src/host_api.g.dart';
import '../theme.dart';
import '../trusted/trusted_frame.dart';

/// The app the `:restore` process runs (`restoreMain`): only the restore screen. That process has
/// no Rust core, so nothing here may reach the gateway.
class RestoreApp extends StatelessWidget {
  const RestoreApp({super.key, this.host});

  final RestoreHostApi? host;

  @override
  Widget build(BuildContext context) => MaterialApp(
    title: 'PiDroid',
    theme: pidroidTheme(Brightness.light),
    darkTheme: pidroidTheme(Brightness.dark),
    home: RestoreScreen(host: host ?? RestoreHostApi()),
  );
}

/// Asks for the backup's passphrase, shows what the backup holds part by part, each with a
/// tick, and, in a trusted frame with them, **Replace ticked parts**. Kotlin holds the state; while a check or a restore runs
/// every control is off, and Back does what **Cancel** does.
class RestoreScreen extends StatefulWidget {
  const RestoreScreen({super.key, required this.host});

  final RestoreHostApi host;

  @override
  State<RestoreScreen> createState() => _RestoreScreenState();
}

class _RestoreScreenState extends State<RestoreScreen>
    implements RestoreFlutterApi {
  final _passphrase = TextEditingController();
  RestoreView? _view;
  bool _hidden = true;

  @override
  void initState() {
    super.initState();
    RestoreFlutterApi.setUp(this);
    widget.host.current().then((view) {
      // A change that arrived meanwhile is newer.
      if (mounted && _view == null) setState(() => _view = view);
    });
  }

  @override
  void dispose() {
    RestoreFlutterApi.setUp(null);
    _passphrase.dispose();
    super.dispose();
  }

  @override
  void show(RestoreView view) => setState(() => _view = view);

  @override
  Widget build(BuildContext context) {
    final view = _view;
    final idle = view != null && !view.busy;
    return PopScope(
      canPop: false,
      onPopInvokedWithResult: (didPop, _) {
        if (idle) widget.host.cancel();
      },
      child: Scaffold(
        appBar: AppBar(title: const Text('Restore a backup')),
        body: SafeArea(
          child: SingleChildScrollView(
            padding: const EdgeInsets.all(16),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                const Text(
                  'Ticked parts replace what is on this device. Unticked parts '
                  'stay as they are.',
                ),
                const SizedBox(height: 16),
                TextField(
                  controller: _passphrase,
                  enabled: idle,
                  obscureText: _hidden,
                  enableSuggestions: false,
                  autocorrect: false,
                  enableIMEPersonalizedLearning: false,
                  keyboardType: TextInputType.visiblePassword,
                  onSubmitted: (_) => _check(),
                  decoration: InputDecoration(
                    border: const OutlineInputBorder(),
                    labelText: 'Backup passphrase',
                    suffixIcon: IconButton(
                      icon: Icon(
                        _hidden ? Icons.visibility : Icons.visibility_off,
                      ),
                      tooltip: _hidden ? 'Show passphrase' : 'Hide passphrase',
                      onPressed: () => setState(() => _hidden = !_hidden),
                    ),
                  ),
                ),
                const SizedBox(height: 8),
                Align(
                  alignment: AlignmentDirectional.centerStart,
                  child: FilledButton.tonal(
                    onPressed: idle ? _check : null,
                    child: const Text('Check backup'),
                  ),
                ),
                const SizedBox(height: 16),
                TrustedFrame(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: [
                      if (view?.message case final message?
                          when message.isNotEmpty)
                        SelectableText(message),
                      for (final part in view?.parts ?? const <RestorePart>[])
                        // Its ink is drawn over the frame's background.
                        Material(
                          type: MaterialType.transparency,
                          child: CheckboxListTile(
                            value: part.ticked,
                            onChanged: idle
                                ? (v) =>
                                      widget.host.setPart(part.id, v ?? false)
                                : null,
                            controlAffinity: ListTileControlAffinity.leading,
                            contentPadding: EdgeInsets.zero,
                            title: Text(part.title),
                            subtitle: Text(part.detail),
                          ),
                        ),
                      const SizedBox(height: 8),
                      FilledButton(
                        onPressed: idle && view.canReplace
                            ? widget.host.replace
                            : null,
                        child: const Text('Replace ticked parts'),
                      ),
                    ],
                  ),
                ),
                const SizedBox(height: 16),
                Align(
                  alignment: AlignmentDirectional.centerStart,
                  child: OutlinedButton(
                    onPressed: idle ? widget.host.cancel : null,
                    child: const Text('Cancel'),
                  ),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }

  void _check() => widget.host.check(_passphrase.text);
}
