#ifdef _WIN32

#include "application_loopback_capturer.h"

#include <avrt.h>
#include <chrono>
#include <cstring>
#include <iostream>
#include <mmdeviceapi.h>
#include <roapi.h>
#include <timeapi.h>

// ---------------------------------------------------------------------------
// ApplicationLoopbackAudio types, defined here so the file builds against SDKs
// older than 10.0.20348.0. The feature is probed at runtime.
// ---------------------------------------------------------------------------
#ifndef AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK

typedef enum AUDIOCLIENT_ACTIVATION_TYPE {
  AUDIOCLIENT_ACTIVATION_TYPE_DEFAULT = 0,
  AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK = 1,
} AUDIOCLIENT_ACTIVATION_TYPE;

typedef enum PROCESS_LOOPBACK_MODE {
  PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE = 0,
  PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE = 1,
} PROCESS_LOOPBACK_MODE;

typedef struct AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS {
  DWORD TargetProcessId;
  PROCESS_LOOPBACK_MODE ProcessLoopbackMode;
} AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS;

typedef struct AUDIOCLIENT_ACTIVATION_PARAMS {
  AUDIOCLIENT_ACTIVATION_TYPE ActivationType;
  union {
    AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS ProcessLoopbackParams;
  };
} AUDIOCLIENT_ACTIVATION_PARAMS;

// Special device string that routes to the system render mix.
#define VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK L"VAD\\Process_Loopback"

#endif  // AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK

namespace novyse_screen_audio {

// ---------------------------------------------------------------------------
// COM async activation
// ---------------------------------------------------------------------------

// Handler for ActivateAudioInterfaceAsync, used to probe support and to
// activate the IAudioClient.
struct HandleDeleter {
  void operator()(HANDLE h) const { CloseHandle(h); }
};
using UniqueHandle = std::unique_ptr<std::remove_pointer_t<HANDLE>, HandleDeleter>;

class ActivationCompletionHandler
    : public IActivateAudioInterfaceCompletionHandler {
 public:
  UniqueHandle event_{CreateEvent(nullptr, FALSE, FALSE, nullptr)};
  IAudioClient* client_ = nullptr;
  HRESULT activation_result_ = E_FAIL;

  // IActivateAudioInterfaceCompletionHandler
  HRESULT STDMETHODCALLTYPE ActivateCompleted(
      IActivateAudioInterfaceAsyncOperation* op) override {
    IUnknown* unk = nullptr;
    op->GetActivateResult(&activation_result_, &unk);
    if (SUCCEEDED(activation_result_) && unk) {
      unk->QueryInterface(IID_PPV_ARGS(&client_));
      unk->Release();
    }
    if (event_) SetEvent(event_.get());
    return S_OK;
  }

  // IUnknown
  ULONG STDMETHODCALLTYPE AddRef() override {
    return InterlockedIncrement(&ref_);
  }
  ULONG STDMETHODCALLTYPE Release() override {
    ULONG r = InterlockedDecrement(&ref_);
    if (r == 0) delete this;
    return r;
  }
  HRESULT STDMETHODCALLTYPE QueryInterface(REFIID riid,
                                           void** ppv) override {
    // The handler must claim IAgileObject: ActivateAudioInterfaceAsync QIs for
    // it and returns RO_E_WRONG_THREAD otherwise.
    static const GUID kIAgileObject =
        {0x94ea2b94,0xe9cc,0x49e0,{0xc0,0xff,0xee,0x64,0xca,0x8f,0x5b,0x90}};
    if (riid == IID_IUnknown ||
        riid == __uuidof(IActivateAudioInterfaceCompletionHandler) ||
        riid == kIAgileObject) {
      *ppv = static_cast<IActivateAudioInterfaceCompletionHandler*>(this);
      AddRef();
      return S_OK;
    }
    *ppv = nullptr;
    return E_NOINTERFACE;
  }

 private:
  volatile ULONG ref_ = 1;
};

// ---------------------------------------------------------------------------
// ApplicationLoopbackCapturer
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// ApplicationLoopbackCapturer
// ---------------------------------------------------------------------------

ApplicationLoopbackCapturer::ApplicationLoopbackCapturer() = default;

ApplicationLoopbackCapturer::~ApplicationLoopbackCapturer() {
  Stop();
}

// The one parameter WASAPI understands. False when the target needs a process
// id we cannot resolve: an application that is gone, a non-numeric window id.
bool ApplicationLoopbackCapturer::ResolveTarget(
    const ScreenAudioTarget& target) {
  target_pid_ = 0;
  switch (target.kind) {
    case ScreenAudioTargetKind::kDesktop:
      return true;  // EXCLUDE this process tree
    case ScreenAudioTargetKind::kApplication: {
      std::string id = target.id;
      if (id.rfind("win:pid:", 0) == 0) id = id.substr(8);
      try {
        const unsigned long pid = std::stoul(id);
        if (pid == 0) return false;
        target_pid_ = static_cast<DWORD>(pid);
        return true;
      } catch (...) {
        return false;
      }
    }
    case ScreenAudioTargetKind::kWindow: {
      try {
        const uintptr_t raw = static_cast<uintptr_t>(std::stoull(target.id));
        HWND hwnd = reinterpret_cast<HWND>(raw);
        if (hwnd == nullptr || !IsWindow(hwnd)) return false;
        DWORD pid = 0;
        GetWindowThreadProcessId(hwnd, &pid);
        if (pid == 0) return false;
        target_pid_ = pid;
        return true;
      } catch (...) {
        return false;
      }
    }
  }
  return false;
}

bool ApplicationLoopbackCapturer::Start(const ScreenAudioTarget& target,
                                        ScreenAudioSink* sink) {
  if (running_) return true;
  if (sink == nullptr || !ResolveTarget(target)) return false;

  sink_ = sink;

  audio_client_ = TryInitApplicationLoopback();
  if (!audio_client_) {
    std::cerr << "[LoopbackCapturer] ApplicationLoopback init failed.\n";
    return false;
  }

  buffer_ready_event_ = CreateEvent(nullptr, FALSE, FALSE, nullptr);
  if (buffer_ready_event_ == nullptr) {
    audio_client_->Release();
    audio_client_ = nullptr;
    return false;
  }

  HRESULT hr = audio_client_->SetEventHandle(buffer_ready_event_);
  if (FAILED(hr)) {
    std::cerr << "[LoopbackCapturer] SetEventHandle failed: 0x" << std::hex
              << hr << "\n";
    audio_client_->Release();
    audio_client_ = nullptr;
    CloseHandle(buffer_ready_event_);
    buffer_ready_event_ = nullptr;
    return false;
  }

  hr = audio_client_->GetService(IID_PPV_ARGS(&capture_client_));
  if (FAILED(hr)) {
    std::cerr << "[LoopbackCapturer] GetService(IAudioCaptureClient) failed: 0x"
              << std::hex << hr << "\n";
    audio_client_->Release();
    audio_client_ = nullptr;
    CloseHandle(buffer_ready_event_);
    buffer_ready_event_ = nullptr;
    return false;
  }

  hr = audio_client_->Start();
  if (FAILED(hr)) {
    std::cerr << "[LoopbackCapturer] IAudioClient::Start failed: 0x"
              << std::hex << hr << "\n";
    capture_client_->Release();
    capture_client_ = nullptr;
    audio_client_->Release();
    audio_client_ = nullptr;
    CloseHandle(buffer_ready_event_);
    buffer_ready_event_ = nullptr;
    return false;
  }

  running_ = true;

  cached_sample_rate_  = static_cast<int>(mix_format_->nSamplesPerSec);
  // Stereo out: screen audio is music and video, mono would collapse it.
  cached_out_channels_ = 2;
  {
    const size_t frames_per_20ms =
        static_cast<size_t>(cached_sample_rate_) / 50;
    ring_capacity_frames_ = 25 * frames_per_20ms;   // 500 ms headroom
    ring_buf_.assign(ring_capacity_frames_ * cached_out_channels_, int16_t{0});
    ring_write_frame_ = 0;
    ring_read_frame_  = 0;
    ring_frames_avail_ = 0;
  }

  capture_thread_ = std::thread(&ApplicationLoopbackCapturer::CaptureThread, this);
  feeder_thread_  = std::thread(&ApplicationLoopbackCapturer::FeederThread,  this);
  return true;
}

void ApplicationLoopbackCapturer::Stop() {
  if (!running_) return;
  running_ = false;

  // Wake the capture thread so it can exit the WaitForSingleObject loop.
  if (buffer_ready_event_ != nullptr) {
    SetEvent(buffer_ready_event_);
  }
  if (capture_thread_.joinable()) {
    capture_thread_.join();
  }
  if (feeder_thread_.joinable()) {
    feeder_thread_.join();
  }

  if (audio_client_) {
    audio_client_->Stop();
    audio_client_->Release();
    audio_client_ = nullptr;
  }
  if (capture_client_) {
    capture_client_->Release();
    capture_client_ = nullptr;
  }
  if (mix_format_) {
    CoTaskMemFree(mix_format_);
    mix_format_ = nullptr;
  }
  if (buffer_ready_event_ != nullptr) {
    CloseHandle(buffer_ready_event_);
    buffer_ready_event_ = nullptr;
  }
  sink_ = nullptr;
}

// ---------------------------------------------------------------------------
// TryInitApplicationLoopback
// ---------------------------------------------------------------------------
IAudioClient* ApplicationLoopbackCapturer::TryInitApplicationLoopback() {
  struct Result {
    IAudioClient* client = nullptr;
    WAVEFORMATEX* fmt    = nullptr;
  };
  Result result;
  HANDLE done_event = CreateEvent(nullptr, FALSE, FALSE, nullptr);

  std::thread worker([&result, done_event, this]() {
    // RoInitialize(MTA): what matters is that the handler supports
    // IAgileObject (see QueryInterface). Without it ActivateAudioInterfaceAsync
    // returns RO_E_WRONG_THREAD whatever the apartment type.
    HRESULT init_hr = RoInitialize(RO_INIT_MULTITHREADED);
    if (FAILED(init_hr)) {
      std::cerr << "[LoopbackCapturer] RoInitialize failed: 0x"
                << std::hex << init_hr << "\n";
      SetEvent(done_event);
      return;
    }

    auto* handler = new ActivationCompletionHandler();

    AUDIOCLIENT_ACTIVATION_PARAMS ap = {};
    ap.ActivationType = AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK;
    if (target_pid_ != 0) {
      ap.ProcessLoopbackParams.TargetProcessId   = target_pid_;
      ap.ProcessLoopbackParams.ProcessLoopbackMode =
          PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE;
    } else {
      // TargetProcessId=0 returns E_INVALIDARG: EXCLUDE our own pid instead.
      ap.ProcessLoopbackParams.TargetProcessId   = GetCurrentProcessId();
      ap.ProcessLoopbackParams.ProcessLoopbackMode =
          PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE;
    }

    PROPVARIANT pv;
    PropVariantInit(&pv);
    pv.vt             = VT_BLOB;
    pv.blob.cbSize    = sizeof(ap);
    pv.blob.pBlobData = reinterpret_cast<BYTE*>(&ap);

    IActivateAudioInterfaceAsyncOperation* async_op = nullptr;
    HRESULT hr = ActivateAudioInterfaceAsync(
        VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
        __uuidof(IAudioClient), 
        &pv, 
        handler,
        &async_op
      );

    if (FAILED(hr)) {
      std::cerr << "[LoopbackCapturer] ActivateAudioInterfaceAsync failed: 0x"
                << std::hex << hr << "\n";
      handler->Release();
      RoUninitialize();
      SetEvent(done_event);
      return;
    }


    // Failed to create the event in the handler: abort the activation.
    if (!handler->event_) {
      std::cerr << "[LoopbackCapturer] CreateEvent failed for activation handler.\n";
      handler->Release();
      RoUninitialize();
      SetEvent(done_event);
      return;
    }
    // MTA: the callback fires on a threadpool thread, no message pump. The wait
    // should never time out.
    WaitForSingleObject(handler->event_.get(), 5000);
    if (async_op) async_op->Release();

    if (FAILED(handler->activation_result_) || !handler->client_) {
      std::cerr << "[LoopbackCapturer] Activation completed with error: 0x"
                << std::hex << handler->activation_result_ << "\n";
      handler->Release();
      RoUninitialize();
      SetEvent(done_event);
      return;
    }

    IAudioClient* client = handler->client_;
    handler->Release();

    // GetMixFormat is not supported on the loopback client (E_NOTIMPL): read it
    // from the default render endpoint instead.
    WAVEFORMATEX* fmt = nullptr;
    {
      IMMDeviceEnumerator* enumerator = nullptr;
      IMMDevice*           device     = nullptr;
      IAudioClient*        rc         = nullptr;
      HRESULT fmt_hr = CoCreateInstance(
          __uuidof(MMDeviceEnumerator), nullptr, CLSCTX_ALL,
          IID_PPV_ARGS(&enumerator));
      if (SUCCEEDED(fmt_hr))
        fmt_hr = enumerator->GetDefaultAudioEndpoint(eRender, eConsole, &device);
      if (SUCCEEDED(fmt_hr))
        fmt_hr = device->Activate(__uuidof(IAudioClient), CLSCTX_ALL,
                                  nullptr, reinterpret_cast<void**>(&rc));
      if (SUCCEEDED(fmt_hr))
        fmt_hr = rc->GetMixFormat(&fmt);
      if (rc)        rc->Release();
      if (device)    device->Release();
      if (enumerator) enumerator->Release();
      if (FAILED(fmt_hr) || !fmt) {
        std::cerr << "[LoopbackCapturer] GetMixFormat (render endpoint) failed: 0x"
                  << std::hex << fmt_hr << "\n";
        client->Release();
        RoUninitialize();
        SetEvent(done_event);
        return;
      }
    }

    // IAudioClient3 gives the minimum engine period, a lower latency hint than
    // zero without the loopback-incompatible InitializeSharedAudioStream.
    REFERENCE_TIME buffer_duration = 0;
    {
      IAudioClient3* client3 = nullptr;
      if (SUCCEEDED(client->QueryInterface(IID_PPV_ARGS(&client3)))) {
        UINT32 default_period = 0, fundamental_period = 0,
               min_period = 0,     max_period = 0;
        if (SUCCEEDED(client3->GetSharedModeEnginePeriod(
                fmt, &default_period, &fundamental_period,
                &min_period, &max_period))) {
          // Convert frames -> 100-ns units.
          buffer_duration = static_cast<REFERENCE_TIME>(
              10000000LL * min_period / fmt->nSamplesPerSec);
        }
        client3->Release();
      }
    }

    hr = client->Initialize(
        AUDCLNT_SHAREMODE_SHARED,
        AUDCLNT_STREAMFLAGS_LOOPBACK | AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
        buffer_duration, 0, fmt, nullptr);
    if (FAILED(hr)) {
      std::cerr << "[LoopbackCapturer] IAudioClient::Initialize failed: 0x"
                << std::hex << hr << "\n";
      CoTaskMemFree(fmt);
      client->Release();
      RoUninitialize();
      SetEvent(done_event);
      return;
    }

    result.client = client;
    result.fmt    = fmt;
    RoUninitialize();
    SetEvent(done_event);
  });

  WaitForSingleObject(done_event, 7000);
  CloseHandle(done_event);
  worker.join();

  if (!result.client) return nullptr;
  mix_format_ = result.fmt;
  return result.client;
}

// Reads WASAPI packets, converts them to int16 stereo and fills the ring; only
// the feeder talks to WebRTC, which decouples the two callbacks.
void ApplicationLoopbackCapturer::CaptureThread() {
  CoInitializeEx(nullptr, COINIT_MULTITHREADED);

  DWORD task_index = 0;
  HANDLE task = AvSetMmThreadCharacteristicsW(L"Audio", &task_index);

  const size_t in_channels   = mix_format_->nChannels;
  const size_t out_channels  = cached_out_channels_;
  const int    bits          = mix_format_->wBitsPerSample;

  bool is_float = (mix_format_->wFormatTag == WAVE_FORMAT_IEEE_FLOAT);
  if (mix_format_->wFormatTag == WAVE_FORMAT_EXTENSIBLE) {
    auto* ext = reinterpret_cast<WAVEFORMATEXTENSIBLE*>(mix_format_);
    static const GUID kSubtypeFloat = {
        0x00000003, 0x0000, 0x0010,
        {0x80, 0x00, 0x00, 0xaa, 0x00, 0x38, 0x9b, 0x71}};
    is_float = (ext->SubFormat == kSubtypeFloat);
  }

  // std::cout << "[LoopbackCapturer] CaptureThread format: "
  //           << (is_float ? "float" : "int") << bits
  //           << " -> int16 (" << in_channels << " ch in -> "
  //           << out_channels << " ch out).\n";

  SampleExtractor extractor = ExtractInt16;
  if (is_float && bits == 32) {
    extractor = ExtractFloat32;
  } else if (!is_float && bits == 32) {
    extractor = ExtractInt32;
  } else if (!is_float && bits == 24) {
    extractor = ExtractInt24;
  }

  const size_t bytes_per_sample = bits / 8;

  // Temporary conversion buffer (reused across packets).
  std::vector<int16_t> conv;

  while (running_) {
    DWORD wait_result =
        WaitForSingleObject(buffer_ready_event_, /*dwMilliseconds=*/200);
    if (!running_) break;
    if (wait_result == WAIT_TIMEOUT) continue;
    if (wait_result != WAIT_OBJECT_0) break;

    UINT32 packet_size = 0;
    while (SUCCEEDED(capture_client_->GetNextPacketSize(&packet_size)) &&
           packet_size > 0) {
      BYTE*  data       = nullptr;
      UINT32 num_frames = 0;
      DWORD  flags      = 0;

      HRESULT hr = capture_client_->GetBuffer(&data, &num_frames, &flags,
                                              nullptr, nullptr);
      if (FAILED(hr)) break;

      if (num_frames > 0) {
        // Silent packets are written as zeros, so the feeder clock never
        // stalls during quiet periods.
        const bool silent = (flags & AUDCLNT_BUFFERFLAGS_SILENT) != 0;
        if (!silent) {
          conv.resize(num_frames * out_channels);
          
          for (size_t f = 0; f < num_frames; ++f) {
            const BYTE* frame_ptr = data + (f * in_channels * bytes_per_sample);
            int16_t left = extractor(frame_ptr);
            int16_t right = (in_channels > 1)
                ? extractor(frame_ptr + bytes_per_sample)
                : left;
            conv[f * out_channels] = left;
            conv[f * out_channels + 1] = right;
          }
        }
        {
          std::lock_guard<std::mutex> lock(ring_mutex_);
          for (size_t f = 0; f < num_frames; ++f) {
            if (ring_frames_avail_ >= ring_capacity_frames_) {
              ring_read_frame_ = (ring_read_frame_ + 1) % ring_capacity_frames_;
              --ring_frames_avail_;
            }
            const size_t write_pos = ring_write_frame_ * out_channels;
            if (silent) {
              std::memset(ring_buf_.data() + write_pos, 0,
                          out_channels * sizeof(int16_t));
            } else {
              std::memcpy(ring_buf_.data() + write_pos,
                          conv.data() + f * out_channels,
                          out_channels * sizeof(int16_t));
            }
            ring_write_frame_ = (ring_write_frame_ + 1) % ring_capacity_frames_;
            ++ring_frames_avail_;
          }
        }
      }
      capture_client_->ReleaseBuffer(num_frames);
    }
  }

  if (task) AvRevertMmThreadCharacteristics(task);
  CoUninitialize();
}

// Every 10 ms, hand one block from the ring to the session.
//
// WASAPI loopback stalls for 20-80 ms and then delivers batched packets, so the
// ring is pre-buffered to 160 ms before the first push and capped at 200 ms: a
// stall drains it without producing silence.
void ApplicationLoopbackCapturer::FeederThread() {
  CoInitializeEx(nullptr, COINIT_MULTITHREADED);

  DWORD task_index = 0;
  HANDLE task = AvSetMmThreadCharacteristicsW(L"Audio", &task_index);

  const int    sample_rate     = cached_sample_rate_;
  const size_t out_channels    = cached_out_channels_;

  // 480 samples = one 10 ms frame at 48 kHz.
  const size_t frames_per_10ms = static_cast<size_t>(sample_rate) / 100;

  // Jitter-buffer thresholds (all in frames).
  const size_t target_prebuf  = 16 * frames_per_10ms;  // 160 ms startup fill
  const size_t max_buffered   = 20 * frames_per_10ms;  // 200 ms hard cap

  // Stereo ring-read buffer, converted to float before it leaves this thread.
  std::vector<int16_t> feed(frames_per_10ms * out_channels, int16_t{0});
  std::vector<float> block(frames_per_10ms * out_channels, 0.0f);

  // true until the ring has at least 160 ms buffered.
  bool prebuffering = true;

  using FClock = std::chrono::steady_clock;

  // Periodic auto-reset waitable timer -- fires every 10 ms.
  HANDLE timer = CreateWaitableTimerW(nullptr, /*bManualReset=*/FALSE, nullptr);
  LARGE_INTEGER due = {};
  due.QuadPart = -100000LL;  // 10 ms initial delay (100-ns units)
  SetWaitableTimer(timer, &due, /*lPeriod_ms=*/10, nullptr, nullptr, FALSE);

  timeBeginPeriod(10);

  // Drift compensation: never feed faster than real time, or the receiver's
  // jitter buffer fills and flushes.
  auto     feeder_start       = FClock::now();
  bool     feeder_start_valid = false;  // true after startup prebuffering
  int64_t  total_frames_del   = 0;      // frames delivered since prebuf end

  while (running_) {
    if (WaitForSingleObject(timer, /*timeout_ms=*/40) == WAIT_FAILED) break;
    if (!running_) break;

    std::fill(feed.begin(), feed.end(), int16_t{0});

    // More than one block ahead of real time: skip the tick entirely, so the
    // send rate stays at exactly the nominal sample rate.
    if (feeder_start_valid) {
      const auto   now_dc      = FClock::now();
      const double elapsed_sec =
          std::chrono::duration<double>(now_dc - feeder_start).count();
      const int64_t expected_frm =
          static_cast<int64_t>(elapsed_sec * sample_rate);
      if (total_frames_del >
          expected_frm + static_cast<int64_t>(frames_per_10ms)) {
        continue;
      }
    }

    {
      std::lock_guard<std::mutex> lock(ring_mutex_);

      // Hard cap: trim oldest frames to keep latency under 200 ms.
      if (ring_frames_avail_ > max_buffered) {
        const size_t drop = ring_frames_avail_ - max_buffered;
        ring_read_frame_ = (ring_read_frame_ + drop) % ring_capacity_frames_;
        ring_frames_avail_ -= drop;
      }

      // Startup pre-buffering: wait until the ring has 160 ms of audio.
      if (prebuffering) {
        if (ring_frames_avail_ >= target_prebuf) {
          prebuffering = false;
          feeder_start       = FClock::now();  // start drift clock NOW
          feeder_start_valid = true;
        } else {
          continue;  // still accumulating — skip CaptureFrame this tick
        }
      }

      // Consume up to 10 ms from the ring each tick.
      if (ring_frames_avail_ > 0) {
        const size_t to_copy =
            (ring_frames_avail_ < frames_per_10ms) ? ring_frames_avail_
                                                   : frames_per_10ms;
        for (size_t f = 0; f < to_copy; ++f) {
          const size_t rp = ring_read_frame_ * out_channels;
          std::memcpy(feed.data() + f * out_channels,
                      ring_buf_.data() + rp,
                      out_channels * sizeof(int16_t));
          ring_read_frame_ = (ring_read_frame_ + 1) % ring_capacity_frames_;
        }
        ring_frames_avail_ -= to_copy;
      }
    }

    if (sink_ != nullptr) {
      for (size_t i = 0; i < block.size(); ++i) {
        block[i] = static_cast<float>(feed[i]) / 32768.0f;
      }
      // The session owns the sample rate: it always receives 48 kHz stereo.
      sink_->PushInterleaved(block.data(), frames_per_10ms);
      total_frames_del += static_cast<int64_t>(frames_per_10ms);
    }
  }

  CancelWaitableTimer(timer);
  CloseHandle(timer);
  timeEndPeriod(10);
  if (task) AvRevertMmThreadCharacteristics(task);
  CoUninitialize();
}

}  // namespace novyse_screen_audio

#endif  // _WIN32
