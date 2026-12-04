import 'screen_audio_types.dart';

/// The web captures screen audio through getDisplayMedia: nothing to do here.
final ScreenAudioImpl impl = ScreenAudioImpl();

class ScreenAudioImpl {
  bool get available => false;

  Future<ScreenShareAudioCapabilities> capabilities() async =>
      const ScreenShareAudioCapabilities(note: 'the browser captures audio');

  Future<List<ScreenShareAudioApp>> apps() async => const [];

  Future<bool> start(int sessionId, ScreenShareAudioTarget target) async =>
      false;

  Future<bool> stop(int sessionId) async => false;
}
