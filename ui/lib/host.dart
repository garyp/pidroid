import 'package:flutter/services.dart';

/// What the Android host (MainActivity) tells the UI, over the `app.pidroid/host` channel.
abstract interface class Host {
  /// The route the app was opened with (`inbox` from a notification), once; `null` otherwise.
  Future<String?> takeRoute();

  /// Routes delivered later (`onNewIntent`).
  Stream<String> routes();
}

/// The [Host] over the `app.pidroid/host` [MethodChannel].
class ChannelHost implements Host {
  static const _channel = MethodChannel('app.pidroid/host');

  @override
  Future<String?> takeRoute() => _channel.invokeMethod<String>('takeRoute');

  // Task 8 delivers routes from onNewIntent.
  @override
  Stream<String> routes() => const Stream.empty();
}
