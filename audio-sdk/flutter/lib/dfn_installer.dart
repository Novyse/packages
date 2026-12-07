/// Installs, measures and removes the DeepFilterNet pack `NoiseNode.heavy`
/// runs, so a client does not have to reimplement the pinned download.
///
/// Native platforms get the real installer; the web and mobile builds get a
/// stub that reports the platform as unsupported, because `heavy` is desktop
/// only.
library;

export 'src/dfn_installer_stub.dart'
    if (dart.library.io) 'src/dfn_installer_io.dart';
