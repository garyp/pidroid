import 'dart:async';
import 'dart:io';
import 'dart:typed_data';

import 'package:a2ui_core/a2ui_core.dart';
import 'package:a2ui_flutter/a2ui_flutter.dart';
import 'package:a2ui_flutter/basic_catalog.dart';
// ignore: deprecated_member_use
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:pidroid/media/pidroid_image.dart';
import 'package:pidroid/media/pidroid_media_player.dart';
import 'package:pidroid/src/rust/ui/api.dart';
import 'package:pidroid/src/rust/ui/api/types.dart';
import 'package:video_player_platform_interface/video_player_platform_interface.dart';

import 'fake_gateway.dart';
import 'no_network.dart';

/// The test picture, 30×20: what the fake gateway "stages".
final _pic = File('test/fixtures/media/pic.png').absolute.path;

FakeGateway _gateway(Map<String, String> files) => FakeGateway()
  ..staged.addAll({
    for (final e in files.entries)
      e.key: UiMedia(path: e.value, mime: 'image/png'),
  });

Future<void> _pump(WidgetTester tester, Widget child) => tester.pumpWidget(
  MaterialApp(
    home: Scaffold(
      body: Align(
        alignment: AlignmentDirectional.topStart,
        child: SizedBox(width: 300, child: child),
      ),
    ),
  ),
);

/// Lets every image below finish loading (file reads and decodes run outside the fake
/// clock).
Future<void> _loadImages(WidgetTester tester) async {
  for (var i = 0; i < 50; i++) {
    final raws = tester.widgetList<RawImage>(find.byType(RawImage));
    if (raws.isNotEmpty && raws.every((r) => r.image != null)) {
      // The frame that lays them out.
      await tester.pump();
      await tester.pump();
      return;
    }
    await tester.runAsync(
      () => Future<void>.delayed(const Duration(milliseconds: 20)),
    );
    await tester.pump();
  }
}

void main() {
  testWidgets('image_from_staged_file', (tester) async {
    final gateway = _gateway({'https://a.example/x.png': _pic});
    await _pump(
      tester,
      PidroidImage(
        src: 'https://a.example/x.png',
        gateway: gateway,
        description: 'a picture',
      ),
    );
    await tester.pump();
    expect(gateway.calls, ['media(https://a.example/x.png, image)']);
    final image = tester.widget<Image>(find.byType(Image));
    final provider = image.image as ResizeImage;
    expect((provider.imageProvider as FileImage).file.path, _pic);
    // Decoded at most at twice the laid-out width.
    expect(provider.width, 600);
    expect(image.semanticLabel, 'a picture');
  });

  testWidgets('refused_shows_placeholder', (tester) async {
    final gateway = FakeGateway();
    const refusals = {
      'https://a.example/x.png': UiError(
        code: 'refused',
        message: 'net:https://a.example',
      ),
      '/shared/t/x.png': UiError(code: 'refused', message: 'fs:/shared:read'),
      '/files/big.png': UiError(code: 'limit', message: 'too large to show'),
      '/files/x.txt': UiError(code: 'invalid', message: 'not an allowed type'),
    };
    gateway.mediaErrors.addAll(refusals);
    await _pump(
      tester,
      Column(
        children: [
          for (final src in refusals.keys)
            PidroidImage(src: src, gateway: gateway),
        ],
      ),
    );
    await tester.pump();
    expect(
      find.text(
        'Not allowed to load media from https://a.example. Allow it in the Inbox.',
      ),
      findsOneWidget,
    );
    expect(find.text('/shared/t/x.png is not readable.'), findsOneWidget);
    expect(find.text('Too large to show.'), findsOneWidget);
    expect(find.text("Can't show this media."), findsOneWidget);
  });

  testWidgets('never_fetches', (tester) async {
    await withoutNetwork(() async {
      final gateway = _gateway({
        'https://a.example/x.png': _pic,
        'http://b.example/poster.png': _pic,
      });
      await _pump(
        tester,
        Column(
          children: [
            PidroidImage(src: 'https://a.example/x.png', gateway: gateway),
            PidroidMediaPlayer(
              src: 'http://b.example/v.mp4',
              gateway: gateway,
              kind: UiMediaKind.video,
              posterSrc: 'http://b.example/poster.png',
            ),
          ],
        ),
      );
      await tester.pump();
      await _loadImages(tester);
      expect(gateway.calls, contains('media(https://a.example/x.png, image)'));
    });
  });

  testWidgets('media_url_rules', (tester) async {
    for (final ok in [
      '  https://a.example/x.png ',
      'data:image/png;base64,iVBORw0KGgo=',
      '/files/a.png',
    ]) {
      expect(acceptableMediaUrl(ok), isTrue, reason: ok);
    }
    const refused = [
      '//evil.example/x',
      r'\\evil.example\x',
      '/\t/evil.example/x',
      'ht\ttps://x',
      'https:evil.example/x',
      'javascript:x',
      'file:///x',
      '',
      '   ',
    ];
    for (final bad in refused) {
      expect(acceptableMediaUrl(bad), isFalse, reason: bad);
    }
    final gateway = FakeGateway();
    await _pump(
      tester,
      Column(
        children: [
          for (final src in refused) ...[
            PidroidImage(src: src, gateway: gateway),
            PidroidMediaPlayer(
              src: src,
              gateway: gateway,
              kind: UiMediaKind.audio,
            ),
          ],
        ],
      ),
    );
    await tester.pump();
    expect(gateway.calls, isEmpty);
    expect(find.byType(Image), findsNothing);
    expect(find.byType(IconButton), findsNothing);
    // Trimmed before it goes to Rust.
    final trimmed = _gateway({'https://a.example/x.png': _pic});
    await _pump(
      tester,
      PidroidImage(src: '  https://a.example/x.png ', gateway: trimmed),
    );
    expect(trimmed.calls, ['media(https://a.example/x.png, image)']);
  });

  testWidgets('image_variants_match_upstream', (tester) async {
    // Upstream's `buildImage` loads its picture with Image.network; this client serves it the
    // same file PiDroid's gateway stages, so both lay out the same picture.
    final served = <Uri>[];
    final bytes = File(_pic).readAsBytesSync();
    imageCache
      ..clear()
      ..clearLiveImages();
    await HttpOverrides.runZoned(() async {
      for (final variant in [
        null,
        'icon',
        'avatar',
        'smallFeature',
        'largeFeature',
        'header',
      ]) {
        for (final fit in [null, 'contain']) {
          final props = {
            'url': 'https://upstream.test/pic.png',
            'variant': ?variant,
            'fit': ?fit,
          };
          final gateway = _gateway({'https://upstream.test/pic.png': _pic});
          await _pump(
            tester,
            Column(
              children: [
                KeyedSubtree(
                  key: const ValueKey('upstream'),
                  child: _upstreamImage(props),
                ),
                KeyedSubtree(
                  key: const ValueKey('pidroid'),
                  child: PidroidImage(
                    src: props['url']!,
                    gateway: gateway,
                    variant: variant,
                    fit: fit,
                  ),
                ),
              ],
            ),
          );
          await tester.pump();
          await _loadImages(tester);
          final what = 'variant $variant, fit $fit';

          Finder image(String key) => find.descendant(
            of: find.byKey(ValueKey(key)),
            matching: find.byType(RawImage),
          );
          expect(
            tester.getSize(find.byKey(const ValueKey('pidroid'))),
            tester.getSize(find.byKey(const ValueKey('upstream'))),
            reason: what,
          );
          expect(
            tester.getSize(image('pidroid')),
            tester.getSize(image('upstream')),
            reason: what,
          );
          expect(
            tester.widget<RawImage>(image('pidroid')).fit,
            tester.widget<RawImage>(image('upstream')).fit,
            reason: what,
          );
        }
      }
    }, createHttpClient: (_) => _ServingClient(bytes, served));
    expect(served, isNotEmpty);
  });

  testWidgets('video_uses_file_controller', (tester) async {
    final platform = _FakeVideoPlatform()..install();
    final gateway = FakeGateway()
      ..staged['https://a.example/v.mp4'] = const UiMedia(
        path: '/cache/media/0123.mp4',
        mime: 'video/mp4',
      );
    await _pump(
      tester,
      PidroidMediaPlayer(
        src: 'https://a.example/v.mp4',
        gateway: gateway,
        kind: UiMediaKind.video,
      ),
    );
    await tester.pump();
    await tester.pump();
    expect(platform.sources, hasLength(1));
    expect(platform.sources.single.sourceType, DataSourceType.file);
    expect(platform.sources.single.uri, 'file:///cache/media/0123.mp4');
    platform.initialize(0);
    await tester.pump();
    // Paused with the app: no background playback.
    tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.inactive);
    tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.hidden);
    tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.paused);
    await tester.pump();
    expect(platform.calls, contains('pause(0)'));
    tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.resumed);
    await tester.pumpWidget(const SizedBox());
  });
}

/// Upstream's `Image` builder for [props], through a one-component basic surface.
Widget _upstreamImage(Map<String, String> props) {
  final processor = MessageProcessor<ComponentImplementation>(
    catalogs: [basicCatalog()],
  );
  addTearDown(processor.dispose);
  processor.processMessages([
    {
      'version': '1.0',
      'createSurface': {'surfaceId': 's', 'catalogId': BasicCatalog.v1_0Id},
    },
    {
      'version': '1.0',
      'updateComponents': {
        'surfaceId': 's',
        'components': [
          {'id': 'root', 'component': 'Image', ...props},
        ],
      },
    },
  ]);
  return A2uiSurface(surface: processor.model.getSurface('s')!);
}

/// An [HttpClient] that answers every GET of `https://upstream.test/` with [bytes] and fails
/// the test for any other URL.
class _ServingClient implements HttpClient {
  _ServingClient(this.bytes, this.served);

  final Uint8List bytes;
  final List<Uri> served;

  @override
  bool autoUncompress = true;

  @override
  Future<HttpClientRequest> getUrl(Uri url) async {
    if (url.host != 'upstream.test') {
      throw TestFailure('network access: $url');
    }
    served.add(url);
    return _Request(bytes);
  }

  @override
  dynamic noSuchMethod(Invocation invocation) =>
      throw TestFailure('HttpClient.${invocation.memberName}');
}

class _Request implements HttpClientRequest {
  _Request(this.bytes);

  final Uint8List bytes;

  @override
  Future<HttpClientResponse> close() async => _Response(bytes);

  @override
  dynamic noSuchMethod(Invocation invocation) =>
      throw TestFailure('HttpClientRequest.${invocation.memberName}');
}

class _Response extends Stream<List<int>> implements HttpClientResponse {
  _Response(this.bytes);

  final Uint8List bytes;

  @override
  int get statusCode => HttpStatus.ok;

  @override
  int get contentLength => bytes.length;

  @override
  HttpClientResponseCompressionState get compressionState =>
      HttpClientResponseCompressionState.notCompressed;

  @override
  StreamSubscription<List<int>> listen(
    void Function(List<int> event)? onData, {
    Function? onError,
    void Function()? onDone,
    bool? cancelOnError,
  }) => Stream<List<int>>.value(bytes).listen(
    onData,
    onError: onError,
    onDone: onDone,
    cancelOnError: cancelOnError,
  );

  @override
  dynamic noSuchMethod(Invocation invocation) =>
      throw TestFailure('HttpClientResponse.${invocation.memberName}');
}

/// A [VideoPlayerPlatform] that records the players' data sources and calls and plays
/// nothing (as a2ui_flutter's own `test/support/fake_video_player_platform.dart`).
class _FakeVideoPlatform extends VideoPlayerPlatform {
  final sources = <DataSource>[];
  final calls = <String>[];
  final _events = <int, StreamController<VideoEvent>>{};

  void install() {
    final previous = VideoPlayerPlatform.instance;
    VideoPlayerPlatform.instance = this;
    addTearDown(() => VideoPlayerPlatform.instance = previous);
  }

  void initialize(int playerId) => _events[playerId]!.add(
    VideoEvent(
      eventType: VideoEventType.initialized,
      duration: const Duration(seconds: 5),
      size: const Size(160, 90),
    ),
  );

  @override
  Future<void> init() async {}

  @override
  Future<int?> createWithOptions(VideoCreationOptions options) async {
    final id = sources.length;
    sources.add(options.dataSource);
    _events[id] = StreamController<VideoEvent>(onCancel: Future<void>.value);
    return id;
  }

  @override
  Stream<VideoEvent> videoEventsFor(int playerId) => _events[playerId]!.stream;

  @override
  Future<void> dispose(int playerId) async {
    await _events.remove(playerId)?.close();
  }

  @override
  Future<void> play(int playerId) async => calls.add('play($playerId)');

  @override
  Future<void> pause(int playerId) async => calls.add('pause($playerId)');

  @override
  Future<void> setVolume(int playerId, double volume) async {}

  @override
  Future<void> seekTo(int playerId, Duration position) async {}

  @override
  Future<Duration> getPosition(int playerId) async => Duration.zero;

  @override
  Future<void> setLooping(int playerId, bool looping) async {}

  @override
  Future<void> setPlaybackSpeed(int playerId, double speed) async {}

  @override
  Future<void> setPreventsDisplaySleepDuringVideoPlayback(
    int playerId,
    bool preventsDisplaySleepDuringVideoPlayback,
  ) async {}

  @override
  Widget buildViewWithOptions(VideoViewOptions options) => const SizedBox();
}
