import 'dart:io';

import 'package:flutter_test/flutter_test.dart';

/// Runs [body] with an [HttpClient] whose every use fails the test: nothing under it may
/// reach the network (Review Focus 1).
Future<T> withoutNetwork<T>(Future<T> Function() body) =>
    HttpOverrides.runZoned(body, createHttpClient: (_) => _NoNetworkClient());

class _NoNetworkClient implements HttpClient {
  @override
  dynamic noSuchMethod(Invocation invocation) =>
      throw TestFailure('network access: HttpClient.${invocation.memberName}');
}
