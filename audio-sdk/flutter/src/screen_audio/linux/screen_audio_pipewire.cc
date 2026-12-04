#include "screen_audio_pipewire.h"

#if defined(__linux__)

#if defined(HAVE_LIBPIPEWIRE)

#include <pipewire/pipewire.h>
#include <spa/param/audio/format-utils.h>
#include <spa/param/props.h>
#include <spa/utils/result.h>

#include <unistd.h>

#include <algorithm>
#include <atomic>
#include <chrono>
#include <cerrno>
#include <cctype>
#include <cmath>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <iostream>
#include <map>
#include <memory>
#include <mutex>
#include <set>
#include <string>
#include <thread>
#include <vector>

#if defined(HAVE_XCB)
#include <xcb/xcb.h>
#endif

namespace novyse_screen_audio {

namespace {

constexpr size_t kFrames = kScreenAudioFramesPer10ms;
constexpr size_t kChannels = kScreenAudioChannels;
// Two graph quanta of headroom: PipeWire hands out whole quantum buffers (up
// to 85 ms here), so one 10 ms block's worth would drop most of each buffer.
constexpr size_t kQueueFrames = 8192;

std::string Prop(const spa_dict* props, const char* key) {
  if (props == nullptr) return std::string();
  const char* value = spa_dict_lookup(props, key);
  return value == nullptr ? std::string() : std::string(value);
}

// Grep-able switch for the negotiation details: states and first buffers.
bool DebugEnabled() {
  static const bool enabled = getenv("NOVYSE_SCREEN_AUDIO_DEBUG") != nullptr;
  return enabled;
}

// Reads numbers with strtoull: the plugin is built with hidden visibility, so
// an exception thrown here could not find its handler and would abort.
bool ParseUnsigned(const std::string& text, unsigned long long* out) {
  if (text.empty()) return false;
  errno = 0;
  char* end = nullptr;
  const unsigned long long value = strtoull(text.c_str(), &end, 10);
  if (errno != 0 || end == text.c_str() || *end != '\0') return false;
  *out = value;
  return true;
}

int32_t PropPid(const spa_dict* props) {
  unsigned long long pid = 0;
  if (!ParseUnsigned(Prop(props, "application.process.id"), &pid)) return -1;
  return static_cast<int32_t>(pid);
}

bool IsOutputStream(const spa_dict* props) {
  return Prop(props, "media.class") == "Stream/Output/Audio";
}

// The format that gets negotiated is the graph's choice, not ours: reading S16
// bytes as float gives ~1e-38, silence with no error anywhere. Each node
// remembers what it got and converts.
struct AudioFormat {
  spa_audio_format format = SPA_AUDIO_FORMAT_F32;
  int32_t channels = static_cast<int32_t>(kChannels);
  int32_t rate = kScreenAudioSampleRate;
};

bool IsPlanar(spa_audio_format format) {
  switch (format) {
    case SPA_AUDIO_FORMAT_F32P:
    case SPA_AUDIO_FORMAT_F64P:
    case SPA_AUDIO_FORMAT_S16P:
    case SPA_AUDIO_FORMAT_S32P:
    case SPA_AUDIO_FORMAT_U8P:
      return true;
    default:
      return false;
  }
}

size_t SampleSize(spa_audio_format format) {
  switch (format) {
    case SPA_AUDIO_FORMAT_U8:
    case SPA_AUDIO_FORMAT_U8P:
      return 1;
    case SPA_AUDIO_FORMAT_S16:
    case SPA_AUDIO_FORMAT_S16P:
      return 2;
    case SPA_AUDIO_FORMAT_S32:
    case SPA_AUDIO_FORMAT_S32P:
    case SPA_AUDIO_FORMAT_F32:
    case SPA_AUDIO_FORMAT_F32P:
      return 4;
    case SPA_AUDIO_FORMAT_F64:
    case SPA_AUDIO_FORMAT_F64P:
      return 8;
    default:
      return 0;  // unsupported: the buffer is skipped instead of misread
  }
}

float ReadSample(const uint8_t* data, size_t index, spa_audio_format format) {
  switch (format) {
    case SPA_AUDIO_FORMAT_F32:
    case SPA_AUDIO_FORMAT_F32P:
      return reinterpret_cast<const float*>(data)[index];
    case SPA_AUDIO_FORMAT_F64:
    case SPA_AUDIO_FORMAT_F64P:
      return static_cast<float>(reinterpret_cast<const double*>(data)[index]);
    case SPA_AUDIO_FORMAT_S16:
    case SPA_AUDIO_FORMAT_S16P:
      return reinterpret_cast<const int16_t*>(data)[index] / 32768.0f;
    case SPA_AUDIO_FORMAT_S32:
    case SPA_AUDIO_FORMAT_S32P:
      return reinterpret_cast<const int32_t*>(data)[index] / 2147483648.0f;
    case SPA_AUDIO_FORMAT_U8:
    case SPA_AUDIO_FORMAT_U8P:
      return (static_cast<int>(data[index]) - 128) / 128.0f;
    default:
      return 0.0f;
  }
}

// One capture stream per application node. The graph produces buffers of any
// size, the mixer consumes exactly 10 ms, so each node keeps an interleaved
// stereo float32 queue of its own.
struct NodeStream {
  uint32_t node_id = 0;
  pw_stream* stream = nullptr;
  spa_hook listener{};

  AudioFormat audio;
  bool debug_logged = false;
  std::atomic<uint64_t> received_frames{0};

  ~NodeStream() {
    if (stream != nullptr) {
      spa_hook_remove(&listener);
      pw_stream_disconnect(stream);
      pw_stream_destroy(stream);
      stream = nullptr;
    }
  }

  std::mutex mutex;
  std::vector<float> queue;  // kQueueFrames * channels
  size_t read = 0;
  size_t count = 0;

  void Reset() {
    std::lock_guard<std::mutex> lock(mutex);
    queue.assign(kQueueFrames * kChannels, 0.0f);
    read = 0;
    count = 0;
  }

  void Append(const float* samples, size_t frames) {
    if (frames == 0) return;
    std::lock_guard<std::mutex> lock(mutex);
    if (frames > kQueueFrames) {
      samples += (frames - kQueueFrames) * kChannels;
      frames = kQueueFrames;
      count = 0;
      read = 0;
    }
    if (count + frames > kQueueFrames) {
      const size_t overflow = count + frames - kQueueFrames;
      read = (read + overflow) % kQueueFrames;
      count -= overflow;
    }
    const size_t write = (read + count) % kQueueFrames;
    const size_t first = std::min(frames, kQueueFrames - write);
    std::memcpy(queue.data() + write * kChannels, samples,
                first * kChannels * sizeof(float));
    if (first < frames) {
      std::memcpy(queue.data(), samples + first * kChannels,
                  (frames - first) * kChannels * sizeof(float));
    }
    count += frames;
  }

  // Adds this node's next |frames| into |mix|; missing frames stay silent.
  void MixInto(float* mix, size_t frames) {
    std::lock_guard<std::mutex> lock(mutex);
    const size_t take = std::min(frames, count);
    if (take == 0) return;
    const size_t first = std::min(take, kQueueFrames - read);
    for (size_t i = 0; i < first * kChannels; ++i) mix[i] += queue[i + read * kChannels];
    if (first < take) {
      const size_t base = first * kChannels;
      for (size_t i = 0; i < (take - first) * kChannels; ++i) {
        mix[base + i] += queue[i];
      }
    }
    read = (read + take) % kQueueFrames;
    count -= take;
  }

  // Converts a graph buffer to the queue's format. Mono is duplicated, more
  // than two channels keep the first two: this is system audio, not a mixdown.
  void AppendBuffer(const uint8_t* data, size_t bytes) {
    const size_t sample_size = SampleSize(audio.format);
    const int32_t channels = audio.channels > 0 ? audio.channels : 2;
    if (sample_size == 0) {
      if (!debug_logged) {
        debug_logged = true;
        std::cerr << "[ScreenAudio] node " << node_id
                  << " unsupported sample format "
                  << static_cast<int>(audio.format) << ", skipping\n";
      }
      return;
    }
    const size_t frames = bytes / (sample_size * static_cast<size_t>(channels));
    if (frames == 0) return;
    const bool planar = IsPlanar(audio.format);
    std::vector<float> stereo(frames * kChannels);
    for (size_t i = 0; i < frames; ++i) {
      const float left =
          ReadSample(data, planar ? i : i * static_cast<size_t>(channels),
                     audio.format);
      const float right =
          channels > 1
              ? ReadSample(data,
                           planar ? frames + i
                                  : i * static_cast<size_t>(channels) + 1,
                           audio.format)
              : left;
      stereo[i * kChannels] = left;
      stereo[i * kChannels + 1] = right;
    }
    received_frames.fetch_add(frames, std::memory_order_relaxed);
    Append(stereo.data(), frames);
  }

  // Runs on the graph thread: reports what was actually negotiated.
  static void OnParamChanged(void* userdata, uint32_t id, const spa_pod* param) {
    if (id != SPA_PARAM_Format || param == nullptr) return;
    auto* self = static_cast<NodeStream*>(userdata);
    spa_audio_info_raw info{};
    if (spa_format_audio_raw_parse(param, &info) < 0) return;
    self->audio.format = info.format;
    self->audio.channels = info.channels > 0 ? info.channels : 2;
    self->audio.rate = info.rate > 0 ? info.rate : kScreenAudioSampleRate;
    const bool plain =
        info.format == SPA_AUDIO_FORMAT_F32 &&
        self->audio.channels == static_cast<int32_t>(kChannels) &&
        self->audio.rate == kScreenAudioSampleRate;
    if (!plain) {
      // The graph refused what we asked for: we convert instead.
      std::cerr << "[ScreenAudio] node " << self->node_id
                << " negotiated format=" << static_cast<int>(info.format)
                << " channels=" << self->audio.channels
                << " rate=" << self->audio.rate << " (converted)\n";
    }
  }

  static void OnProcess(void* userdata) {
    auto* self = static_cast<NodeStream*>(userdata);
    if (self->stream == nullptr) return;
    while (pw_buffer* buffer = pw_stream_dequeue_buffer(self->stream)) {
      spa_buffer* spa_buf = buffer->buffer;
      if (spa_buf != nullptr && spa_buf->datas[0].data != nullptr) {
        const uint32_t size = spa_buf->datas[0].chunk != nullptr
                                  ? spa_buf->datas[0].chunk->size
                                  : spa_buf->datas[0].maxsize;
        if (DebugEnabled() && !self->debug_logged) {
          self->debug_logged = true;
          std::cerr << "[ScreenAudio] node " << self->node_id
                    << " first buffer: " << size << " bytes\n";
        }
        self->AppendBuffer(static_cast<const uint8_t*>(spa_buf->datas[0].data),
                           size);
      }
      pw_stream_queue_buffer(self->stream, buffer);
    }
  }

  static void OnStateChanged(void* userdata,
                             pw_stream_state /*old*/,
                             pw_stream_state state,
                             const char* error) {
    if (state == PW_STREAM_STATE_ERROR) {
      auto* self = static_cast<NodeStream*>(userdata);
      std::cerr << "[ScreenAudio] node " << self->node_id
                << " stream error: " << (error ? error : "unknown") << "\n";
    } else if (DebugEnabled()) {
      auto* self = static_cast<NodeStream*>(userdata);
      std::cerr << "[ScreenAudio] node " << self->node_id << " state "
                << static_cast<int>(state) << "\n";
    }
  }
};

const pw_stream_events kStreamEvents = [] {
  pw_stream_events events{};
  events.version = PW_VERSION_STREAM_EVENTS;
  events.param_changed = NodeStream::OnParamChanged;
  events.process = NodeStream::OnProcess;
  events.state_changed = NodeStream::OnStateChanged;
  return events;
}();

struct NodeInfo {
  uint32_t id = 0;
  int32_t pid = -1;
  std::string name;
  std::string app;
};

#if defined(HAVE_XCB)

// Window id -> owning process, X11 only. Wayland has no such mapping: the
// portal hands out an opaque id, which is why the app asks the user there.
int32_t PidForWindow(const std::string& source_id) {
  unsigned long long window = 0;
  if (!ParseUnsigned(source_id, &window) || window == 0) return -1;

  const char* display_name = getenv("DISPLAY");
  if (display_name == nullptr || display_name[0] == '\0') return -1;

  xcb_connection_t* connection = xcb_connect(nullptr, nullptr);
  if (connection == nullptr ||
      xcb_connection_has_error(connection) != 0) {
    if (connection != nullptr) xcb_disconnect(connection);
    return -1;
  }

  int32_t pid = -1;
  const xcb_intern_atom_cookie_t cookie =
      xcb_intern_atom(connection, 1, strlen("_NET_WM_PID"), "_NET_WM_PID");
  xcb_intern_atom_reply_t* atom =
      xcb_intern_atom_reply(connection, cookie, nullptr);
  if (atom != nullptr && atom->atom != XCB_ATOM_NONE) {
    const xcb_get_property_cookie_t prop_cookie = xcb_get_property(
        connection, 0, static_cast<xcb_window_t>(window), atom->atom,
        XCB_ATOM_CARDINAL, 0, 1);
    xcb_get_property_reply_t* reply =
        xcb_get_property_reply(connection, prop_cookie, nullptr);
    if (reply != nullptr) {
      if (xcb_get_property_value_length(reply) >= 4) {
        pid = *static_cast<int32_t*>(xcb_get_property_value(reply));
      }
      free(reply);
    }
  }
  if (atom != nullptr) free(atom);
  xcb_disconnect(connection);
  return pid;
}

#else

int32_t PidForWindow(const std::string& /*source_id*/) { return -1; }

#endif

// Collects the audio nodes in a short-lived connection: the picker and Start()
// both need that snapshot.
struct NodeCollector {
  pw_thread_loop* loop = nullptr;
  pw_context* context = nullptr;
  pw_core* core = nullptr;
  pw_registry* registry = nullptr;
  spa_hook listener{};
  std::mutex mutex;
  std::map<uint32_t, NodeInfo> nodes;

  bool Open() {
    pw_init(nullptr, nullptr);
    loop = pw_thread_loop_new("novyse-screen-audio-scan", nullptr);
    if (loop == nullptr) return false;
    pw_thread_loop_lock(loop);
    context = pw_context_new(pw_thread_loop_get_loop(loop), nullptr, 0);
    if (context != nullptr) {
      core = pw_context_connect(context, nullptr, 0);
    }
    if (core == nullptr) {
      if (context != nullptr) {
        pw_context_destroy(context);
        context = nullptr;
      }
      pw_thread_loop_unlock(loop);
      return false;
    }
    registry = pw_core_get_registry(core, PW_VERSION_REGISTRY, 0);
    static const pw_registry_events kEvents = [] {
      pw_registry_events events{};
      events.version = PW_VERSION_REGISTRY_EVENTS;
      events.global = [](void* data, uint32_t id, uint32_t /*permissions*/,
                         const char* type, uint32_t /*version*/,
                         const spa_dict* props) {
        auto* self = static_cast<NodeCollector*>(data);
        if (type == nullptr || strcmp(type, PW_TYPE_INTERFACE_Node) != 0) return;
        if (!IsOutputStream(props)) return;
        NodeInfo info;
        info.id = id;
        info.pid = PropPid(props);
        info.app = Prop(props, "application.name");
        info.name = Prop(props, "node.name");
        std::lock_guard<std::mutex> lock(self->mutex);
        self->nodes[id] = info;
      };
      events.global_remove = [](void* data, uint32_t id) {
        auto* self = static_cast<NodeCollector*>(data);
        std::lock_guard<std::mutex> lock(self->mutex);
        self->nodes.erase(id);
      };
      return events;
    }();
    pw_registry_add_listener(registry, &listener, &kEvents, this);
    pw_thread_loop_unlock(loop);
    pw_thread_loop_start(loop);
    // One round trip is enough to have every existing global delivered.
    std::this_thread::sleep_for(std::chrono::milliseconds(250));
    return true;
  }

  std::map<uint32_t, NodeInfo> Snapshot() {
    std::lock_guard<std::mutex> lock(mutex);
    return nodes;
  }

  void Close() {
    if (loop == nullptr) return;
    pw_thread_loop_lock(loop);
    spa_hook_remove(&listener);
    if (registry != nullptr) {
      pw_proxy_destroy(reinterpret_cast<pw_proxy*>(registry));
      registry = nullptr;
    }
    if (core != nullptr) {
      pw_core_disconnect(core);
      core = nullptr;
    }
    if (context != nullptr) {
      pw_context_destroy(context);
      context = nullptr;
    }
    pw_thread_loop_unlock(loop);
    pw_thread_loop_stop(loop);
    pw_thread_loop_destroy(loop);
    loop = nullptr;
  }
};

}  // namespace

class PipeWireScreenAudioBackend : public ScreenAudioBackend {
 public:
  ~PipeWireScreenAudioBackend() override { Stop(); }

  bool Start(const ScreenAudioTarget& target, ScreenAudioSink* sink) override {
    if (running_.load()) return true;
    if (sink == nullptr) return false;

    // Snapshot first: it also tells us whether PipeWire is reachable at all.
    NodeCollector collector;
    if (!collector.Open()) return false;
    nodes_ = collector.Snapshot();
    collector.Close();

    if (!ResolveFilter(target)) return false;

    sink_ = sink;
    running_.store(true);

    if (!StartGraph()) {
      running_.store(false);
      return false;
    }

    // A target with no playing node would be a silent track nobody can tell
    // apart from a broken one: refuse it, so the caller can fall back.
    if (mode_ != Mode::kDesktop) {
      bool any = false;
      {
        std::lock_guard<std::mutex> lock(streams_mutex_);
        any = !streams_.empty();
      }
      if (!any) {
        std::cerr << "[ScreenAudio] no playing node for target '" << target.id
                  << "'\n";
        running_.store(false);
        TeardownGraph();
        return false;
      }
    }

    mixer_ = std::thread(&PipeWireScreenAudioBackend::MixLoop, this);
    std::cerr << "[ScreenAudio] pipewire capture: " << streams_.size()
              << " app node(s)\n";
    return true;
  }

  void Stop() override {
    if (!running_.exchange(false)) {
      TeardownGraph();
      return;
    }
    if (mixer_.joinable()) mixer_.join();
    TeardownGraph();
    sink_ = nullptr;
  }

 private:
  // Decides which application pids (or single node) this session captures.
  bool ResolveFilter(const ScreenAudioTarget& target) {
    const int32_t self = static_cast<int32_t>(getpid());
    self_pid_ = self;
    switch (target.kind) {
      case ScreenAudioTargetKind::kDesktop:
        mode_ = Mode::kDesktop;
        return true;
      case ScreenAudioTargetKind::kApplication: {
        mode_ = Mode::kApplication;
        // "pw:<node>" is a node id, anything else is an application name.
        if (target.id.rfind("pw:", 0) == 0) {
          unsigned long long node = 0;
          if (!ParseUnsigned(target.id.substr(3), &node)) return false;
          target_node_ = static_cast<uint32_t>(node);
          return target_node_ != 0;
        }
        if (target.id.rfind("name:", 0) == 0) {
          target_app_ = target.id.substr(5);
          return !target_app_.empty();
        }
        target_app_ = target.id;
        return !target_app_.empty();
      }
      case ScreenAudioTargetKind::kWindow: {
        mode_ = Mode::kApplication;
        target_pid_ = PidForWindow(target.id);
        if (target_pid_ <= 0) {
          std::cerr << "[ScreenAudio] window " << target.id
                    << " has no owner process on this session "
                       "(Wayland portal), audio needs an explicit app\n";
          return false;
        }
        return true;
      }
    }
    return false;
  }

  // Our process name, from the kernel: a node of ours without an
  // application.process.id would otherwise come back as an echo.
  static std::string SelfName() {
    FILE* file = fopen("/proc/self/comm", "r");
    if (file == nullptr) return std::string();
    char buffer[64] = {0};
    const size_t read = fread(buffer, 1, sizeof(buffer) - 1, file);
    fclose(file);
    std::string name(buffer, read);
    while (!name.empty() && (name.back() == '\n' || name.back() == ' ')) {
      name.pop_back();
    }
    return name;
  }

  static bool IsSelfApp(const std::string& app) {
    static const std::string self = SelfName();
    if (self.empty() || app.empty()) return false;
    std::string lower_app;
    lower_app.reserve(app.size());
    for (const char c : app) {
      lower_app += static_cast<char>(tolower(static_cast<unsigned char>(c)));
    }
    std::string lower_self;
    lower_self.reserve(self.size());
    for (const char c : self) {
      lower_self += static_cast<char>(tolower(static_cast<unsigned char>(c)));
    }
    return lower_app == lower_self ||
           lower_app.find(lower_self) != std::string::npos;
  }

  bool Wants(const NodeInfo& node) const {
    // No owner and no name means graph plumbing: the loopback nodes a virtual
    // sink (Waveline, EasyEffects, ...) creates to forward audio it already
    // received. Summing those would play the same audio twice.
    if (node.pid <= 0 && node.app.empty()) return false;
    switch (mode_) {
      case Mode::kDesktop:
        // Everything but us, by pid when the node has one and by application
        // name when it does not.
        return node.pid != self_pid_ && !IsSelfApp(node.app);
      case Mode::kApplication:
        if (target_node_ != 0) return node.id == target_node_;
        if (target_pid_ > 0) return node.pid == target_pid_;
        return !target_app_.empty() && (node.app == target_app_);
    }
    return false;
  }

  bool StartGraph() {
    pw_init(nullptr, nullptr);
    loop_ = pw_thread_loop_new("novyse-screen-audio", nullptr);
    if (loop_ == nullptr) return false;
    pw_thread_loop_lock(loop_);
    context_ = pw_context_new(pw_thread_loop_get_loop(loop_), nullptr, 0);
    if (context_ != nullptr) core_ = pw_context_connect(context_, nullptr, 0);
    if (core_ == nullptr) {
      if (context_ != nullptr) {
        pw_context_destroy(context_);
        context_ = nullptr;
      }
      pw_thread_loop_unlock(loop_);
      return false;
    }
    registry_ = pw_core_get_registry(core_, PW_VERSION_REGISTRY, 0);
    static const pw_registry_events kEvents = [] {
      pw_registry_events events{};
      events.version = PW_VERSION_REGISTRY_EVENTS;
      events.global = [](void* data, uint32_t id, uint32_t /*permissions*/,
                         const char* type, uint32_t /*version*/,
                         const spa_dict* props) {
        auto* self = static_cast<PipeWireScreenAudioBackend*>(data);
        if (type == nullptr || strcmp(type, PW_TYPE_INTERFACE_Node) != 0) return;
        if (!IsOutputStream(props)) return;
        NodeInfo info;
        info.id = id;
        info.pid = PropPid(props);
        info.app = Prop(props, "application.name");
        info.name = Prop(props, "node.name");
        if (!self->Wants(info)) return;
        self->AddNode(info);
      };
      events.global_remove = [](void* data, uint32_t id) {
        static_cast<PipeWireScreenAudioBackend*>(data)->RemoveNode(id);
      };
      return events;
    }();
    pw_registry_add_listener(registry_, &registry_listener_, &kEvents, this);
    pw_thread_loop_unlock(loop_);
    if (pw_thread_loop_start(loop_) < 0) return false;

    // The registry delivers the existing globals once the loop runs, which is
    // what creates the first streams.
    std::this_thread::sleep_for(std::chrono::milliseconds(250));
    return true;
  }

  void TeardownGraph() {
    if (loop_ == nullptr) return;
    pw_thread_loop_lock(loop_);
    {
      std::lock_guard<std::mutex> lock(streams_mutex_);
      streams_.clear();  // ~NodeStream disconnects and destroys each stream
    }
    spa_hook_remove(&registry_listener_);
    if (registry_ != nullptr) {
      pw_proxy_destroy(reinterpret_cast<pw_proxy*>(registry_));
      registry_ = nullptr;
    }
    pw_thread_loop_unlock(loop_);
    pw_thread_loop_stop(loop_);
    pw_thread_loop_lock(loop_);
    if (core_ != nullptr) {
      pw_core_disconnect(core_);
      core_ = nullptr;
    }
    if (context_ != nullptr) {
      pw_context_destroy(context_);
      context_ = nullptr;
    }
    pw_thread_loop_unlock(loop_);
    pw_thread_loop_destroy(loop_);
    loop_ = nullptr;
  }

  // Runs on the PipeWire loop thread.
  void AddNode(const NodeInfo& info) {
    std::lock_guard<std::mutex> lock(streams_mutex_);
    if (streams_.find(info.id) != streams_.end()) return;

    auto node = std::make_unique<NodeStream>();
    node->node_id = info.id;
    node->Reset();

    const std::string target = std::to_string(info.id);
    const std::string name = "novyse-screen-audio-" + target;
    pw_properties* props = pw_properties_new(
        PW_KEY_MEDIA_TYPE, "Audio", PW_KEY_MEDIA_CATEGORY, "Capture",
        PW_KEY_MEDIA_ROLE, "Music", PW_KEY_NODE_NAME, name.c_str(),
        PW_KEY_STREAM_CAPTURE_SINK, "true", nullptr);

    node->stream = pw_stream_new(core_, "novyse-screen-audio", props);
    if (node->stream == nullptr) return;

    pw_stream_add_listener(node->stream, &node->listener, &kStreamEvents,
                           node.get());

    uint8_t buffer[1024];
    spa_pod_builder builder = SPA_POD_BUILDER_INIT(buffer, sizeof(buffer));
    spa_audio_info_raw audio = {};
    audio.format = SPA_AUDIO_FORMAT_F32;
    audio.rate = kScreenAudioSampleRate;
    audio.channels = kChannels;
    const spa_pod* params[1];
    params[0] = spa_format_audio_raw_build(&builder, SPA_PARAM_EnumFormat, &audio);

    const pw_stream_flags flags = static_cast<pw_stream_flags>(
        PW_STREAM_FLAG_AUTOCONNECT | PW_STREAM_FLAG_MAP_BUFFERS |
        PW_STREAM_FLAG_RT_PROCESS);
    // The node id goes as target_id, not target.object: the latter is a device
    // hint, and with AUTOCONNECT it links to the default monitor instead.
    if (pw_stream_connect(node->stream, PW_DIRECTION_INPUT, info.id, flags,
                          params, 1) < 0) {
      pw_stream_destroy(node->stream);
      return;
    }
    std::cerr << "[ScreenAudio] capturing node " << info.id << " ("
              << (info.app.empty() ? info.name : info.app) << ")\n";
    streams_[info.id] = std::move(node);
  }

  void RemoveNode(uint32_t id) {
    std::lock_guard<std::mutex> lock(streams_mutex_);
    streams_.erase(id);  // ~NodeStream disconnects and destroys the stream
  }

  // One 10 ms block at a time: sum every application, clamp, push. Wall clock
  // driven, so a stalled graph still produces frames.
  void MixLoop() {
    std::vector<float> mix(kFrames * kChannels, 0.0f);
    auto next = std::chrono::steady_clock::now();
    const auto period = std::chrono::milliseconds(10);
    // Say once whether the capture carries sound: without it, "no node" and
    // "nothing playing" look the same from the receiving side.
    bool announced = false;
    bool warned_silent = false;
    const auto started_at = std::chrono::steady_clock::now();
    while (running_.load(std::memory_order_relaxed)) {
      next += period;
      std::this_thread::sleep_until(next);
      if (!running_.load(std::memory_order_relaxed)) break;
      const auto now = std::chrono::steady_clock::now();
      if (now - next > std::chrono::milliseconds(100)) next = now;

      std::fill(mix.begin(), mix.end(), 0.0f);
      size_t stream_count = 0;
      {
        std::lock_guard<std::mutex> lock(streams_mutex_);
        stream_count = streams_.size();
        for (auto& entry : streams_) entry.second->MixInto(mix.data(), kFrames);
      }
      // Summed applications can exceed full scale: clip instead of wrapping.
      float peak = 0.0f;
      for (float& sample : mix) {
        if (sample > 1.0f) {
          sample = 1.0f;
        } else if (sample < -1.0f) {
          sample = -1.0f;
        }
        peak = std::max(peak, std::fabs(sample));
      }
      if (!announced && peak > 0.0001f) {
        announced = true;
        std::cerr << "[ScreenAudio] capture is delivering audio\n";
      } else if (!announced && !warned_silent &&
                 now - started_at > std::chrono::seconds(3)) {
        warned_silent = true;
        size_t delivering = 0;
        {
          std::lock_guard<std::mutex> lock(streams_mutex_);
          for (const auto& entry : streams_) {
            if (entry.second->received_frames.load(std::memory_order_relaxed) >
                0) {
              ++delivering;
            }
          }
        }
        std::cerr << "[ScreenAudio] no audio yet: " << stream_count
                  << " node(s), " << delivering << " delivering buffers\n";
      }
      if (sink_ != nullptr) sink_->PushInterleaved(mix.data(), kFrames);
    }
  }

  enum class Mode { kDesktop, kApplication };

  Mode mode_ = Mode::kDesktop;
  int32_t self_pid_ = -1;
  int32_t target_pid_ = -1;
  uint32_t target_node_ = 0;
  std::string target_app_;

  ScreenAudioSink* sink_ = nullptr;
  std::atomic<bool> running_{false};

  pw_thread_loop* loop_ = nullptr;
  pw_context* context_ = nullptr;
  pw_core* core_ = nullptr;
  pw_registry* registry_ = nullptr;
  spa_hook registry_listener_{};

  std::mutex streams_mutex_;
  std::map<uint32_t, std::unique_ptr<NodeStream>> streams_;
  std::map<uint32_t, NodeInfo> nodes_;
  std::thread mixer_;
};

bool PipeWireScreenAudioAvailable() {
  static std::once_flag once;
  static bool available = false;
  std::call_once(once, [] {
    NodeCollector probe;
    available = probe.Open();
    probe.Close();
  });
  return available;
}

std::vector<ScreenAudioApp> PipeWireScreenAudioApps() {
  std::vector<ScreenAudioApp> apps;
  if (!PipeWireScreenAudioAvailable()) return apps;

  NodeCollector collector;
  if (!collector.Open()) return apps;
  const auto nodes = collector.Snapshot();
  collector.Close();

  const int32_t self = static_cast<int32_t>(getpid());
  // One entry per application, not per node: a browser opens one stream per
  // tab and the user thinks of it as one app. The id is the app name, so all
  // of its nodes are captured.
  std::set<std::string> seen;
  for (const auto& entry : nodes) {
    const NodeInfo& node = entry.second;
    // Our own playback never comes back in.
    if (node.pid == self) continue;
    // A node without a name is graph plumbing (a virtual sink forwarding what
    // it already received): not something the user can pick.
    if (node.app.empty()) continue;
    if (!seen.insert(node.app).second) continue;
    ScreenAudioApp app;
    app.id = "name:" + node.app;
    app.name = node.app;
    apps.push_back(app);
  }
  return apps;
}

std::unique_ptr<ScreenAudioBackend> CreatePipeWireScreenAudioBackend() {
  return std::unique_ptr<ScreenAudioBackend>(new PipeWireScreenAudioBackend());
}

}  // namespace novyse_screen_audio

#else  // !HAVE_LIBPIPEWIRE

namespace novyse_screen_audio {

bool PipeWireScreenAudioAvailable() { return false; }

std::vector<ScreenAudioApp> PipeWireScreenAudioApps() { return {}; }

std::unique_ptr<ScreenAudioBackend> CreatePipeWireScreenAudioBackend() {
  return nullptr;
}

}  // namespace novyse_screen_audio

#endif  // HAVE_LIBPIPEWIRE
#endif  // __linux__
