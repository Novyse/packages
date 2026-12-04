#include <stdint.h>
#include <string.h>

#include <string>
#include <vector>

#include "screen_audio_capture.h"

// Dart reaches the capture through FFI: the plugin is already loaded in the
// process, so there is no channel and no codec.

#if defined(_WIN32)
#define NOVYSE_SCREEN_AUDIO_EXPORT __declspec(dllexport)
#elif defined(__GNUC__)
#define NOVYSE_SCREEN_AUDIO_EXPORT __attribute__((visibility("default")))
#else
#define NOVYSE_SCREEN_AUDIO_EXPORT
#endif

namespace {

novyse_screen_audio::ScreenAudioManager& Manager() {
  static novyse_screen_audio::ScreenAudioManager manager;
  return manager;
}

void Copy(const std::string& text, char* out, int32_t size) {
  if (out == nullptr || size <= 0) return;
  const size_t length =
      text.size() < static_cast<size_t>(size - 1) ? text.size()
                                                  : static_cast<size_t>(size - 1);
  if (length > 0) memcpy(out, text.data(), length);
  out[length] = '\0';
}

// Applications are few and names are short: hand-rolled JSON, no dependency.
std::string Escape(const std::string& text) {
  std::string out;
  out.reserve(text.size() + 2);
  for (const char c : text) {
    switch (c) {
      case '"':
        out += "\\\"";
        break;
      case '\\':
        out += "\\\\";
        break;
      case '\n':
        out += "\\n";
        break;
      case '\r':
        out += "\\r";
        break;
      case '\t':
        out += "\\t";
        break;
      default:
        out += c;
    }
  }
  return out;
}

}  // namespace

extern "C" {

// Fills the capabilities; returns 0 when the platform can capture at all.
NOVYSE_SCREEN_AUDIO_EXPORT int32_t novyse_screen_audio_capabilities(
    int32_t* desktop,
    int32_t* per_app,
    int32_t* excludes_self,
    char* note,
    int32_t note_size) {
  const novyse_screen_audio::ScreenAudioCapabilities capabilities =
      novyse_screen_audio::ScreenAudioCapabilitiesForPlatform();
  if (desktop != nullptr) *desktop = capabilities.desktop ? 1 : 0;
  if (per_app != nullptr) *per_app = capabilities.per_app ? 1 : 0;
  if (excludes_self != nullptr) *excludes_self = capabilities.excludes_self ? 1 : 0;
  Copy(capabilities.note, note, note_size);
  return capabilities.desktop ? 0 : 1;
}

// JSON array of {"id":..., "name":...}; returns the length it needs, so a
// short buffer is reported instead of silently truncated.
NOVYSE_SCREEN_AUDIO_EXPORT int32_t novyse_screen_audio_apps(char* out,
                                                            int32_t size) {
  const std::vector<novyse_screen_audio::ScreenAudioApp> apps =
      novyse_screen_audio::ScreenAudioAppsForPlatform();
  std::string json = "[";
  for (size_t i = 0; i < apps.size(); ++i) {
    if (i > 0) json += ',';
    json += "{\"id\":\"" + Escape(apps[i].id) + "\",\"name\":\"" +
            Escape(apps[i].name) + "\"}";
  }
  json += ']';
  Copy(json, out, size);
  return static_cast<int32_t>(json.size());
}

// kind: 0 desktop, 1 application, 2 window. Returns 0 on success.
NOVYSE_SCREEN_AUDIO_EXPORT int32_t novyse_screen_audio_start(
    int32_t kind,
    const char* id,
    uint32_t session,
    char* error,
    int32_t error_size) {
  novyse_screen_audio::ScreenAudioTarget target;
  switch (kind) {
    case 0:
      target.kind = novyse_screen_audio::ScreenAudioTargetKind::kDesktop;
      break;
    case 1:
      target.kind = novyse_screen_audio::ScreenAudioTargetKind::kApplication;
      break;
    case 2:
      target.kind = novyse_screen_audio::ScreenAudioTargetKind::kWindow;
      break;
    default:
      Copy("unknown target", error, error_size);
      return 2;
  }
  if (id != nullptr) target.id = id;

  std::string message;
  if (!Manager().Start(session, target, &message)) {
    Copy(message, error, error_size);
    return 1;
  }
  Copy("", error, error_size);
  return 0;
}

NOVYSE_SCREEN_AUDIO_EXPORT int32_t novyse_screen_audio_stop(uint32_t session) {
  return Manager().Stop(session) ? 0 : 1;
}

}  // extern "C"
