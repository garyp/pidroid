import 'package:flutter/widgets.dart';

import 'startup.dart';

Future<void> main() async {
  WidgetsFlutterBinding.ensureInitialized();
  await runPidroid();
}
