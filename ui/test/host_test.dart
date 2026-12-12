// ChannelHost over the generated Pigeon HostApi (plan 1d Task 11): a failure reaches the UI as
// HostError (`cancelled` from a picker the user backed out of), and routes Kotlin pushes
// through HostEvents arrive on routes().
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:pidroid/host.dart';
import 'package:pidroid/src/host_api.g.dart' as pigeon;

/// A HostApi whose calls answer from [answers] (method name -> value or exception).
class _Api extends pigeon.PidroidHostApi {
  _Api(this.answers);
  final Map<String, Object?> answers;

  Future<T> _answer<T>(String name) async {
    final a = answers[name];
    if (a is Exception) throw a;
    return a as T;
  }

  @override
  Future<String> pickFolder() => _answer('pickFolder');

  @override
  Future<List<pigeon.StagedFile>> pickAttachments(bool media) =>
      _answer(media ? 'pickAttachments(media)' : 'pickAttachments(files)');

  @override
  Future<bool> anytypeApprove(String pkg) => _answer('anytypeApprove($pkg)');

  @override
  Future<void> anytypeOpen(String pkg, String kind) =>
      _answer('anytypeOpen($pkg, $kind)');
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  test('host_errors_and_cancel', () async {
    final host = ChannelHost(
      api: _Api({
        'pickFolder': PlatformException(
          code: 'cancelled',
          message: 'No folder picked.',
        ),
        'pickAttachments(files)': PlatformException(
          code: 'host',
          message: 'Could not open the picker',
        ),
        'pickAttachments(media)': [
          pigeon.StagedFile(name: 'a.jpg', path: '/c/att1', mime: 'image/jpeg'),
        ],
      }),
    );
    await expectLater(
      host.pickFolder(),
      throwsA(isA<HostError>().having((e) => e.cancelled, 'cancelled', true)),
    );
    await expectLater(
      host.pickAttachments(media: false),
      throwsA(
        isA<HostError>()
            .having((e) => e.cancelled, 'cancelled', false)
            .having((e) => e.message, 'message', 'Could not open the picker'),
      ),
    );
    final staged = await host.pickAttachments(media: true);
    expect(staged.single.name, 'a.jpg');
  });

  test('anytype_calls_reach_the_api', () async {
    final host = ChannelHost(
      api: _Api({
        'anytypeApprove(io.anytype.app)': true,
        'anytypeApprove(com.example.denied)': false,
        'anytypeOpen(io.anytype.app, manage)': null,
        'anytypeOpen(io.anytype.app, other)': PlatformException(
          code: 'host',
          message: 'Anytype could not be opened.',
        ),
      }),
    );
    expect(await host.anytypeApprove('io.anytype.app'), isTrue);
    expect(await host.anytypeApprove('com.example.denied'), isFalse);
    await host.anytypeOpen('io.anytype.app', 'manage');
    await expectLater(
      host.anytypeOpen('io.anytype.app', 'other'),
      throwsA(
        isA<HostError>().having(
          (e) => e.message,
          'message',
          'Anytype could not be opened.',
        ),
      ),
    );
  });

  test('routes_pushed_by_host_events', () async {
    final host = ChannelHost(api: _Api({}));
    final got = <String>[];
    final sub = host.routes().listen(got.add);
    host.route('chat:c1');
    await Future<void>.delayed(Duration.zero);
    expect(got, ['chat:c1']);
    await sub.cancel();
  });
}
