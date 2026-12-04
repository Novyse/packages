#include "screen_audio_capture.h"

#if defined(__linux__)

#include <iostream>
#include <memory>

#include "screen_audio_pipewire.h"
#include "screen_audio_pulse.h"

namespace novyse_screen_audio {

namespace {

// PipeWire first: the only Linux stack that can leave this process out and
// isolate one application. The PulseAudio monitor is the whole-mix fallback.
class LinuxScreenAudioBackend : public ScreenAudioBackend {
 public:
  ~LinuxScreenAudioBackend() override { Stop(); }

  bool Start(const ScreenAudioTarget& target, ScreenAudioSink* sink) override {
    if (PipeWireScreenAudioAvailable()) {
      pipewire_ = CreatePipeWireScreenAudioBackend();
      if (pipewire_ && pipewire_->Start(target, sink)) {
        std::cerr << "[ScreenAudio] backend: pipewire\n";
        return true;
      }
      if (pipewire_) {
        pipewire_->Stop();
        pipewire_.reset();
      }
      // An explicit application or window is not something the monitor can
      // honour: better no audio than the wrong audio.
      if (target.kind != ScreenAudioTargetKind::kDesktop) return false;
    }

    if (PulseScreenAudioAvailable()) {
      pulse_ = CreatePulseScreenAudioBackend();
      if (pulse_ && pulse_->Start(target, sink)) {
        std::cerr << "[ScreenAudio] backend: pulse (monitor, includes us)\n";
        return true;
      }
      if (pulse_) {
        pulse_->Stop();
        pulse_.reset();
      }
    }
    return false;
  }

  void Stop() override {
    if (pipewire_) {
      pipewire_->Stop();
      pipewire_.reset();
    }
    if (pulse_) {
      pulse_->Stop();
      pulse_.reset();
    }
  }

 private:
  std::unique_ptr<ScreenAudioBackend> pipewire_;
  std::unique_ptr<ScreenAudioBackend> pulse_;
};

}  // namespace

std::unique_ptr<ScreenAudioBackend> CreateScreenAudioBackend() {
  return std::unique_ptr<ScreenAudioBackend>(new LinuxScreenAudioBackend());
}

ScreenAudioCapabilities ScreenAudioCapabilitiesForPlatform() {
  ScreenAudioCapabilities caps;
  if (PipeWireScreenAudioAvailable()) {
    caps.desktop = true;
    caps.per_app = true;
    caps.excludes_self = true;
    return caps;
  }
  if (PulseScreenAudioAvailable()) {
    caps.desktop = true;
    caps.per_app = false;
    caps.excludes_self = false;
    caps.note =
        "PipeWire is not running: system audio includes this application and "
        "cannot be limited to one app";
    return caps;
  }
  caps.note = "no audio server reachable";
  return caps;
}

std::vector<ScreenAudioApp> ScreenAudioAppsForPlatform() {
  if (!PipeWireScreenAudioAvailable()) return {};
  return PipeWireScreenAudioApps();
}

}  // namespace novyse_screen_audio

#endif  // __linux__
