#ifndef NOVYSE_SCREEN_AUDIO_CAPTURE_H_
#define NOVYSE_SCREEN_AUDIO_CAPTURE_H_

#include <atomic>
#include <map>
#include <memory>
#include <mutex>
#include <string>
#include <thread>
#include <vector>

// Screen-share audio capture, kept out of the WebRTC plugin: the plugin builds
// the track, the platform capture lives here.
//
// One contract for every platform: the backend pushes interleaved float32 at
// 48 kHz stereo, and a feeder thread hands exactly 10 ms blocks to the track,
// silence on underrun. No sample ever crosses the Dart boundary.

namespace novyse_screen_audio {

enum class ScreenAudioTargetKind { kDesktop, kApplication, kWindow };

struct ScreenAudioTarget {
  // kDesktop     everything the system plays, minus this process
  // kApplication one application (id from ScreenAudioAppsForPlatform)
  // kWindow      the application owning a video source id
  ScreenAudioTargetKind kind = ScreenAudioTargetKind::kDesktop;
  std::string id;
};

struct ScreenAudioApp {
  std::string id;
  std::string name;
};

struct ScreenAudioCapabilities {
  bool desktop = false;
  bool per_app = false;
  // Whether "desktop" really leaves this process out. False when the platform
  // can only capture the system mix (PulseAudio monitors): the UI says so.
  bool excludes_self = false;
  // Human readable reason when something is missing; empty when all is well.
  std::string note;
};

constexpr int kScreenAudioSampleRate = 48000;
constexpr size_t kScreenAudioChannels = 2;
constexpr size_t kScreenAudioFramesPer10ms = kScreenAudioSampleRate / 100;

// Implemented by the session below; called from backend threads.
class ScreenAudioSink {
 public:
  virtual ~ScreenAudioSink() = default;

  // Interleaved float32 at kScreenAudioSampleRate, kScreenAudioChannels
  // channels. Must not block: the caller may be a realtime thread. Frames
  // beyond the ring capacity are dropped, oldest first.
  virtual void PushInterleaved(const float* samples, size_t frames) = 0;
};

// One per platform. Start() is called on the platform thread; Stop() must be
// safe to call on a session that never started.
class ScreenAudioBackend {
 public:
  virtual ~ScreenAudioBackend() = default;

  virtual bool Start(const ScreenAudioTarget& target, ScreenAudioSink* sink) = 0;
  virtual void Stop() = 0;
};

// Factory: linux/ and windows/. Returns nullptr where capture is missing.
std::unique_ptr<ScreenAudioBackend> CreateScreenAudioBackend();

// Platforms without screen audio still define these: capabilities all false
// with a note, no apps.
ScreenAudioCapabilities ScreenAudioCapabilitiesForPlatform();
std::vector<ScreenAudioApp> ScreenAudioAppsForPlatform();

// Owns every live capture, keyed by the session id of the WebRTC track the
// samples are pushed into.
class ScreenAudioManager {
 public:
  // Out of line: Session is only known to the implementation.
  ScreenAudioManager();
  ~ScreenAudioManager();

  ScreenAudioManager(const ScreenAudioManager&) = delete;
  ScreenAudioManager& operator=(const ScreenAudioManager&) = delete;

  // Starts capturing for |session_id|. Returns false and fills |error| when
  // the platform cannot capture the target.
  bool Start(uint32_t session_id,
             const ScreenAudioTarget& target,
             std::string* error);

  bool Stop(uint32_t session_id);

  void StopAll();

 private:
  struct Session;

  std::mutex mutex_;
  std::map<uint32_t, std::unique_ptr<Session>> sessions_;
};

}  // namespace novyse_screen_audio

#endif  // NOVYSE_SCREEN_AUDIO_CAPTURE_H_
