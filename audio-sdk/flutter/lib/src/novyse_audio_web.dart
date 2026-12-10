import 'dart:async';
import 'dart:js_interop';
import 'dart:js_interop_unsafe';

import 'package:flutter/foundation.dart';
import 'package:web/web.dart' as web;

import '../novyse_audio.dart';

/// Name the worklet registers itself with (see `assets/novyse_audio_worklet.js`).
const String _processorName = 'novyse-audio-processor';
const String _workletAsset = 'novyse_audio_worklet.js';
const String _wasmAsset = 'novyse_audio.wasm';

final NovyseAudioPlatform platform = _WebPlatform();

void install() {
  if (_patched) return;
  final navigator = _globalThis.getProperty<JSObject?>('navigator'.toJS);
  final mediaDevices = navigator?.getProperty<JSObject?>('mediaDevices'.toJS);
  final original = mediaDevices?.getProperty<JSFunction?>('getUserMedia'.toJS);
  // No `mediaDevices`: an insecure origin, where capture cannot start anyway.
  if (mediaDevices == null || original == null) return;
  _patched = true;
  _mediaDevices = mediaDevices;
  _originalGetUserMedia = original;
  mediaDevices.setProperty('getUserMedia'.toJS, _patchedCapture);
}

class _WebPlatform implements NovyseAudioPlatform {
  @override
  bool get available => _supported;

  /// The module is built without DeepFilterNet (see `rust/build_web.sh`):
  /// `heavy` is not offered instead of degrading to `light` behind the user's
  /// back.
  @override
  bool supports(NoiseNode node) => _supported && node != NoiseNode.heavy;

  @override
  Future<bool> setNode(NoiseNode node) async {
    _mode = node.index;
    install();
    for (final chain in List<_CaptureChain>.of(_chains)) {
      chain.setMode(_mode);
    }
    return _supported;
  }

  /// The worklet keeps the same selection for every chain it builds, so a
  /// filter switched on before the call starts applies to the capture too.
  @override
  Future<bool> setFilters(AudioFilters filters) async {
    _filters = filters;
    install();
    for (final chain in List<_CaptureChain>.of(_chains)) {
      chain.setFilters(filters);
    }
    return _supported;
  }

  /// No pack in the browser: everything ships in the wasm module.
  @override
  Future<bool> useDataDirectory(String path) async => false;
}

/// Whether the browser can run the node at all: a worklet global scope and a
/// `WebAssembly` engine.
bool get _supported =>
    _globalThis.getProperty<JSAny?>('AudioWorklet'.toJS) != null &&
    _globalThis.getProperty<JSAny?>('WebAssembly'.toJS) != null;

int _mode = 0;
AudioFilters _filters = AudioFilters.none;
bool _patched = false;
JSObject? _mediaDevices;
JSFunction? _originalGetUserMedia;
JSObject? _compiled;
Future<JSObject>? _compiling;
final List<_CaptureChain> _chains = <_CaptureChain>[];

/// The function that replaces `getUserMedia`: same signature, same promise,
/// a stream carrying the processed microphone.
JSFunction get _patchedCapture => _patchedCaptureFunction ??= ((
  JSAny? constraints,
) => _guard(constraints)).toJS;
JSFunction? _patchedCaptureFunction;

JSPromise<web.MediaStream> _guard(JSAny? constraints) =>
    _capture(constraints).toJS;

Future<web.MediaStream> _capture(JSAny? constraints) async {
  final original = _originalGetUserMedia;
  final devices = _mediaDevices;
  if (original == null || devices == null) {
    throw StateError('getUserMedia is not available');
  }
  // The original promise, unchanged: a denied permission must surface as the
  // browser raised it, so the caller can still read `error.name`.
  final stream = await (original.callAsFunction(
    devices,
    constraints,
  ) as JSPromise<web.MediaStream>).toDart;
  try {
    return await _throughNode(stream);
  } catch (error) {
    // Web Audio unavailable, no worklet, rate not 48 kHz: the call keeps going
    // with the untouched microphone instead of failing.
    debugPrint('[NovyseAudio] web chain unavailable ($error), filter off');
    return stream;
  }
}

/// Routes the microphone of [source] through the worklet and returns a stream
/// with the processed track plus the original camera tracks.
Future<web.MediaStream> _throughNode(web.MediaStream source) async {
  final tracks = source.getAudioTracks();
  if (tracks.length == 0) return source;

  final context = web.AudioContext(web.AudioContextOptions(sampleRate: 48000));
  final module = await _loadModule();
  await context.audioWorklet.addModule(_assetUrl(_workletAsset)).toDart;

  final worklet = web.AudioWorkletNode(
    context,
    _processorName,
    web.AudioWorkletNodeOptions(
      processorOptions: <String, JSAny?>{'module': module}.jsify()! as JSObject,
    ),
  );
  final input = context.createMediaStreamSource(source);
  final destination = context.createMediaStreamDestination();
  input.connect(worklet);
  worklet.connect(destination);
  worklet.port.postMessage(
    <String, JSAny?>{'type': 'mode'.toJS, 'mode': _mode.toJS}.jsify(),
  );
  worklet.port.postMessage(_filtersMessage(_filters));
  // Capture starts on a gesture, so the context starts running; resuming is
  // still needed when it was created while the page was in the background.
  unawaited(context.resume().toDart.then<void>((_) {}, onError: (Object _) {}));

  final chain = _CaptureChain(
    context: context,
    input: input,
    worklet: worklet,
    destination: destination,
    source: source,
    track: tracks.toDart.first,
  );
  _chains.add(chain);
  return chain.stream();
}

/// One microphone chain: `source → worklet → destination`.
class _CaptureChain {
  _CaptureChain({
    required this.context,
    required this.input,
    required this.worklet,
    required this.destination,
    required this.source,
    required this.track,
  });

  final web.AudioContext context;
  final web.MediaStreamAudioSourceNode input;
  final web.AudioWorkletNode worklet;
  final web.MediaStreamAudioDestinationNode destination;
  final web.MediaStream source;

  /// The real microphone track, which keeps the browser's capture alive.
  final web.MediaStreamTrack track;

  web.MediaStream? _stream;

  void setMode(int mode) {
    try {
      worklet.port.postMessage(
        <String, JSAny?>{'type': 'mode'.toJS, 'mode': mode.toJS}.jsify(),
      );
    } catch (_) {
      // The node is gone: the app already fell back to "filter off".
    }
  }

  void setFilters(AudioFilters filters) {
    try {
      worklet.port.postMessage(_filtersMessage(filters));
    } catch (_) {
      // The node is gone: the filters stay off with it.
    }
  }

  /// The stream handed to the caller: processed audio plus the camera.
  web.MediaStream stream() {
    final cached = _stream;
    if (cached != null) return cached;
    final tracks = destination.stream.getAudioTracks().toDart;
    if (tracks.isEmpty) throw StateError('no destination track');
    final processed = tracks.first;

    // The destination track is a normal track except for the constrainable
    // interface, which describes the real microphone: forward it, and make
    // `stop()` release the browser's capture as well, so the microphone
    // indicator turns off when the call does.
    processed.setProperty(
      'applyConstraints'.toJS,
      ((JSAny? constraints) => _rawApplyConstraints.callAsFunction(
        track,
        constraints,
      )).toJS,
    );
    processed.setProperty(
      'getSettings'.toJS,
      (() => _rawGetSettings.callAsFunction(track)).toJS,
    );
    processed.setProperty(
      'getCapabilities'.toJS,
      (() => _rawGetCapabilities.callAsFunction(track)).toJS,
    );
    processed.setProperty('contentHint'.toJS, 'speech'.toJS);
    processed.setProperty(
      'stop'.toJS,
      (() {
        _rawTrackStop.callAsFunction(track);
        _rawTrackStop.callAsFunction(processed);
        close();
      }).toJS,
    );
    track.addEventListener('ended', ((web.Event _) => close()).toJS);

    final stream = <JSAny?>[processed, ...source.getVideoTracks().toDart];
    return _stream = web.MediaStream(stream.toJS);
  }

  /// Tears the chain down once the track is gone.
  void close() {
    if (!_chains.remove(this)) return;
    try {
      input.disconnect();
      worklet.disconnect();
    } catch (_) {}
    unawaited(
      context.close().toDart.then<void>((_) {}, onError: (Object _) {}),
    );
  }
}

/// One `filters` message: the worklet writes it into the crate's struct.
JSAny? _filtersMessage(AudioFilters filters) => <String, Object?>{
  'type': 'filters',
  'filters': <String, Object?>{
    'highPassHz': filters.highPassHz,
    'highPassQ': filters.highPassQ,
    'gateThresholdDb': filters.gateThresholdDb,
    'gateRangeDb': filters.gateRangeDb,
    'gateAttackMs': filters.gateAttackMs,
    'gateHoldMs': filters.gateHoldMs,
    'gateReleaseMs': filters.gateReleaseMs,
    'expanderThresholdDb': filters.expanderThresholdDb,
    'expanderRatio': filters.expanderRatio,
    'expanderRangeDb': filters.expanderRangeDb,
    'expanderAttackMs': filters.expanderAttackMs,
    'expanderHoldMs': filters.expanderHoldMs,
    'expanderReleaseMs': filters.expanderReleaseMs,
    'keystrokeDepthDb': filters.keystrokeDepthDb,
    'keystrokeHoldMs': filters.keystrokeHoldMs,
    'keystrokeSensitivity': filters.keystrokeSensitivity,
    'gainTargetDb': filters.gainTargetDb,
    'gainMaxDb': filters.gainMaxDb,
    'noiseGate': filters.noiseGate,
    'expander': filters.expander,
    'keystrokeAttenuation': filters.keystrokeAttenuation,
    'gain': filters.gain,
  },
}.jsify();

/// Compiles the module once, on the main thread: a worklet global scope has no
/// `fetch`, so the module is handed over in `processorOptions`.
Future<JSObject> _loadModule() {
  final module = _compiled;
  if (module != null) return Future<JSObject>.value(module);
  return _compiling ??= _compileModule();
}

Future<JSObject> _compileModule() async {
  try {
    final response = await _fetch(_assetUrl(_wasmAsset).toJS).toDart;
    final bytes = await response.arrayBuffer().toDart;
    final module = await _compile(bytes).toDart;
    _compiled = module;
    return module;
  } catch (_) {
    _compiling = null;
    rethrow;
  }
}

/// Served URL of an asset bundled with this package.
///
/// Assets of a package are published under `assets/packages/<name>/`, relative
/// to the app's base href, so a host under a sub-path keeps working.
String _assetUrl(String asset) =>
    Uri.parse(web.document.baseURI)
        .resolve('assets/packages/novyse_audio/assets/$asset')
        .toString();

@JS('globalThis')
external JSObject get _globalThis;

@JS('fetch')
external JSPromise<web.Response> _fetch(JSAny input);

@JS('WebAssembly.compile')
external JSPromise<JSObject> _compile(JSAny bytes);

// The track's prototype methods, used on behalf of the destination track: the
// wrapper shadows them on the instance, so it cannot call its own.
@JS('MediaStreamTrack.prototype.stop')
external JSFunction get _rawTrackStop;

@JS('MediaStreamTrack.prototype.applyConstraints')
external JSFunction get _rawApplyConstraints;

@JS('MediaStreamTrack.prototype.getSettings')
external JSFunction get _rawGetSettings;

@JS('MediaStreamTrack.prototype.getCapabilities')
external JSFunction get _rawGetCapabilities;
