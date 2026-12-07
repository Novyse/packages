import 'dart:convert';
import 'dart:io';
import 'dart:typed_data';

import 'package:archive/archive.dart';
import 'package:crypto/crypto.dart';
import 'package:dio/dio.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:novyse_audio/dfn_installer.dart';
import 'package:path/path.dart' as p;

/// Serves a wheel from memory, so the tests never touch the network.
class _WheelAdapter implements HttpClientAdapter {
  _WheelAdapter(this.bytes);

  final List<int> bytes;

  @override
  Future<ResponseBody> fetch(
    RequestOptions options,
    Stream<Uint8List>? requestStream,
    Future<void>? cancelFuture,
  ) async => ResponseBody.fromBytes(
    bytes,
    200,
    headers: {
      Headers.contentLengthHeader: [bytes.length.toString()],
    },
  );

  @override
  void close({bool force = false}) {}
}

void main() {
  late Directory data;
  late List<int> model;
  late Uint8List wheel;

  setUp(() {
    data = Directory.systemTemp.createTempSync('novyse-dfn-test-');
    model = List<int>.generate(128, (index) => index);

    wheel = ZipEncoder().encodeBytes(
      Archive()
        ..addFile(
          ArchiveFile.bytes('deepfilternet_slim/_native/libdeepfilter.so', [
            0x7f,
            0x45,
            0x4c,
            0x46,
          ]),
        )
        ..addFile(
          ArchiveFile.bytes('deepfilternet_slim/_native/unrelated.so', [1, 2]),
        )
        ..addFile(
          ArchiveFile.bytes('deepfilternet_slim/_models/Model.tar.gz', model),
        )
        ..addFile(
          ArchiveFile.bytes(
            'deepfilternet_slim/_licenses/LICENSE-APACHE',
            utf8.encode('apache'),
          ),
        )
        ..addFile(
          ArchiveFile.bytes(
            'deepfilternet_slim-0.1.0.dist-info/licenses/NOTICE',
            utf8.encode('notice'),
          ),
        ),
    );
  });

  tearDown(() {
    if (data.existsSync()) data.deleteSync(recursive: true);
  });

  DfnAsset asset({String? wheelSha256}) => DfnAsset(
    wheel: 'fake.whl',
    wheelPath: 'aa/bb/cc',
    wheelSha256: wheelSha256 ?? sha256.convert(wheel).toString(),
    member: 'libdeepfilter.so',
    library: 'libdf.so',
    modelName: 'Model.tar.gz',
    modelSha256: sha256.convert(model).toString(),
    modelBytes: model.length,
  );

  Dio dio() {
    final client = Dio()..httpClientAdapter = _WheelAdapter(wheel);

    return client;
  }

  test('unpacks the pack, the model and the licenses into audio/dfn', () async {
    final target = await DfnInstaller.install(
      asset: asset(),
      dataDirectory: data.path,
      dio: dio(),
    );

    expect(target, p.join(data.path, 'audio', 'dfn'));
    expect(File(p.join(target, 'libdf.so')).readAsBytesSync(), [
      0x7f,
      0x45,
      0x4c,
      0x46,
    ]);
    expect(File(p.join(target, 'Model.tar.gz')).readAsBytesSync(), model);
    expect(File(p.join(target, 'LICENSE-APACHE')).existsSync(), isTrue);
    expect(File(p.join(target, 'NOTICE')).existsSync(), isTrue);
    expect(File(p.join(target, 'unrelated.so')).existsSync(), isFalse);

    final provenance = File(p.join(target, 'provenance.json'));
    expect(provenance.existsSync(), isTrue);
    expect(provenance.readAsStringSync(), contains('deepfilternet-slim'));

    // No staging or previous pack left behind.
    expect(Directory('${target}.staging').existsSync(), isFalse);
    expect(Directory('${target}.previous').existsSync(), isFalse);
  });

  test('refuses a wheel whose digest is not the pinned one', () async {
    await expectLater(
      DfnInstaller.install(
        asset: asset(wheelSha256: '00'),
        dataDirectory: data.path,
        dio: dio(),
      ),
      throwsA(
        isA<DfnInstallException>().having(
          (error) => error.code,
          'code',
          'corrupt_pack',
        ),
      ),
    );

    expect(
      Directory(p.join(data.path, 'audio', 'dfn')).existsSync(),
      isFalse,
      reason: 'a refused pack must not reach the data directory',
    );
  });

  test('replaces a folder left behind by an interrupted install', () async {
    final broken = Directory(p.join(data.path, 'audio', 'dfn'))
      ..createSync(recursive: true);
    File(p.join(broken.path, 'libdf.so')).writeAsBytesSync(const []);
    File(p.join(broken.path, 'Model.tar.gz')).writeAsBytesSync(const []);

    final target = await DfnInstaller.install(
      asset: asset(),
      dataDirectory: data.path,
      dio: dio(),
    );

    expect(File(p.join(target, 'libdf.so')).lengthSync(), 4);
    expect(
      File(p.join(target, 'Model.tar.gz')).lengthSync(),
      model.length,
    );
  });

  test('force replaces a pack that is already there', () async {
    final target = await DfnInstaller.install(
      asset: asset(),
      dataDirectory: data.path,
      dio: dio(),
    );
    File(p.join(target, 'libdf.so')).writeAsBytesSync([9]);

    await DfnInstaller.install(
      asset: asset(),
      dataDirectory: data.path,
      dio: dio(),
      force: true,
    );

    expect(File(p.join(target, 'libdf.so')).lengthSync(), 4);
  });

  test('reports the size of the pack and removes it', () async {
    final target = await DfnInstaller.install(
      asset: asset(),
      dataDirectory: data.path,
      dio: dio(),
    );

    expect(
      await DfnInstaller.installedBytes(dataDirectory: data.path),
      greaterThan(0),
    );

    await DfnInstaller.remove(dataDirectory: data.path);

    expect(Directory(target).existsSync(), isFalse);
    expect(await DfnInstaller.installedBytes(dataDirectory: data.path), 0);
  });

  test('keeps a pack that is already installed', () async {
    final target = await DfnInstaller.install(
      asset: asset(),
      dataDirectory: data.path,
      dio: dio(),
    );

    final library = File(p.join(target, 'libdf.so'));
    library.writeAsBytesSync([0x00, 0x01]);

    await DfnInstaller.install(
      asset: asset(),
      dataDirectory: data.path,
      dio: dio(),
    );

    expect(library.readAsBytesSync(), [0x00, 0x01]);
  });
}
