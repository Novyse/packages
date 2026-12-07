/// Installs the DeepFilterNet pack on a desktop platform.
///
/// Port of `scripts/install-dfn.sh`: the same wheel, pinned by the same
/// digests, unpacked into `<data>/audio/dfn` — the folder the app already
/// owns, so uninstalling the app removes the pack with everything else.
///
/// Nothing is delegated to `curl`, `unzip` or `strip`: the download streams
/// through SHA-256, the wheel is read entry by entry, the pack is written into
/// a staging directory and swapped in with a rename, so a reader sees either
/// the previous pack or the complete new one. That is what makes it work on
/// Windows too, where there is no shell to run, and it needs no tool of the
/// system at all: `strip` is not ported because the library in the wheel is
/// already stripped (16.7 MB of code, 440 bytes of symbols).
///
/// The `--build` path of the script (cargo + git from upstream sources) stays a
/// developer tool: it needs a toolchain the user's machine does not have.
library;

import 'dart:convert';
import 'dart:ffi' show Abi;
import 'dart:io';

import 'package:archive/archive.dart';
import 'package:crypto/crypto.dart';
import 'package:dio/dio.dart';
import 'package:flutter/foundation.dart';
import 'package:path/path.dart' as p;
import 'package:path_provider/path_provider.dart';

import '../novyse_audio.dart';

export 'dfn_pack.dart';

/// The asset of the running machine, `null` when there is none.
DfnAsset? currentDfnAsset() => switch (Abi.current()) {
  Abi.linuxX64 => DfnAsset.linuxX64,
  Abi.linuxArm64 => DfnAsset.linuxArm64,
  Abi.macosArm64 => DfnAsset.macOSArm64,
  Abi.macosX64 => DfnAsset.macOSX64,
  Abi.windowsX64 => DfnAsset.windowsX64,
  _ => null,
};

/// Downloads, measures and removes the pack `NoiseNode.heavy` runs.
abstract final class DfnInstaller {
  /// Where the manual install is documented, for a machine the download
  /// cannot reach (a proxy, a store build, an offline box).
  static const String guideUrl =
      'https://github.com/Novyse/packages/blob/main/audio-sdk/docs/deepfilternet.md';

  /// Where the pack lives inside the directory passed to
  /// `NovyseAudio.useDataDirectory`.
  static String pathIn(String dataDirectory) =>
      p.join(dataDirectory, 'audio', 'dfn');

  /// Downloads and installs the pack, returning its directory.
  ///
  /// [onProgress] reports `received` bytes; a pack that is already in place is
  /// kept unless [force], because replacing a library the process has mapped
  /// would corrupt it. [dataDirectory], [asset] and [dio] exist for tests.
  ///
  /// Throws [DfnInstallException] with `unsupported_platform`,
  /// `download_failed`, `corrupt_pack` or `cache_unavailable`.
  static Future<String> install({
    void Function(int received, int total)? onProgress,
    bool force = false,
    Dio? dio,
    String? dataDirectory,
    DfnAsset? asset,
  }) async {
    final pinned = asset ?? currentDfnAsset();
    if (pinned == null) {
      throw DfnInstallException(
        'unsupported_platform',
        'No prebuilt DeepFilterNet for ${Platform.operatingSystem} '
        '${Abi.current()}',
      );
    }

    final support =
        dataDirectory ?? (await getApplicationSupportDirectory()).path;
    final target = Directory(pathIn(support));
    final library = File(p.join(target.path, pinned.library));
    final model = File(p.join(target.path, pinned.modelName));

    if (!force && _looksInstalled(pinned, library, model)) {
      debugPrint('[DfnInstaller] already installed in ${target.path}');
      await _arm(support);
      return target.path;
    }

    final work = await Directory.systemTemp.createTemp('novyse-dfn-');
    final staging = Directory('${target.path}.staging');

    try {
      await target.parent.create(recursive: true);
      if (staging.existsSync()) staging.deleteSync(recursive: true);
      await staging.create(recursive: true);

      final wheel = File(p.join(work.path, pinned.wheel));
      await _download(pinned, wheel, dio ?? Dio(), onProgress);
      await _unpack(wheel, staging, pinned);
      await _checkModel(File(p.join(staging.path, pinned.modelName)), pinned);
      await _writeProvenance(staging, pinned);
      await _swap(staging, target);
    } finally {
      if (staging.existsSync()) {
        try {
          staging.deleteSync(recursive: true);
        } catch (_) {
          // A staging directory that cannot be removed is not a failure.
        }
      }

      try {
        work.deleteSync(recursive: true);
      } catch (_) {
        // Same for the scratch directory of the wheel.
      }
    }

    final bytes = await installedBytes(dataDirectory: support);
    debugPrint('[DfnInstaller] installed in ${target.path} ($bytes bytes)');

    await _arm(support);

    return target.path;
  }

  /// Whether what is on disk can be the pinned pack.
  ///
  /// Existence alone is not enough: a folder left behind by an interrupted
  /// download holds empty files, and treating it as installed is how the app
  /// ends up reporting a pack that cannot load. The check is the crate's one
  /// (the model has a fixed size), so a bad folder is replaced.
  static bool _looksInstalled(DfnAsset asset, File library, File model) {
    try {
      return library.lengthSync() > 0 &&
          model.lengthSync() == asset.modelBytes;
    } catch (_) {
      return false;
    }
  }

  /// Bytes the pack occupies on disk, `0` when it is not installed.
  static Future<int> installedBytes({String? dataDirectory}) async {
    final support =
        dataDirectory ?? (await getApplicationSupportDirectory()).path;
    final target = Directory(pathIn(support));
    if (!target.existsSync()) return 0;

    var total = 0;
    try {
      for (final entity in target.listSync(recursive: true)) {
        if (entity is File) total += entity.lengthSync();
      }
    } catch (error) {
      debugPrint('[DfnInstaller] could not size the pack: $error');
      return 0;
    }

    return total;
  }

  /// Deletes the pack, so `heavy` goes back to being unavailable.
  ///
  /// The crate never unloads a library it opened: on Windows the file stays
  /// locked until the app quits, so removing a pack this session already used
  /// fails with `cache_unavailable` instead of leaving half a pack behind.
  static Future<void> remove({String? dataDirectory}) async {
    final support =
        dataDirectory ?? (await getApplicationSupportDirectory()).path;
    final target = Directory(pathIn(support));

    for (final directory in [
      target,
      Directory('${target.path}.staging'),
      Directory('${target.path}.previous'),
    ]) {
      if (!directory.existsSync()) continue;

      try {
        await directory.delete(recursive: true);
      } on FileSystemException catch (error) {
        throw DfnInstallException(
          'cache_unavailable',
          'The pack could not be removed: ${error.message}',
        );
      }
    }

    debugPrint('[DfnInstaller] removed ${target.path}');

    await _arm(support);
  }

  /// Streams the wheel to [destination], verifying the digest while it writes:
  /// nothing is buffered twice and nothing is trusted.
  static Future<void> _download(
    DfnAsset asset,
    File destination,
    Dio dio,
    void Function(int received, int total)? onProgress,
  ) async {
    final digest = _DigestSink();
    final hasher = sha256.startChunkedConversion(digest);
    var received = 0;

    try {
      debugPrint('[DfnInstaller] GET ${asset.url}');

      final response = await dio.get<ResponseBody>(
        asset.url,
        options: Options(
          responseType: ResponseType.stream,
          followRedirects: true,
          receiveTimeout: const Duration(minutes: 5),
        ),
      );

      final body = response.data;
      if (body == null) {
        throw const DfnInstallException('download_failed', 'Empty response');
      }

      final sink = destination.openWrite();
      try {
        await for (final chunk in body.stream) {
          received += chunk.length;
          hasher.add(chunk);
          sink.add(chunk);
          onProgress?.call(received, 0);
        }

        await sink.flush();
      } finally {
        await sink.close();
      }
    } on DioException catch (error) {
      if (destination.existsSync()) destination.deleteSync();
      throw DfnInstallException(
        'download_failed',
        error.message ?? 'The wheel could not be downloaded',
      );
    } on DfnInstallException {
      if (destination.existsSync()) destination.deleteSync();
      rethrow;
    } catch (error) {
      if (destination.existsSync()) destination.deleteSync();
      throw DfnInstallException('download_failed', '$error');
    }

    hasher.close();

    final installed = digest.value?.toString().toLowerCase();
    if (installed != asset.wheelSha256) {
      destination.deleteSync();
      throw DfnInstallException(
        'corrupt_pack',
        'The wheel digest is $installed, expected ${asset.wheelSha256}',
      );
    }
  }

  /// Writes the library, the model and the licenses out of the wheel.
  static Future<void> _unpack(
    File wheel,
    Directory staging,
    DfnAsset asset,
  ) async {
    final Archive decoded;
    try {
      decoded = ZipDecoder().decodeBytes(await wheel.readAsBytes());
    } catch (error) {
      throw DfnInstallException(
        'corrupt_pack',
        'The wheel is not readable: $error',
      );
    }

    final native = _entry(decoded, 'deepfilternet_slim/_native/${asset.member}');
    final model = _entry(
      decoded,
      'deepfilternet_slim/_models/${asset.modelName}',
    );

    if (native == null) {
      throw DfnInstallException(
        'corrupt_pack',
        'The wheel has no ${asset.member} for this platform',
      );
    }

    if (model == null) {
      throw DfnInstallException(
        'corrupt_pack',
        'The wheel has no ${asset.modelName}',
      );
    }

    await _write(native, File(p.join(staging.path, asset.library)));
    await _write(model, File(p.join(staging.path, asset.modelName)));

    // The licenses the script copies next to the pack, flat as it does.
    for (final entry in decoded.files) {
      if (!entry.isFile) continue;

      final name = entry.name.replaceAll(r'\', '/');
      final isLicense =
          name.startsWith('deepfilternet_slim/_licenses/') ||
          (name.contains('.dist-info/licenses/') &&
              p.basename(name) == 'NOTICE');

      if (!isLicense) continue;

      await _write(entry, File(p.join(staging.path, p.basename(name))));
    }
  }

  static ArchiveFile? _entry(Archive archive, String name) {
    for (final entry in archive.files) {
      if (entry.isFile && entry.name == name) return entry;
    }

    return null;
  }

  static Future<void> _write(ArchiveFile entry, File destination) async {
    final bytes = entry.readBytes();
    if (bytes == null || bytes.isEmpty) {
      throw DfnInstallException(
        'corrupt_pack',
        'The wheel entry ${entry.name} is empty',
      );
    }

    await destination.writeAsBytes(bytes, flush: true);
  }

  /// Refuses a model that is not the pinned one before the crate loads it: the
  /// upstream loader panics on a file it cannot read, and a panic across
  /// `extern "C"` aborts the process.
  static Future<void> _checkModel(File model, DfnAsset asset) async {
    final bytes = await model.readAsBytes();

    if (bytes.length != asset.modelBytes ||
        sha256.convert(bytes).toString() != asset.modelSha256) {
      throw const DfnInstallException(
        'corrupt_pack',
        'The model does not match the pinned size and digest',
      );
    }
  }

  static Future<void> _writeProvenance(
    Directory staging,
    DfnAsset asset,
  ) async {
    final library = File(p.join(staging.path, asset.library));
    final provenance = <String, Object>{
      'component': 'DeepFilterNet (libdf + DFN3 model)',
      'source': 'pypi deepfilternet-slim 0.1.0 (${asset.wheel})',
      'library': asset.library,
      'library_bytes': library.lengthSync(),
      'model': asset.modelName,
      'model_sha256': asset.modelSha256,
      'license': 'MIT OR Apache-2.0',
    };

    await File(p.join(staging.path, 'provenance.json')).writeAsString(
      const JsonEncoder.withIndent('  ').convert(provenance),
      flush: true,
    );
  }

  /// Moves [staging] into place, keeping the previous pack until the new one is
  /// there and putting it back if the move fails.
  static Future<void> _swap(Directory staging, Directory target) async {
    final previous = Directory('${target.path}.previous');
    if (previous.existsSync()) previous.deleteSync(recursive: true);

    var moved = false;
    try {
      if (target.existsSync()) {
        await target.rename(previous.path);
        moved = true;
      }

      await staging.rename(target.path);
    } catch (error) {
      if (moved && !target.existsSync() && previous.existsSync()) {
        await previous.rename(target.path);
      }

      throw DfnInstallException(
        'cache_unavailable',
        'The pack could not be moved into place: $error',
      );
    }

    if (previous.existsSync()) previous.deleteSync(recursive: true);
  }

  /// Points the crate at [dataDirectory] again, so a probe that failed before
  /// this install is repeated and `heavy` becomes selectable without a restart.
  static Future<void> _arm(String dataDirectory) async {
    try {
      await NovyseAudio.useDataDirectory(dataDirectory);
      debugPrint(
        '[DfnInstaller] heavy available: '
        '${NovyseAudio.supports(NoiseNode.heavy)}',
      );
    } catch (error) {
      debugPrint('[DfnInstaller] could not re-probe the pack: $error');
    }
  }
}

/// Collects the SHA-256 of the streamed wheel without buffering it.
class _DigestSink implements Sink<Digest> {
  Digest? value;

  @override
  void add(Digest data) {
    value = data;
  }

  @override
  void close() {}
}
