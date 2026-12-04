#include "capture_processor.h"

#include <stdint.h>
#include <stdio.h>
#include <string.h>

#if defined(_WIN32)
#include <windows.h>
#else
#include <dlfcn.h>
#include <unistd.h>
#endif

namespace {

typedef void (*capture_handler_fn)(float* samples, int32_t num_frames,
                                   int32_t sample_rate_hz, void* user_data);
typedef int32_t (*set_capture_handler_fn)(capture_handler_fn handler,
                                          void* user_data);

typedef struct nf_ctx nf_ctx;
typedef struct nf_config {
  uint32_t mode;
  uint32_t in_rate;
  uint32_t in_channels;
  uint32_t target_rate;
  const char* model_dir;
} nf_config;
typedef nf_ctx* (*nf_create_fn)(const nf_config*);
typedef int32_t (*nf_process_s16_fn)(nf_ctx*, float*, uint32_t, uint32_t);
typedef void (*nf_attach_fn)(nf_ctx*);

constexpr int32_t kRate = 48000;

nf_ctx* g_ctx = nullptr;
nf_process_s16_fn g_process = nullptr;

void Process(float* samples, int32_t num_frames, int32_t sample_rate_hz,
             void* /*user_data*/) {
  if (samples == nullptr || num_frames <= 0 || g_ctx == nullptr ||
      g_process == nullptr) {
    return;
  }
  if (sample_rate_hz != kRate) {
    // Resampling on the audio thread is worse than no filter: pass the frame
    // through and say it once.
    static bool warned = false;
    if (!warned) {
      warned = true;
      fprintf(stderr,
              "[NovyseAudio] capture rate %d Hz not supported, filter off\n",
              sample_rate_hz);
    }
    return;
  }
  // One deinterleaved plane: the module hands capture post-processing mono.
  g_process(g_ctx, samples, static_cast<uint32_t>(num_frames), 1);
}

#if defined(_WIN32)

HMODULE OpenBundleLibrary(const char* name) {
  static char directory[4096] = {0};
  if (directory[0] == '\0') {
    char executable[4096] = {0};
    const DWORD length =
        GetModuleFileNameA(nullptr, executable, sizeof(executable) - 1);
    if (length > 0) {
      executable[length] = '\0';
      strcpy_s(directory, sizeof(directory), executable);
      char* slash = strrchr(directory, '\\');
      if (slash != nullptr) *slash = '\0';
    }
  }
  // Plugins live next to the executable on Windows, the crate too.
  char path[4096];
  snprintf(path, sizeof(path), "%s\\%s", directory, name);
  if (HMODULE handle = LoadLibraryA(path)) return handle;
  return LoadLibraryA(name);
}

void* Resolve(HMODULE module, const char* symbol) {
  return reinterpret_cast<void*>(GetProcAddress(module, symbol));
}

#else

void* OpenBundleLibrary(const char* name) {
  static char directory[4096] = {0};
  if (directory[0] == '\0') {
    char executable[4096] = {0};
    const ssize_t length =
        readlink("/proc/self/exe", executable, sizeof(executable) - 1);
    if (length > 0) {
      executable[length] = '\0';
      strncpy(directory, executable, sizeof(directory) - 1);
      char* slash = strrchr(directory, '/');
      if (slash != nullptr) *slash = '\0';
    }
  }
  // The bundle layout first: <bundle>/lib/<name>. Trusting RUNPATH alone
  // breaks as soon as the bundle is moved.
  char path[4096];
  snprintf(path, sizeof(path), "%s/lib/%s", directory, name);
  if (void* handle = dlopen(path, RTLD_NOW | RTLD_LOCAL)) return handle;
  return dlopen(name, RTLD_NOW | RTLD_LOCAL);
}

void* Resolve(void* module, const char* symbol) { return dlsym(module, symbol); }

#endif

}  // namespace

void novyse_capture_processor_install() {
  static bool installed = false;
  if (installed) return;
  installed = true;

#if defined(_WIN32)
  const char* plugin_name = "flutter_webrtc_plugin.dll";
  const char* crate_name = "novyse_audio.dll";
#else
  const char* plugin_name = "libflutter_webrtc_plugin.so";
  const char* crate_name = "libnovyse_audio.so";
#endif

  auto* plugin = OpenBundleLibrary(plugin_name);
  if (plugin == nullptr) {
    fprintf(stderr, "[NovyseAudio] %s not loaded, filter off\n", plugin_name);
    return;
  }
  auto set_handler = reinterpret_cast<set_capture_handler_fn>(
      Resolve(plugin, "flutter_webrtc_set_capture_handler"));
  if (set_handler == nullptr) {
    fprintf(stderr, "[NovyseAudio] plugin has no capture hook, filter off\n");
    return;
  }

  auto* crate = OpenBundleLibrary(crate_name);
  if (crate == nullptr) {
    fprintf(stderr, "[NovyseAudio] %s not loaded, filter off\n", crate_name);
    return;
  }
  auto create = reinterpret_cast<nf_create_fn>(Resolve(crate, "nf_create"));
  auto attach = reinterpret_cast<nf_attach_fn>(Resolve(crate, "nf_global_attach"));
  auto process = reinterpret_cast<nf_process_s16_fn>(
      Resolve(crate, "nf_process_s16_inplace"));
  if (create == nullptr || attach == nullptr || process == nullptr) {
    fprintf(stderr, "[NovyseAudio] %s ABI does not match, filter off\n",
            crate_name);
    return;
  }

  // Created here, before any capture, so the audio thread never allocates.
  // The node starts off: Dart selects it through `nf_set_mode_global`.
  const nf_config config = {0, kRate, 1, kRate, nullptr};
  nf_ctx* ctx = create(&config);
  if (ctx == nullptr) {
    fprintf(stderr, "[NovyseAudio] node not created, filter off\n");
    return;
  }
  attach(ctx);
  g_ctx = ctx;
  g_process = process;

  const int32_t status = set_handler(Process, nullptr);
  fprintf(stderr, "[NovyseAudio] capture node %s (status %d)\n",
          status == 0 ? "installed" : "waiting for the peer connection",
          status);
}
