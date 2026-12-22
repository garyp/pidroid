import 'package:flutter/widgets.dart';

import 'restore/restore_screen.dart';
import 'startup.dart';

Future<void> main() async {
  WidgetsFlutterBinding.ensureInitialized();
  await runPidroid();
}

/// `RestoreActivity`'s entry point, in the `:restore` process.
@pragma('vm:entry-point')
void restoreMain() => runApp(const RestoreApp());
