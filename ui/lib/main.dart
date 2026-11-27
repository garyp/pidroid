import 'package:flutter/widgets.dart';

import 'gateway/rust_gateway.dart';
import 'host.dart';
import 'shell.dart';
import 'src/rust/frb_generated.dart';

Future<void> main() async {
  WidgetsFlutterBinding.ensureInitialized();
  // Opens libpidroid_core.so, which the process already loaded: it attaches to the App the
  // JNI init installed.
  await RustLib.init();
  runApp(PidroidApp(gateway: RustGateway(), host: ChannelHost()));
}
