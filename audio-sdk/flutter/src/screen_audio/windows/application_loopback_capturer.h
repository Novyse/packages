#ifndef APPLICATION_LOOPBACK_CAPTURER_H_
#define APPLICATION_LOOPBACK_CAPTURER_H_

#ifdef _WIN32

#include <atomic>
#include <mutex>
#include <thread>
#include <vector>

#include <audioclient.h>
#include <windows.h>

#include "screen_audio_capture.h"

namespace novyse_screen_audio {

// Windows WASAPI screen-share audio, through ApplicationLoopbackAudio (build
// 19041+). Desktop target: EXCLUDE this process tree. Application or window
// target: INCLUDE it (Windows has no per-window audio, so a window is its app).
class ApplicationLoopbackCapturer : public ScreenAudioBackend {
 public:
  ApplicationLoopbackCapturer();
  ~ApplicationLoopbackCapturer() override;

  bool Start(const ScreenAudioTarget& target, ScreenAudioSink* sink) override;
  void Stop() override;

 private:
  // Maps a target to target_pid_ (0 = everything but this process).
  bool ResolveTarget(const ScreenAudioTarget& target);

  // An IAudioClient ready for Start(), or nullptr; fills mix_format_.
  IAudioClient* TryInitApplicationLoopback();

  void CaptureThread();
  void FeederThread();

  ScreenAudioSink* sink_ = nullptr;
  std::atomic<bool> running_{false};
  std::thread capture_thread_;
  std::thread feeder_thread_;

  IAudioClient* audio_client_ = nullptr;
  IAudioCaptureClient* capture_client_ = nullptr;
  WAVEFORMATEX* mix_format_ = nullptr;

  // Event signalled by WASAPI when a buffer period has elapsed.
  HANDLE buffer_ready_event_ = nullptr;

  // Decouples the WASAPI capture thread from the feeder: one writes, one reads.
  std::mutex ring_mutex_;
  std::vector<int16_t> ring_buf_;   // capacity: ring_capacity_frames_ * cached_out_channels_
  size_t ring_capacity_frames_ = 0;
  size_t ring_write_frame_     = 0;
  size_t ring_read_frame_      = 0;
  size_t ring_frames_avail_    = 0;

  // Audio format cached from mix_format_ for use by FeederThread.
  int    cached_sample_rate_   = 0;
  size_t cached_out_channels_  = 0;

  // 0 = capture all system audio (EXCLUDE self).
  // Non-zero = capture only that process (INCLUDE mode).
  DWORD  target_pid_           = 0;

  typedef int16_t (*SampleExtractor)(const BYTE*);

  static int16_t ExtractFloat32(const BYTE* ptr) {
    float v = *reinterpret_cast<const float*>(ptr);
    if (v >  1.0f) v =  1.0f;
    if (v < -1.0f) v = -1.0f;
    return static_cast<int16_t>(v * 32767.0f);
  }

  static int16_t ExtractInt32(const BYTE* ptr) {
    return static_cast<int16_t>((*reinterpret_cast<const INT32*>(ptr)) >> 16);
  }

  static int16_t ExtractInt24(const BYTE* ptr) {
    INT32 s = static_cast<INT32>(ptr[0] | (ptr[1] << 8) | (ptr[2] << 16));
    if (s & 0x00800000) s |= static_cast<INT32>(0xFF000000);
    return static_cast<int16_t>(s >> 8);
  }

  static int16_t ExtractInt16(const BYTE* ptr) {
    return *reinterpret_cast<const int16_t*>(ptr);
  }
};

}  // namespace novyse_screen_audio

#endif  // _WIN32
#endif  // APPLICATION_LOOPBACK_CAPTURER_H_
