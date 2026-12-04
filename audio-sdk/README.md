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
