#ifndef SCREEN_AUDIO_PIPEWIRE_H_
#define SCREEN_AUDIO_PIPEWIRE_H_

#if defined(__linux__)

#include <memory>
#include <vector>

#include "screen_audio_capture.h"

namespace novyse_screen_audio {

// Whether the build carries PipeWire and a connection can be opened. Result is
// cached: the answer cannot change while the process runs.
bool PipeWireScreenAudioAvailable();

// Applications currently producing audio, ours excluded. Empty when PipeWire
// is not available.
std::vector<ScreenAudioApp> PipeWireScreenAudioApps();

// One node per application, mixed in this process. "Desktop" is every
// application but this one; "window" resolves the owner through _NET_WM_PID
// on X11.
std::unique_ptr<ScreenAudioBackend> CreatePipeWireScreenAudioBackend();

}  // namespace novyse_screen_audio

#endif  // __linux__
#endif  // SCREEN_AUDIO_PIPEWIRE_H_
