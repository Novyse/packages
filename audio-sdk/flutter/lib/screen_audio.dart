import 'src/screen_audio_impl_stub.dart'
    if (dart.library.io) 'src/screen_audio_impl_native.dart' as impl;
import 'src/screen_audio_types.dart';

export 'src/screen_audio_types.dart';

/// Screen-share audio: the desktop without this app, or one application.
///
/// The WebRTC plugin only owns the track; the platform capture is here and
/// pushes into it through the session id, so no sample ever crosses Dart.
class NovyseScreenAudio {
  NovyseScreenAudio._();

  /// Whether this platform can capture at all.
  static bool get available => impl.impl.available;

  /// What this platform supports, asked once when the share menu opens.
  static Future<ScreenShareAudioCapabilities> capabilities() =>
      impl.impl.capabilities();

  /// The applications playing audio right now, for the per-app target.
  static Future<List<ScreenShareAudioApp>> apps() => impl.impl.apps();

  /// Starts capturing [target] into the WebRTC track of [sessionId].
  /// Returns false when the platform refused the target, which the caller
  /// treats as "no audio" rather than a failed share.
  static Future<bool> start({
    required int sessionId,
    required ScreenShareAudioTarget target,
  }) =>
      impl.impl.start(sessionId, target);

  /// Stops capturing for [sessionId]. Safe to call twice.
  static Future<bool> stop(int sessionId) => impl.impl.stop(sessionId);
}
