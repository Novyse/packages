/// The web and mobile build of the pack installer: no pack, no files.
///
/// Same API as `dfn_installer_io.dart` so `novyse_audio.dart` can export one
/// name: `heavy` is not offered there, so every call either does nothing or
/// says why it cannot.
library;

import 'package:dio/dio.dart';

import 'dfn_pack.dart';

export 'dfn_pack.dart';

/// No `dart:ffi` here: the platform has no prebuilt pack to look for.
DfnAsset? currentDfnAsset() => null;

/// Downloads, measures and removes the pack `NoiseNode.heavy` runs.
///
/// On the web there is nothing to install: `heavy` is not part of the build.
abstract final class DfnInstaller {
  /// Where the manual install is documented.
  static const String guideUrl =
      'https://github.com/Novyse/packages/blob/main/audio-sdk/docs/deepfilternet.md';

  /// Where the pack would live inside the data directory.
  static String pathIn(String dataDirectory) => '$dataDirectory/audio/dfn';

  static Future<String> install({
    void Function(int received, int total)? onProgress,
    bool force = false,
    Dio? dio,
    String? dataDirectory,
    DfnAsset? asset,
  }) async => throw const DfnInstallException(
    'unsupported_platform',
    'DeepFilterNet has no prebuilt pack for this platform',
  );

  /// Nothing can be installed here, so the pack always measures zero.
  static Future<int> installedBytes({String? dataDirectory}) async => 0;

  static Future<void> remove({String? dataDirectory}) async =>
      throw const DfnInstallException(
        'unsupported_platform',
        'There is no pack to remove on this platform',
      );
}
