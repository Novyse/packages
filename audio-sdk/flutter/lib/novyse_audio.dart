export 'dfn_installer.dart';
export 'screen_audio.dart';

import 'src/novyse_audio_stub.dart'
    if (dart.library.io) 'src/novyse_audio_native.dart'
    if (dart.library.js_interop) 'src/novyse_audio_web.dart' as impl;

/// Node applied to the captured microphone.
///
/// - `off`: no node, the samples reach the encoder untouched.
/// - `light`: RNNoise.
/// - `strong`: RNNoise plus a downward expander on what it leaves.
/// - `heavy`: DeepFilterNet3. Falls back to `light` when the model cannot
///   load, and to `light` on the web, where only RNNoise is built.
enum NoiseNode { off, light, strong, heavy }

/// Client-side noise reduction, between WebRTC's capture and Opus.
///
/// The pipeline is: WebRTC captures the microphone (every built-in filter is
/// off, see the app's media constraints) → the node → the same buffer goes
/// back into WebRTC → Opus → the server. Nothing leaves the device and no
/// server takes part in the filter.
///
/// Every failure path is "filter off", never a broken call: a platform
/// without the hook, a missing library or a node that cannot run all fall
/// back to passthrough.
class NovyseAudio {
  NovyseAudio._();

  /// The platform implementation: direct in the app on native platforms,
  /// through an `AudioWorklet` on the web.
  static final NovyseAudioPlatform _platform = impl.platform;

  /// Whether the node can run on this platform.
  static bool get available => _platform.available;

  /// Whether [node] can run here.
  ///
  /// `light` and `strong` ship with the build. `heavy` is DeepFilterNet, which
  /// the user installs separately (`audio-sdk/scripts/install-dfn.sh`): this
  /// probes the pack once, loads the model off the audio thread (~200 ms) and
  /// caches the answer for the process. The web build has no `heavy` at all.
  static bool supports(NoiseNode node) => _platform.supports(node);

  /// Selects the node for the next capture frame.
  ///
  /// Safe from any thread and on every platform: on native platforms the
  /// samples never cross the Dart boundary, so this only stores the mode the
  /// crate applies on its next frame. Returns false when the filter is not
  /// available, which the caller treats as "filter off".
  static Future<bool> setNode(NoiseNode node) => _platform.setNode(node);

  /// The directory the app keeps its data in, normally
  /// `getApplicationSupportDirectory()`.
  ///
  /// The DeepFilterNet pack is looked up in `<path>/audio/dfn`, inside the
  /// folder the app already owns: uninstalling the app removes the pack with
  /// everything else, and the development and production builds keep their own
  /// copies. Call it once at startup, before anything asks for [supports]:
  /// a probe that already ran is repeated against the new directory.
  ///
  /// Returns false where a pack cannot be loaded at all (web, mobile).
  static Future<bool> useDataDirectory(String path) =>
      _platform.useDataDirectory(path);
}

/// Implemented by every platform: the native bridge and the web worklet.
abstract interface class NovyseAudioPlatform {
  bool get available;

  /// Whether [node] is built for this platform.
  bool supports(NoiseNode node);

  Future<bool> setNode(NoiseNode node);

  Future<bool> useDataDirectory(String path);
}
