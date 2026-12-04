/// What the screen share wants to capture.
enum ScreenShareAudioTargetKind {
  /// Everything the system plays, minus this process.
  desktop,

  /// One application, by the id the platform listed.
  app,

  /// The application owning a window, by the video source id.
  window,
}

/// What a screen-share audio session captures.
class ScreenShareAudioTarget {
  /// Everything but us.
  const ScreenShareAudioTarget.desktop()
      : kind = ScreenShareAudioTargetKind.desktop,
        id = '';

  /// Only this application.
  const ScreenShareAudioTarget.app(String appId)
      : kind = ScreenShareAudioTargetKind.app,
        id = appId;

  /// The application that owns this video source id.
  const ScreenShareAudioTarget.window(String sourceId)
      : kind = ScreenShareAudioTargetKind.window,
        id = sourceId;

  final ScreenShareAudioTargetKind kind;
  final String id;

  @override
  bool operator ==(Object other) =>
      other is ScreenShareAudioTarget && other.kind == kind && other.id == id;

  @override
  int get hashCode => Object.hash(kind, id);

  @override
  String toString() => 'ScreenShareAudioTarget(${kind.name}, "$id")';
}

/// What this platform can do. Asked once when the share menu opens.
class ScreenShareAudioCapabilities {
  const ScreenShareAudioCapabilities({
    this.desktop = false,
    this.perApp = false,
    this.excludesSelf = false,
    this.note = '',
  });

  /// Whole-desktop capture is available.
  final bool desktop;

  /// One application at a time can be captured.
  final bool perApp;

  /// Whether [desktop] leaves this process out. False when the platform can
  /// only capture the system mix: the UI has to say so.
  final bool excludesSelf;

  /// Why something is missing, empty when all is well.
  final String note;

  bool get available => desktop || perApp;
}

/// An application that is playing audio right now.
class ScreenShareAudioApp {
  const ScreenShareAudioApp({required this.id, required this.name});

  final String id;
  final String name;

  @override
  String toString() => 'ScreenShareAudioApp($id, $name)';
}
