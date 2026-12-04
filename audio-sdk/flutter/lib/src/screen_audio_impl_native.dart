import 'dart:convert';
import 'dart:ffi';
import 'dart:io';

import 'package:ffi/ffi.dart';

import 'screen_audio_types.dart';

/// The capture lives in this plugin's native library, not in the WebRTC one.
final ScreenAudioImpl impl = ScreenAudioImpl();

typedef _CapsNative = Int32 Function(
    Pointer<Int32>, Pointer<Int32>, Pointer<Int32>, Pointer<Utf8>, Int32);
typedef _CapsDart = int Function(
    Pointer<Int32>, Pointer<Int32>, Pointer<Int32>, Pointer<Utf8>, int);
typedef _AppsNative = Int32 Function(Pointer<Utf8>, Int32);
typedef _AppsDart = int Function(Pointer<Utf8>, int);
typedef _StartNative = Int32 Function(Int32, Pointer<Utf8>, Uint32, Pointer<Utf8>, Int32);
typedef _StartDart = int Function(int, Pointer<Utf8>, int, Pointer<Utf8>, int);
typedef _StopNative = Int32 Function(Uint32);
typedef _StopDart = int Function(int);

class ScreenAudioImpl {
  bool get available => _load();

  Future<ScreenShareAudioCapabilities> capabilities() async {
    if (!_load()) return const ScreenShareAudioCapabilities(note: 'no capture');
    final desktop = malloc<Int32>();
    final perApp = malloc<Int32>();
    final excludesSelf = malloc<Int32>();
    final note = malloc<Uint8>(512).cast<Utf8>();
    try {
      _caps!(desktop, perApp, excludesSelf, note, 512);
      return ScreenShareAudioCapabilities(
        desktop: desktop.value != 0,
        perApp: perApp.value != 0,
        excludesSelf: excludesSelf.value != 0,
        note: note.toDartString(),
      );
    } finally {
      malloc.free(desktop);
      malloc.free(perApp);
      malloc.free(excludesSelf);
      malloc.free(note);
    }
  }

  Future<List<ScreenShareAudioApp>> apps() async {
    if (!_load()) return const [];
    final buffer = malloc<Uint8>(16384).cast<Utf8>();
    try {
      final needed = _apps!(buffer, 16384);
      if (needed <= 0) return const [];
      final decoded = jsonDecode(buffer.toDartString());
      return [
        for (final entry in decoded as List)
          ScreenShareAudioApp(
            id: (entry as Map)['id'] as String,
            name: entry['name'] as String,
          ),
      ];
    } catch (_) {
      return const [];
    } finally {
      malloc.free(buffer);
    }
  }

  Future<bool> start(int sessionId, ScreenShareAudioTarget target) async {
    if (!_load() || sessionId <= 0) return false;
    final id = target.id.toNativeUtf8();
    final error = malloc<Uint8>(512).cast<Utf8>();
    try {
      final status = _start!(
          target.kind.index, id, sessionId, error, 512);
      if (status != 0) {
        stderr.writeln('[NovyseAudio] screen audio not started: '
            '${error.toDartString()}');
      }
      return status == 0;
    } finally {
      malloc.free(id);
      malloc.free(error);
    }
  }

  Future<bool> stop(int sessionId) async {
    if (!_load() || sessionId <= 0) return false;
    return _stop!(sessionId) == 0;
  }

  DynamicLibrary? _library;
  bool _tried = false;
  _CapsDart? _caps;
  _AppsDart? _apps;
  _StartDart? _start;
  _StopDart? _stop;

  bool _load() {
    if (_tried) return _library != null;
    _tried = true;
    final library = _open();
    if (library == null) return false;
    try {
      _caps = library.lookupFunction<_CapsNative, _CapsDart>(
          'novyse_screen_audio_capabilities');
      _apps =
          library.lookupFunction<_AppsNative, _AppsDart>('novyse_screen_audio_apps');
      _start = library.lookupFunction<_StartNative, _StartDart>(
          'novyse_screen_audio_start');
      _stop =
          library.lookupFunction<_StopNative, _StopDart>('novyse_screen_audio_stop');
    } on ArgumentError {
      _caps = null;
      _apps = null;
      _start = null;
      _stop = null;
      _library = null;
      return false;
    }
    _library = library;
    return true;
  }

  DynamicLibrary? _open() {
    final name = Platform.isWindows
        ? 'novyse_audio_plugin.dll'
        : Platform.isMacOS
            ? 'novyse_audio_plugin.framework/novyse_audio_plugin'
            : 'libnovyse_audio_plugin.so';
    // The bundle layout first, then the loader search path.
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
