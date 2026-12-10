import 'dart:ffi';
import 'dart:io';

import 'package:ffi/ffi.dart';

import '../novyse_audio.dart';

/// Android, iOS, macOS, Linux and Windows: the crate's `nf_set_mode_global`.
final NovyseAudioPlatform platform = _NativePlatform();

/// The crate's `NfFilters`, field for field.
///
/// Keep the order identical to `rust/src/config.rs`: a mismatch would be read
/// as a different selection, not as an error.
final class _NfFilters extends Struct {
  @Float()
  external double highPassHz;
  @Float()
  external double highPassQ;
  @Float()
  external double gateThresholdDb;
  @Float()
  external double gateRangeDb;
  @Float()
  external double gateAttackMs;
  @Float()
  external double gateHoldMs;
  @Float()
  external double gateReleaseMs;
  @Float()
  external double expanderThresholdDb;
  @Float()
  external double expanderRatio;
  @Float()
  external double expanderRangeDb;
  @Float()
  external double expanderAttackMs;
  @Float()
  external double expanderHoldMs;
  @Float()
  external double expanderReleaseMs;
  @Float()
  external double keystrokeDepthDb;
  @Float()
  external double keystrokeHoldMs;
  @Float()
  external double keystrokeSensitivity;
  @Float()
  external double gainTargetDb;
  @Float()
  external double gainMaxDb;
  @Uint32()
  external int gateEnabled;
  @Uint32()
  external int expanderEnabled;
  @Uint32()
  external int keystrokeEnabled;
  @Uint32()
  external int gainEnabled;
}

class _NativePlatform implements NovyseAudioPlatform {
  bool _tried = false;
  int Function(int mode)? _setModeGlobal;
  int Function(Pointer<_NfFilters> filters)? _setFilters;
  int Function()? _heavyAvailable;
  int Function(Pointer<Utf8> path)? _setDataDir;
  int? _heavy;

  @override
  bool get available {
    _load();
    return _setModeGlobal != null;
  }

  /// `light` and `strong` are part of the build; `heavy` is the DeepFilterNet
  /// pack the user installs, which the crate probes once per process.
  ///
  /// The probe loads the model (~200 ms) on this thread, never on the audio
  /// one, and caches the answer: a second call is free.
  @override
  bool supports(NoiseNode node) {
    if (node != NoiseNode.heavy) return true;
    final cached = _heavy;
    if (cached != null) return cached == 1;
    _load();
    final probe = _heavyAvailable;
    if (probe == null) return false;
    final result = probe();
    _heavy = result;
    return result == 1;
  }

  @override
  Future<bool> setNode(NoiseNode node) async {
    _load();
    final setModeGlobal = _setModeGlobal;
    if (setModeGlobal == null) return false;
    // 0 applied, -2 stored until the capture context attaches: both mean the
    // mode was accepted. Only -1 is a refusal.
    return setModeGlobal(node.index) != -1;
  }

  @override
  Future<bool> setFilters(AudioFilters filters) async {
    _load();
    final setFilters = _setFilters;
    if (setFilters == null) return false;
    // One struct per change, on the caller's thread: the audio thread only
    // reads the atomics the crate stores from it.
    final native = calloc<_NfFilters>();
    try {
      native.ref
        ..highPassHz = filters.highPassHz
        ..highPassQ = filters.highPassQ
        ..gateThresholdDb = filters.gateThresholdDb
        ..gateRangeDb = filters.gateRangeDb
        ..gateAttackMs = filters.gateAttackMs
        ..gateHoldMs = filters.gateHoldMs
        ..gateReleaseMs = filters.gateReleaseMs
        ..expanderThresholdDb = filters.expanderThresholdDb
        ..expanderRatio = filters.expanderRatio
        ..expanderRangeDb = filters.expanderRangeDb
        ..expanderAttackMs = filters.expanderAttackMs
        ..expanderHoldMs = filters.expanderHoldMs
        ..expanderReleaseMs = filters.expanderReleaseMs
        ..keystrokeDepthDb = filters.keystrokeDepthDb
        ..keystrokeHoldMs = filters.keystrokeHoldMs
        ..keystrokeSensitivity = filters.keystrokeSensitivity
        ..gainTargetDb = filters.gainTargetDb
        ..gainMaxDb = filters.gainMaxDb
        ..gateEnabled = filters.noiseGate ? 1 : 0
        ..expanderEnabled = filters.expander ? 1 : 0
        ..keystrokeEnabled = filters.keystrokeAttenuation ? 1 : 0
        ..gainEnabled = filters.gain ? 1 : 0;
      return setFilters(native) == 0;
    } finally {
      calloc.free(native);
    }
  }

  /// The pack is looked up in `<path>/audio/dfn`; the crate never guesses the
  /// app identity, so this is the only source of that directory.
  @override
  Future<bool> useDataDirectory(String path) async {
    _load();
    final setDataDir = _setDataDir;
    if (setDataDir == null) return false;
    final native = path.toNativeUtf8();
    try {
      if (setDataDir(native) != 0) return false;
    } finally {
      calloc.free(native);
    }
    // The previous answer was for another directory: ask again on next probe.
    _heavy = null;
    return true;
  }

  void _load() {
    if (_tried) return;
    _tried = true;
    final library = _open();
    if (library == null) return;
    try {
      _setModeGlobal = library
          .lookupFunction<Int32 Function(Uint32), int Function(int)>(
            'nf_set_mode_global',
          );
    } on ArgumentError {
      _setModeGlobal = null;
    }
    try {
      _setFilters = library
          .lookupFunction<
            Int32 Function(Pointer<_NfFilters>),
            int Function(Pointer<_NfFilters>)
          >('nf_set_filters_global');
    } on ArgumentError {
      _setFilters = null;
    }
    try {
      _setDataDir = library
          .lookupFunction<
            Int32 Function(Pointer<Utf8>),
            int Function(Pointer<Utf8>)
          >('nf_set_data_dir');
    } on ArgumentError {
      _setDataDir = null;
    }
    try {
      _heavyAvailable = library
          .lookupFunction<Int32 Function(), int Function()>(
            'nf_heavy_available',
          );
    } on ArgumentError {
      _heavyAvailable = null;
    }
  }

  DynamicLibrary? _open() {
    final name = Platform.isWindows
        ? 'novyse_audio.dll'
        : Platform.isMacOS || Platform.isIOS
        ? 'novyse_audio'
        : 'libnovyse_audio.so';
    // The bundle layout first: the library ships next to the plugin. Trusting
    // the loader search path alone breaks as soon as the bundle is moved.
    final executable = File(Platform.resolvedExecutable).parent.path;
    for (final path in <String>['$executable/lib/$name', name]) {
      try {
        return DynamicLibrary.open(path);
      } on ArgumentError {
        continue;
      }
    }
    return null;
  }
}
