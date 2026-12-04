#include "screen_audio_pulse.h"

#if defined(__linux__)

#if defined(HAVE_LIBPULSE)

#include <pulse/error.h>
#include <pulse/introspect.h>
#include <pulse/mainloop.h>
#include <pulse/simple.h>

#include <chrono>
#include <cstdint>
#include <iostream>
#include <string>
#include <thread>
#include <vector>

namespace novyse_screen_audio {

namespace {

constexpr size_t kFrames = kScreenAudioFramesPer10ms;
constexpr size_t kChannels = kScreenAudioChannels;
constexpr size_t kFrameBytes = kFrames * kChannels * sizeof(float);

// The simple API cannot ask which sink is default, so a short-lived context
// resolves it.
struct MonitorProbe {
  pa_mainloop* mainloop = nullptr;
  pa_context* context = nullptr;
  std::string default_sink;
  std::string monitor_source;
  int pending = 0;
  bool failed = false;
};

void SinkInfoCallback(pa_context* /*c*/, const pa_sink_info* info, int eol,
                      void* userdata) {
  auto* probe = static_cast<MonitorProbe*>(userdata);
  if (eol < 0) {
    probe->failed = true;
    probe->pending = 0;
    return;
  }
  if (eol > 0) {
    if (probe->pending > 0) --probe->pending;
    return;
  }
  if (info != nullptr && info->monitor_source_name != nullptr) {
    probe->monitor_source = info->monitor_source_name;
  }
}

void ServerInfoCallback(pa_context* c, const pa_server_info* info,
                        void* userdata) {
  auto* probe = static_cast<MonitorProbe*>(userdata);
  if (info == nullptr || info->default_sink_name == nullptr) {
    probe->failed = true;
    if (probe->pending > 0) --probe->pending;
    return;
  }
  probe->default_sink = info->default_sink_name;
  pa_operation* op = pa_context_get_sink_info_by_name(
      c, info->default_sink_name, SinkInfoCallback, probe);
  if (op != nullptr) {
    ++probe->pending;
    pa_operation_unref(op);
  }
  if (probe->pending > 0) --probe->pending;
}

// Resolves "<sink>.monitor". Bounded in time: a wedged daemon must degrade to
// "no audio" instead of blocking the caller.
std::string ResolveMonitorSource() {
  MonitorProbe probe;
  probe.mainloop = pa_mainloop_new();
  if (probe.mainloop == nullptr) return std::string();

  probe.context = pa_context_new(pa_mainloop_get_api(probe.mainloop),
                                 "novyse_screen_audio_probe");
  if (probe.context == nullptr) {
    pa_mainloop_free(probe.mainloop);
    return std::string();
  }
  if (pa_context_connect(probe.context, nullptr, PA_CONTEXT_NOFLAGS, nullptr) <
      0) {
    pa_context_unref(probe.context);
    pa_mainloop_free(probe.mainloop);
    return std::string();
  }

  const auto deadline =
      std::chrono::steady_clock::now() + std::chrono::seconds(3);
  auto expired = [&deadline] {
    return std::chrono::steady_clock::now() >= deadline;
  };

  bool connected = false;
  while (!connected && !probe.failed) {
    if (expired()) {
      probe.failed = true;
      break;
    }
    if (pa_mainloop_iterate(probe.mainloop, 0, nullptr) < 0) {
      probe.failed = true;
      break;
    }
    const pa_context_state_t state = pa_context_get_state(probe.context);
    if (state == PA_CONTEXT_READY) {
      connected = true;
    } else if (state == PA_CONTEXT_FAILED ||
               state == PA_CONTEXT_TERMINATED) {
      probe.failed = true;
    } else {
      std::this_thread::sleep_for(std::chrono::milliseconds(5));
    }
  }

  if (connected && !probe.failed) {
    probe.pending = 1;
    pa_operation* op =
        pa_context_get_server_info(probe.context, ServerInfoCallback, &probe);
    if (op == nullptr) {
      probe.failed = true;
    } else {
      pa_operation_unref(op);
      while (probe.pending > 0 && !probe.failed) {
        if (expired()) {
          probe.failed = true;
          break;
        }
        if (pa_mainloop_iterate(probe.mainloop, 0, nullptr) < 0) {
          probe.failed = true;
          break;
        }
        if (probe.pending > 0) {
          std::this_thread::sleep_for(std::chrono::milliseconds(5));
        }
      }
    }
  }

  pa_context_disconnect(probe.context);
  pa_context_unref(probe.context);
  pa_mainloop_free(probe.mainloop);

  if (probe.failed) return std::string();
  if (!probe.monitor_source.empty()) return probe.monitor_source;
  if (!probe.default_sink.empty()) return probe.default_sink + ".monitor";
  return std::string();
}

}  // namespace

class PulseScreenAudioBackend : public ScreenAudioBackend {
 public:
  ~PulseScreenAudioBackend() override { Stop(); }

  bool Start(const ScreenAudioTarget& target, ScreenAudioSink* sink) override {
    if (running_.load()) return true;
    if (sink == nullptr) return false;
    // The monitor is the whole desktop: there is no way to pick one app.
    if (target.kind != ScreenAudioTargetKind::kDesktop) {
      std::cerr << "[ScreenAudio] pulse fallback has no per-app capture\n";
      return false;
    }

    monitor_source_ = ResolveMonitorSource();
    if (monitor_source_.empty()) {
      std::cerr << "[ScreenAudio] no default sink monitor, capture unavailable\n";
      return false;
    }

    const pa_sample_spec spec = {
        /*format=*/PA_SAMPLE_FLOAT32LE,
        /*rate=*/kScreenAudioSampleRate,
        /*channels=*/static_cast<uint8_t>(kChannels),
    };
    pa_buffer_attr attributes;
    attributes.maxlength = static_cast<uint32_t>(-1);
    attributes.tlength = static_cast<uint32_t>(-1);
    attributes.prebuf = static_cast<uint32_t>(-1);
    attributes.minreq = static_cast<uint32_t>(-1);
    attributes.fragsize = static_cast<uint32_t>(kFrameBytes);

    int error = 0;
    simple_ = pa_simple_new(
        /*server=*/nullptr, /*name=*/"novyse", /*dir=*/PA_STREAM_RECORD,
        /*dev=*/monitor_source_.c_str(), /*stream_name=*/"Screen share audio",
        &spec, /*map=*/nullptr, &attributes, &error);
    if (simple_ == nullptr) {
      std::cerr << "[ScreenAudio] pa_simple_new failed on " << monitor_source_
                << ": " << pa_strerror(error) << "\n";
      return false;
    }

    sink_ = sink;
    running_.store(true);
    thread_ = std::thread(&PulseScreenAudioBackend::Loop, this);
    std::cerr << "[ScreenAudio] pulse fallback capturing " << monitor_source_
              << " (includes this application)\n";
    return true;
  }

  void Stop() override {
    if (!running_.exchange(false)) {
      if (simple_ != nullptr) {
        pa_simple_free(simple_);
        simple_ = nullptr;
      }
      return;
    }
    // pa_simple_read blocks for at most one fragment (~10 ms).
    if (thread_.joinable()) thread_.join();
    if (simple_ != nullptr) {
      pa_simple_free(simple_);
      simple_ = nullptr;
    }
    sink_ = nullptr;
  }

 private:
  void Loop() {
    std::vector<float> buffer(kFrames * kChannels, 0.0f);
    while (running_.load(std::memory_order_relaxed)) {
      int error = 0;
      if (pa_simple_read(simple_, buffer.data(), kFrameBytes, &error) < 0) {
        std::cerr << "[ScreenAudio] pa_simple_read: " << pa_strerror(error)
                  << "\n";
        break;
      }
      if (!running_.load(std::memory_order_relaxed)) break;
      if (sink_ != nullptr) sink_->PushInterleaved(buffer.data(), kFrames);
    }
  }

  ScreenAudioSink* sink_ = nullptr;
  std::atomic<bool> running_{false};
  pa_simple* simple_ = nullptr;
  std::string monitor_source_;
  std::thread thread_;
};

bool PulseScreenAudioAvailable() {
  static std::once_flag once;
  static bool available = false;
  std::call_once(once, [] { available = !ResolveMonitorSource().empty(); });
  return available;
}

std::unique_ptr<ScreenAudioBackend> CreatePulseScreenAudioBackend() {
  return std::unique_ptr<ScreenAudioBackend>(new PulseScreenAudioBackend());
}

}  // namespace novyse_screen_audio


#else  // !HAVE_LIBPULSE

namespace novyse_screen_audio {

bool PulseScreenAudioAvailable() { return false; }

std::unique_ptr<ScreenAudioBackend> CreatePulseScreenAudioBackend() {
  return nullptr;
}

}  // namespace novyse_screen_audio

#endif  // HAVE_LIBPULSE
#endif  // __linux__
