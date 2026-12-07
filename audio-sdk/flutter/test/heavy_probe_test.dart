import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:novyse_audio/novyse_audio.dart';

/// End-to-end check of the probe: the crate library must be on the loader path,
/// and the DeepFilterNet pack installed inside the app data directory.
///
///   cargo build --release --manifest-path ../rust/Cargo.toml
///   LD_LIBRARY_PATH=../rust/target/release \
///     NOVYSE_DFN_TEST_DIR="$HOME/.local/share/com.novyse.dev.novyse" \
///     flutter test test/heavy_probe_test.dart
///
/// It is skipped by default: CI runs the crate tests, which load the same pack
/// without a Flutter test host.
void main() {
  final dataDir = Platform.environment['NOVYSE_DFN_TEST_DIR'];

  test(
    'heavy is offered and applied when the installed pack loads',
    () async {
      expect(NovyseAudio.available, isTrue);
      // What the app does in main(): the pack is looked up in <dir>/audio/dfn.
      expect(await NovyseAudio.useDataDirectory(dataDir!), isTrue);
      expect(NovyseAudio.supports(NoiseNode.light), isTrue);
      expect(NovyseAudio.supports(NoiseNode.heavy), isTrue);
      // No capture context attached: the mode is stored and applied on the
      // next `nf_global_attach`, which is still an accepted selection.
      expect(await NovyseAudio.setNode(NoiseNode.heavy), isTrue);
      expect(await NovyseAudio.setNode(NoiseNode.light), isTrue);
    },
    skip: dataDir == null
        ? 'set NOVYSE_DFN_TEST_DIR=<app data dir> with the crate on LD_LIBRARY_PATH'
        : false,
  );
}
