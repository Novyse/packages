# audio-sdk

Client-side noise reduction for the captured microphone, used by the
Novyse client. It runs between WebRTC's capture and Opus: nothing leaves the
device, no server takes part.

## How the node reaches WebRTC

| Platform | Hook | Rows changed in flutter_webrtc |
| --- | --- | --- |
| Linux, Windows | generic capture hook of the fork, called by the bundle glue | fork only (generic, no DSP) |
| Android | `getAudioProcessingController().capturePostProcessing` | none |
| iOS, macOS | `AudioManager.capturePostProcessingAdapter` | none |
| Web | `getUserMedia` wrapped, `AudioWorklet` before the track is published | none |

The app only selects the node (`NoiseNode.off/light/strong/heavy`); the samples
never cross the Dart boundary on any platform.

`heavy` (DeepFilterNet3) is not in the binaries: the client loads the pack the
user installs with `scripts/install-dfn.sh` (see `docs/deepfilternet.md`) and
offers the node only when the probe succeeds. The pack lives in
`<app support>/audio/dfn`, the directory the app passes at startup with
`NovyseAudio.useDataDirectory`; uninstalling the app removes it with the rest.

## Optional: DeepFilterNet (`heavy`) on desktop

`heavy` is not in the app bundle, so desktop installs it on demand.

See [docs/deepfilternet.md](docs/deepfilternet.md) for how to install it.
