/// What a DeepFilterNet pack is: the prebuilt library and the model of one
/// platform, pinned by the same digests `scripts/install-dfn.sh` uses.
///
/// This half is free of `dart:io` and `dart:ffi`, so the constants are shared
/// by the native installer and by the stub the web build gets.
library;

import 'package:flutter/foundation.dart';

/// `DeepFilterNet3_onnx.tar.gz`, 7.983.136 bytes.
const String dfnModelName = 'DeepFilterNet3_onnx.tar.gz';
const String dfnModelSha256 =
    'c94d91f70911001c946e0fabb4aa9adc37045f45a03b56008cb0c8244cb63616';
const int dfnModelBytes = 7983136;

/// One platform's artifacts and what to take out of the wheel.
@immutable
class DfnAsset {
  const DfnAsset({
    required this.wheel,
    required this.wheelPath,
    required this.wheelSha256,
    required this.member,
    required this.library,
    this.modelName = dfnModelName,
    this.modelSha256 = dfnModelSha256,
    this.modelBytes = dfnModelBytes,
  });

  final String wheel;

  /// `<aa>/<bb>/<sha256>` as the PyPI file tree stores it.
  final String wheelPath;

  final String wheelSha256;

  /// The library inside the wheel.
  final String member;

  /// Its name inside the pack, the one `libdf` is opened as.
  final String library;

  final String modelName;
  final String modelSha256;
  final int modelBytes;

  String get url => 'https://files.pythonhosted.org/packages/$wheelPath/$wheel';

  static const DfnAsset linuxX64 = DfnAsset(
    wheel: 'deepfilternet_slim-0.1.0-py3-none-manylinux_2_28_x86_64.whl',
    wheelPath:
        '5f/44/a17bf14f44c331e018847ab0a7c09f5e3c98f38b9b9988c61df35afa9a03',
    wheelSha256:
        '154f15e38a3b114dc51e7a5e524cd719e99f2252200e5f635474db78db9f753e',
    member: 'libdeepfilter.so',
    library: 'libdf.so',
  );

  static const DfnAsset linuxArm64 = DfnAsset(
    wheel: 'deepfilternet_slim-0.1.0-py3-none-manylinux_2_28_aarch64.whl',
    wheelPath:
        'b8/3f/592927a86731c6f443eb698c00d6049043aed321f4cace7320b38ab4035d',
    wheelSha256:
        '4aff696052c40ed73a1b26c5364529222f0ca15de759995e1ce2dea7466be3b8',
    member: 'libdeepfilter.so',
    library: 'libdf.so',
  );

  static const DfnAsset macOSArm64 = DfnAsset(
    wheel: 'deepfilternet_slim-0.1.0-py3-none-macosx_11_0_arm64.whl',
    wheelPath:
        '9e/74/c34d70b467156048dd020b5edcbb2dc575b2483113b4f842d6c5781a980a',
    wheelSha256:
        'f264539d641d98360af63a715fd444be739bcb0adcdad46322767f955693f189',
    member: 'libdeepfilter.dylib',
    library: 'libdf.dylib',
  );

  static const DfnAsset macOSX64 = DfnAsset(
    wheel: 'deepfilternet_slim-0.1.0-py3-none-macosx_10_15_x86_64.whl',
    wheelPath:
        '4e/9b/0b6fbbc950b60b478c7f01ce1c118c067c8c3bd9a341eec24f4d6ae21776',
    wheelSha256:
        'b27dc594406df865fe4324da1074a7153abd76a24ad082cf8794e082c627b25d',
    member: 'libdeepfilter.dylib',
    library: 'libdf.dylib',
  );

  /// Windows on ARM has no prebuilt wheel, same as the script.
  static const DfnAsset windowsX64 = DfnAsset(
    wheel: 'deepfilternet_slim-0.1.0-py3-none-win_amd64.whl',
    wheelPath:
        'ec/a6/7b35f6b960494f2081bb340e97d584e99aa27b2eaafd77d5d270bac16176',
    wheelSha256:
        'de8f866bebdb52b41026aee3be2ee081bb8bfeabf371e642c487950f469fa777',
    member: 'deepfilter.dll',
    library: 'df.dll',
  );
}

/// A pack that could not be installed or removed.
///
/// [code] is why: `unsupported_platform`, `download_failed`, `corrupt_pack` or
/// `cache_unavailable`.
class DfnInstallException implements Exception {
  const DfnInstallException(this.code, this.message);

  final String code;
  final String message;

  @override
  String toString() => 'DfnInstallException($code): $message';
}
