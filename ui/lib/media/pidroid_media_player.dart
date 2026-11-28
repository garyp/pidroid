// Copyright 2024 Google LLC
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     https://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.
//
// Modified for PiDroid (plan 1d Task 15): a copy of a2ui_flutter 0.5.0's `MediaPlayer`
// (`lib/src/catalog/basic/media.dart`) that plays a file Rust staged instead of an `http(s)`
// URL. Kept until a2ui_flutter offers a source hook (a controller factory or source resolver);
// then this copy goes.

import 'dart:async';
import 'dart:io';

// Flutter 3.47 deprecated this library; see shell.dart.
// ignore: deprecated_member_use
import 'package:flutter/material.dart';
import 'package:video_player/video_player.dart';

import '../gateway/gateway.dart';
import '../src/rust/ui/api/types.dart';
import 'pidroid_image.dart';

/// Plays the media at [src] (a PiDroid file path or an `http(s)` or `data:` URL) with a play
/// button and a progress bar, below the video frame for [UiMediaKind.video]. Rust stages the
/// source as a file (`Gateway.media`: grants, egress, a sniffed type, progressive files
/// only), and `VideoPlayerController.file` plays it: on Android ExoPlayer (Media3), whose
/// extractors run in the app process as Java code and whose decoders run in Android's media
/// codec processes. Flutter fetches nothing. A source the media URL rules refuse renders
/// nothing; one Rust refuses shows [MediaPlaceholder]. [posterSrc] is staged like an `Image`
/// ([PidroidImage]). Like `video_player`'s default, nothing plays in the background: playback
/// pauses when the app is paused (Android 17 background-audio hardening).
class PidroidMediaPlayer extends StatefulWidget {
  const PidroidMediaPlayer({
    super.key,
    required this.src,
    required this.gateway,
    required this.kind,
    this.posterSrc,
  });

  final String src;
  final Gateway gateway;
  final UiMediaKind kind;
  final String? posterSrc;

  @override
  State<PidroidMediaPlayer> createState() => _PidroidMediaPlayerState();
}

class _PidroidMediaPlayerState extends State<PidroidMediaPlayer>
    with WidgetsBindingObserver {
  VideoPlayerController? _controller;
  bool _failed = false;

  /// Rust's refusal, shown as a placeholder.
  Object? _refusal;

  /// Whether the source renders at all ([acceptableMediaUrl]).
  bool _accepted = false;

  /// Whether the media at the current source has been played.
  bool _played = false;

  /// Bumped on each open, so a late stage of an older source is dropped.
  int _generation = 0;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
    _open();
  }

  @override
  void didUpdateWidget(PidroidMediaPlayer oldWidget) {
    super.didUpdateWidget(oldWidget);
    if (widget.src == oldWidget.src && widget.kind == oldWidget.kind) return;
    unawaited(_controller?.dispose());
    _open();
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    if (state == AppLifecycleState.paused) unawaited(_controller?.pause());
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    unawaited(_controller?.dispose());
    super.dispose();
  }

  void _open() {
    final generation = ++_generation;
    _controller = null;
    _failed = false;
    _refusal = null;
    _played = false;
    _accepted = acceptableMediaUrl(widget.src);
    if (!_accepted) return;
    widget.gateway
        .media(trimMediaUrl(widget.src), widget.kind)
        .then(
          (media) {
            if (!mounted || generation != _generation) return;
            final controller = VideoPlayerController.file(File(media.path));
            setState(() => _controller = controller);
            controller.initialize().catchError((Object _) {
              if (mounted && identical(_controller, controller)) {
                setState(() => _failed = true);
              }
            });
          },
          onError: (Object e) {
            if (mounted && generation == _generation) {
              setState(() => _refusal = e);
            }
          },
        );
  }

  @override
  Widget build(BuildContext context) {
    if (!_accepted) return const SizedBox.shrink();
    if (_refusal case final e?) {
      return MediaPlaceholder(
        text: mediaPlaceholderText(widget.src, e),
        icon: widget.kind == UiMediaKind.video
            ? Icons.videocam_off_outlined
            : Icons.music_off_outlined,
      );
    }
    final VideoPlayerController? controller = _controller;
    if (controller == null) return _build(context, null, _failed);
    return ValueListenableBuilder(
      valueListenable: controller,
      builder: (context, value, _) =>
          _build(context, controller, _failed || value.hasError),
    );
  }

  Widget _build(
    BuildContext context,
    VideoPlayerController? controller,
    bool failed,
  ) {
    final VideoPlayerValue? value = failed ? null : controller?.value;
    final bool ready = value?.isInitialized ?? false;
    final bool playing = value?.isPlaying ?? false;
    final bool started =
        ready && (_played || playing || value!.position > Duration.zero);
    final Color errorColor = Theme.of(context).colorScheme.error;
    final Widget blank = ColoredBox(
      color: Theme.of(context).colorScheme.surfaceContainerHighest,
      child: failed ? const Icon(Icons.videocam_off) : null,
    );
    final String poster = widget.posterSrc ?? '';
    // Staged only once the media itself is: a refused source loads no poster either.
    final bool hasPoster =
        !failed && controller != null && acceptableMediaUrl(poster);
    return Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        if (widget.kind == UiMediaKind.video)
          AspectRatio(
            aspectRatio: ready ? value!.aspectRatio : 16 / 9,
            child: started || (ready && !hasPoster)
                ? VideoPlayer(controller!)
                : hasPoster
                ? PidroidImage(
                    src: poster,
                    gateway: widget.gateway,
                    fit: 'cover',
                  )
                : blank,
          ),
        Row(
          children: [
            if (failed)
              Icon(Icons.error_outline, color: errorColor)
            else
              IconButton(
                tooltip: playing ? 'Pause' : 'Play',
                icon: Icon(playing ? Icons.pause : Icons.play_arrow),
                onPressed: !ready
                    ? null
                    : playing
                    ? controller!.pause
                    : () {
                        _played = true;
                        unawaited(controller!.play());
                      },
              ),
            Expanded(
              child: value == null || controller == null
                  ? const LinearProgressIndicator(value: 0)
                  : VideoProgressIndicator(controller, allowScrubbing: true),
            ),
          ],
        ),
      ],
    );
  }
}
