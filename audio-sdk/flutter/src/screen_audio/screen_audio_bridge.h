#ifndef NOVYSE_SCREEN_AUDIO_BRIDGE_H_
#define NOVYSE_SCREEN_AUDIO_BRIDGE_H_

#include <stdint.h>

#include <cstddef>

namespace novyse_screen_audio {

// Hands one block to the track the WebRTC plugin created for |session|.
//
// The plugin and its C entry point are resolved at runtime (dlsym /
// GetProcAddress), like the noise filter does: no link-time dependency, no
// headers, no rebuild order. Called on the feeder thread.
bool PushToWebRTCTrack(uint32_t session,
                       const float* samples,
                       size_t frames,
                       int32_t sample_rate,
                       int32_t channels);

}  // namespace novyse_screen_audio

#endif  // NOVYSE_SCREEN_AUDIO_BRIDGE_H_
