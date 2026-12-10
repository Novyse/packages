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

/// Extra capture filters, applied after the denoiser and before the encoder.
///
/// Every stage is optional and independent of the noise node: `off` plus a gate
/// is a valid setup. Levels are dBFS, so thresholds are negative; the crate
/// clamps every value, so a stale or malformed setting lands on the nearest
/// sane one instead of silencing the microphone.
class AudioFilters {
  const AudioFilters({
    this.highPassHz = 0,
    this.highPassQ = 0.707,
    this.noiseGate = false,
    this.gateThresholdDb = -42,
    this.gateRangeDb = 80,
    this.gateAttackMs = 2,
    this.gateHoldMs = 40,
    this.gateReleaseMs = 120,
    this.expander = false,
    this.expanderThresholdDb = -50,
    this.expanderRatio = 2.5,
    this.expanderRangeDb = 24,
    this.expanderAttackMs = 20,
    this.expanderHoldMs = 0,
    this.expanderReleaseMs = 200,
    this.keystrokeAttenuation = false,
    this.keystrokeDepthDb = 12,
    this.keystrokeHoldMs = 40,
    this.keystrokeSensitivity = 0.6,
    this.gain = true,
    this.gainTargetDb = -18,
    this.gainMaxDb = 12,
  });

  /// High-pass cutoff in Hz. 0 leaves the stage off.
  final double highPassHz;

  /// High-pass resonance. 0.707 is flat (Butterworth), higher peaks at the
  /// cutoff, lower starts cutting earlier and gentler.
  final double highPassQ;

  /// Mutes whatever stays under [gateThresholdDb].
  final bool noiseGate;

  /// Level in dBFS where the gate starts closing.
  final double gateThresholdDb;

  /// How far the closed gate pushes the signal down, in dB.
  final double gateRangeDb;

  /// Gate opening time, in ms.
  final double gateAttackMs;

  /// How long the gate stays open after the level drops, in ms.
  final double gateHoldMs;

  /// Gate closing time, in ms.
  final double gateReleaseMs;

  /// Pushes what stays under [expanderThresholdDb] further down.
  final bool expander;

  /// Level in dBFS where the expander starts working.
  final double expanderThresholdDb;

  /// Downward ratio. 1.0 means no expansion, 8.0 the steepest the crate takes.
  final double expanderRatio;

  /// How far the expander pushes under the threshold, in dB.
  final double expanderRangeDb;

  /// Expander opening time, in ms.
  final double expanderAttackMs;

  /// How long the expander stays open after the level drops, in ms.
  final double expanderHoldMs;

  /// Expander closing time, in ms.
  final double expanderReleaseMs;

  /// Ducks keyboard clicks by [keystrokeDepthDb] for [keystrokeHoldMs].
  final bool keystrokeAttenuation;

  /// How far a click is pushed down, in dB.
  final double keystrokeDepthDb;

  /// How long the duck lasts after a click, in ms.
  final double keystrokeHoldMs;

  /// How eager the click detector is (0..1): higher catches more clicks, lower
  /// only the sharpest and loudest bursts.
  final double keystrokeSensitivity;

  /// The loudness stage: keeps speech at [gainTargetDb] without pumping.
  final bool gain;

  /// Loudness target in dBFS.
  final double gainTargetDb;

  /// Loudest boost the loudness stage may apply, in dB.
  final double gainMaxDb;

  /// Nothing switched on: the samples reach the encoder untouched.
  static const none = AudioFilters(gain: false);

  /// Whether every stage is off.
  bool get isNone =>
      highPassHz <= 0 &&
      !noiseGate &&
      !expander &&
      !keystrokeAttenuation &&
      !gain;
}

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

  /// Applies [filters]: high-pass, noise gate, expander, keystroke attenuator.
  ///
  /// Like [setNode], this only stores the selection the crate applies on its
  /// next capture frame, so it is safe while a call is running. Returns false
  /// when the platform has no node, which the caller treats as "filters off".
  static Future<bool> setFilters(AudioFilters filters) =>
      _platform.setFilters(filters);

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

  Future<bool> setFilters(AudioFilters filters);

  Future<bool> useDataDirectory(String path);
}
