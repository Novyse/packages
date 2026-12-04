#include "screen_audio_bridge.h"

#include <stdio.h>
#include <string.h>

#if defined(_WIN32)
#include <windows.h>
#else
#include <dlfcn.h>
#include <unistd.h>
#endif

namespace novyse_screen_audio {
namespace {

typedef int32_t (*push_fn)(uint32_t session,
                           const float* samples,
                           int32_t frames,
                           int32_t sample_rate,
                           int32_t channels);

#if defined(_WIN32)

void* OpenBundleLibrary(const char* name) {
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
  // Plugins live next to the executable on Windows.
  char path[4096];
  snprintf(path, sizeof(path), "%s\\%s", directory, name);
  if (HMODULE handle = LoadLibraryA(path)) return handle;
  return LoadLibraryA(name);
}

void* Resolve(void* module, const char* symbol) {
  return reinterpret_cast<void*>(GetProcAddress(
      static_cast<HMODULE>(module), symbol));
}

#else

void* OpenBundleLibrary(const char* name) {
  static char directory[4096] = {0};
  if (directory[0] == '\0') {
    char executable[4096] = {0};
    const ssize_t length = readlink("/proc/self/exe", executable,
                                    sizeof(executable) - 1);
    if (length > 0) {
      executable[length] = '\0';
      strncpy(directory, executable, sizeof(directory) - 1);
      char* slash = strrchr(directory, '/');
      if (slash != nullptr) *slash = '\0';
    }
  }
  // The bundle layout first: <bundle>/lib/<name>.
  char path[4096];
  snprintf(path, sizeof(path), "%s/lib/%s", directory, name);
  if (void* handle = dlopen(path, RTLD_NOW | RTLD_LOCAL)) return handle;
  return dlopen(name, RTLD_NOW | RTLD_LOCAL);
}

void* Resolve(void* module, const char* symbol) { return dlsym(module, symbol); }

#endif

push_fn g_push = nullptr;
bool g_tried = false;

void Load() {
  if (g_tried) return;
  g_tried = true;
#if defined(_WIN32)
  const char* names[] = {"flutter_webrtc_plugin.dll", "flutter_webrtc.dll"};
#elif defined(__APPLE__)
  const char* names[] = {"flutter_webrtc.framework/flutter_webrtc",
                         "libflutter_webrtc_plugin.dylib", "flutter_webrtc"};
#else
  const char* names[] = {"libflutter_webrtc_plugin.so", "libflutter_webrtc.so"};
#endif
  for (const char* name : names) {
    void* module = OpenBundleLibrary(name);
    if (module == nullptr) continue;
    void* symbol = Resolve(module, "flutter_webrtc_screen_audio_push");
    if (symbol == nullptr) continue;
    g_push = reinterpret_cast<push_fn>(symbol);
    return;
  }
  fprintf(stderr,
          "[NovyseAudio] screen audio track hook not found, capture is "
          "silent\n");
}

}  // namespace

bool PushToWebRTCTrack(uint32_t session,
                       const float* samples,
                       size_t frames,
                       int32_t sample_rate,
                       int32_t channels) {
  Load();
  if (g_push == nullptr || samples == nullptr || frames == 0) return false;
  return g_push(session, samples, static_cast<int32_t>(frames), sample_rate,
                channels) == 0;
}

}  // namespace novyse_screen_audio
