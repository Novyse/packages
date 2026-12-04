import 'dart:ffi';
import 'dart:io';

import '../novyse_audio.dart';

/// Android, iOS, macOS, Linux and Windows: the crate's `nf_set_mode_global`.
final NovyseAudioPlatform platform = _NativePlatform();

class _NativePlatform implements NovyseAudioPlatform {
  bool _tried = false;
  int Function(int mode)? _setModeGlobal;

  @override
  bool get available {
    _load();
    return _setModeGlobal != null;
  }

  /// The crate ships without DeepFilterNet (the `deep` feature is off), so
  /// `heavy` is not part of this build. The selector keeps the option visible
  /// but disabled on desktop until the download/sidecar path exists.
  @override
  bool supports(NoiseNode node) => node != NoiseNode.heavy;

  @override
  Future<bool> setNode(NoiseNode node) async {
    _load();
    final setModeGlobal = _setModeGlobal;
    if (setModeGlobal == null) return false;
    // 0 applied, -2 stored until the capture context attaches: both mean the
    // mode was accepted.
    return setModeGlobal(node.index) >= 0;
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
