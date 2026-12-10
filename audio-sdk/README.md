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

The app only selects the node (`NoiseNode.off/light/strong/heavy`) and the post
filters (`AudioFilters`); the samples never cross the Dart boundary on any
platform.

`heavy` (DeepFilterNet3) is not in the binaries: the client loads the pack the
user installs with `scripts/install-dfn.sh` (see `docs/deepfilternet.md`) and
offers the node only when the probe succeeds. The pack lives in
`<app support>/audio/dfn`, the directory the app passes at startup with
`NovyseAudio.useDataDirectory`; uninstalling the app removes it with the rest.

## Post filters

On top of the node, five independent stages can be switched on and tuned from
the settings (`NovyseAudio.setFilters` → `nf_set_filters_global`):

| Stage | File | What it does | Knobs |
| --- | --- | --- | --- |
| High-pass | `rust/src/high_pass.rs` | Two cascaded sections against rumble and handling noise | cutoff 0–4000 Hz (0 = off), Q 0.3–3.0 |
| Noise gate | `rust/src/gate.rs` | Silences whatever stays under the threshold | threshold −90..0 dBFS, range 6–90 dB, attack 0.1–50 ms, hold 0–300 ms, release 5–1000 ms |
| Expander | `rust/src/expander.rs` | Pushes quiet levels further down | threshold −90..0 dBFS, ratio 1–8, range 0–90 dB, attack 0.1–200 ms, hold 0–500 ms, release 5–2000 ms |
| Keystroke | `rust/src/keystroke.rs` | Ducks high-frequency transients (keyboard clicks) | depth 0–36 dB, hold 0–300 ms, sensitivity 0–1 (higher catches more) |
| Gain | `rust/src/gain.rs` | Keeps speech at the target level, no pumping | target −40..−6 dBFS, max boost 0–24 dB, on/off |

The chain is composed in `rust/src/filters.rs` and always runs in the same
order: denoise → high-pass → gate → expander → keystroke → loudness → limiter.
The gate and the expander sit *before* the loudness stage on purpose: they have
to compare against the level the microphone delivered, not the normalised one.
The stages run whichever node is selected, including `off`.

## Optional: DeepFilterNet (`heavy`) on desktop

`heavy` is not in the app bundle, so desktop installs it on demand.

See [docs/deepfilternet.md](docs/deepfilternet.md) for how to install it.
