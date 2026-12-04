#include "screen_audio_capture.h"

#include <algorithm>
#include <chrono>
#include <cstring>
#include <iostream>

#include "screen_audio_bridge.h"

namespace novyse_screen_audio {

namespace {

// Two seconds of stereo: long enough that a backend stall never truncates what
// is in flight.
constexpr size_t kRingSeconds = 2;
constexpr size_t kRingCapacityFrames = kScreenAudioSampleRate * kRingSeconds;

}  // namespace

struct ScreenAudioManager::Session final : public ScreenAudioSink {
  explicit Session(uint32_t id) : session_id(id) {
    ring.assign(kRingCapacityFrames * kScreenAudioChannels, 0.0f);
  }

  uint32_t session_id = 0;
  std::unique_ptr<ScreenAudioBackend> backend;

  std::atomic<bool> running{true};
  std::thread feeder;

  std::mutex ring_mutex;
  std::vector<float> ring;
  size_t ring_read = 0;    // in frames
  size_t ring_frames = 0;  // frames available
  bool push_warned = false;
  bool push_announced = false;
  std::atomic<uint64_t> dropped_frames{0};

  // Backend thread: any number of producers, possibly realtime.
  void PushInterleaved(const float* samples, size_t frames) override {
    if (samples == nullptr || frames == 0) return;
    std::lock_guard<std::mutex> lock(ring_mutex);
    const size_t samples_per_frame = kScreenAudioChannels;
    if (frames > kRingCapacityFrames) {
      // Keep the newest part only: the rest would never be played.
      const size_t skip = frames - kRingCapacityFrames;
      samples += skip * samples_per_frame;
      frames = kRingCapacityFrames;
      dropped_frames += skip;
    }
    if (ring_frames + frames > kRingCapacityFrames) {
      const size_t overflow = ring_frames + frames - kRingCapacityFrames;
      ring_read = (ring_read + overflow) % kRingCapacityFrames;
      ring_frames -= overflow;
      dropped_frames += overflow;
    }
    size_t write = (ring_read + ring_frames) % kRingCapacityFrames;
    const size_t first = std::min(frames, kRingCapacityFrames - write);
    std::memcpy(ring.data() + write * samples_per_frame, samples,
                first * samples_per_frame * sizeof(float));
    if (first < frames) {
      std::memcpy(ring.data(), samples + first * samples_per_frame,
                  (frames - first) * samples_per_frame * sizeof(float));
    }
    ring_frames += frames;
  }

  // Called on the feeder thread. Pops at most one 10 ms block; the caller
  // fills the rest with silence.
  size_t Take(float* out, size_t frames) {
    std::lock_guard<std::mutex> lock(ring_mutex);
    const size_t take = std::min(frames, ring_frames);
    if (take == 0) return 0;
    const size_t first = std::min(take, kRingCapacityFrames - ring_read);
    std::memcpy(out, ring.data() + ring_read * kScreenAudioChannels,
                first * kScreenAudioChannels * sizeof(float));
    if (first < take) {
      std::memcpy(out + first * kScreenAudioChannels, ring.data(),
                  (take - first) * kScreenAudioChannels * sizeof(float));
    }
    ring_read = (ring_read + take) % kRingCapacityFrames;
    ring_frames -= take;
    return take;
  }

  void Feed() {
    std::vector<float> block(kScreenAudioFramesPer10ms * kScreenAudioChannels,
                             0.0f);
    auto next = std::chrono::steady_clock::now();
    const auto period = std::chrono::milliseconds(10);
    while (running.load(std::memory_order_relaxed)) {
      next += period;
      std::this_thread::sleep_until(next);
      if (!running.load(std::memory_order_relaxed)) break;
      // A long stall must not make us sprint to catch up.
      const auto now = std::chrono::steady_clock::now();
      if (now - next > std::chrono::milliseconds(100)) next = now;

      std::fill(block.begin(), block.end(), 0.0f);
      Take(block.data(), kScreenAudioFramesPer10ms);
      float peak = 0.0f;
      for (const float sample : block) {
        peak = std::max(peak, sample > 0.0f ? sample : -sample);
      }
      if (!push_announced && peak > 0.0001f) {
        // Says sound left this end, which separates "nothing was captured"
        // from "the far end does not play it".
        push_announced = true;
        std::cerr << "[ScreenAudio] session " << session_id
                  << ": pushing audio to the webrtc track\n";
      }
      if (!PushToWebRTCTrack(session_id, block.data(),
                             kScreenAudioFramesPer10ms,
                             kScreenAudioSampleRate, kScreenAudioChannels) &&
          !push_warned) {
        // Once is enough: a missing hook stays missing.
        push_warned = true;
        std::cerr << "[ScreenAudio] session " << session_id
                  << ": webrtc track push failed\n";
      }
    }
  }
};

ScreenAudioManager::ScreenAudioManager() = default;

ScreenAudioManager::~ScreenAudioManager() {
  StopAll();
}

bool ScreenAudioManager::Start(uint32_t session_id,
                               const ScreenAudioTarget& target,
                               std::string* error) {
  if (session_id == 0) {
    if (error != nullptr) *error = "no session";
    return false;
  }
  {
    std::lock_guard<std::mutex> lock(mutex_);
    if (sessions_.find(session_id) != sessions_.end()) {
      if (error != nullptr) *error = "session already capturing";
      return false;
    }
  }

  auto session = std::make_unique<Session>(session_id);
  session->backend = CreateScreenAudioBackend();
  if (!session->backend) {
    if (error != nullptr) *error = "no capturer on this platform";
    return false;
  }

  if (!session->backend->Start(target, session.get())) {
    session->backend->Stop();
    session->backend.reset();
    if (error != nullptr) *error = "capture did not start";
    return false;
  }

  session->feeder = std::thread(&Session::Feed, session.get());

  std::lock_guard<std::mutex> lock(mutex_);
  sessions_[session_id] = std::move(session);
  return true;
}

bool ScreenAudioManager::Stop(uint32_t session_id) {
  std::unique_ptr<Session> session;
  {
    std::lock_guard<std::mutex> lock(mutex_);
    auto it = sessions_.find(session_id);
    if (it == sessions_.end()) return false;
    session = std::move(it->second);
    sessions_.erase(it);
  }

  // Producer first, then the feeder, then the session.
  if (session->backend) session->backend->Stop();
  session->running.store(false, std::memory_order_relaxed);
  if (session->feeder.joinable()) {
    // The feeder sleeps at most 10 ms per tick; a bounded shutdown.
    session->feeder.join();
  }
  session->backend.reset();
  return true;
}

void ScreenAudioManager::StopAll() {
  std::vector<uint32_t> ids;
  {
    std::lock_guard<std::mutex> lock(mutex_);
    ids.reserve(sessions_.size());
    for (const auto& entry : sessions_) ids.push_back(entry.first);
  }
  for (const uint32_t id : ids) Stop(id);
}

}  // namespace novyse_screen_audio
