import '../novyse_audio.dart';

/// Fallback for targets without a node: the filter stays off.
final NovyseAudioPlatform platform = _StubPlatform();

class _StubPlatform implements NovyseAudioPlatform {
  @override
  bool get available => false;

  @override
  bool supports(NoiseNode node) => false;

  @override
  Future<bool> setNode(NoiseNode node) async => false;

  /// No node on this target: nothing to filter with.
  @override
  Future<bool> setFilters(AudioFilters filters) async => false;

  /// No pack on this target: nothing to point at.
  @override
  Future<bool> useDataDirectory(String path) async => false;
}
