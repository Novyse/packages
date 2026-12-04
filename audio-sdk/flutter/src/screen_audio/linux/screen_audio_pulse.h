#ifndef SCREEN_AUDIO_PULSE_H_
#define SCREEN_AUDIO_PULSE_H_

#if defined(__linux__)

#include <memory>

#include "screen_audio_capture.h"

namespace novyse_screen_audio {

struct PulseScreenAudioProbe;

// True when the build carries libpulse and a server answers.
bool PulseScreenAudioAvailable();

// Fallback without PipeWire: the default sink's monitor, which is the whole
// desktop *including this application* (excludes_self == false). No per-app
// isolation exists on that API, so an application target is refused.
std::unique_ptr<ScreenAudioBackend> CreatePulseScreenAudioBackend();

}  // namespace novyse_screen_audio

#endif  // __linux__
#endif  // SCREEN_AUDIO_PULSE_H_
