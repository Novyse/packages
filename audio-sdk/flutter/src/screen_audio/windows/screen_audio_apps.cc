#if defined(_WIN32)

#include <windows.h>

#include <audiopolicy.h>
#include <mmdeviceapi.h>

#include <cctype>
#include <string>
#include <vector>

#include "screen_audio_capture.h"

// Which applications are playing right now. Silent sessions are skipped:
// "share Spotify" only makes sense while Spotify is being heard.

namespace novyse_screen_audio {

namespace {

std::string Utf8FromWide(const wchar_t* wide) {
  if (wide == nullptr) return std::string();
  const int size = WideCharToMultiByte(CP_UTF8, 0, wide, -1, nullptr, 0,
                                       nullptr, nullptr);
  if (size <= 1) return std::string();
  std::string out(static_cast<size_t>(size - 1), '\0');
  WideCharToMultiByte(CP_UTF8, 0, wide, -1, out.data(), size, nullptr, nullptr);
  return out;
}

// "C:\Program Files\Spotify\spotify.exe" -> "spotify"
std::string BaseName(const std::string& path) {
  const size_t slash = path.find_last_of("\\/");
  std::string name = slash == std::string::npos ? path : path.substr(slash + 1);
  const size_t dot = name.find_last_of('.');
  if (dot != std::string::npos && dot > 0) name = name.substr(0, dot);
  if (name.empty()) name = "Application";
  if (name.size() > 1) name[0] = static_cast<char>(toupper(name[0]));
  return name;
}

std::string ProcessName(DWORD pid) {
  HANDLE process =
      OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, pid);
  if (process == nullptr) return std::string();
  wchar_t path[MAX_PATH * 2] = {0};
  DWORD size = static_cast<DWORD>(sizeof(path) / sizeof(path[0]));
  std::string name;
  if (QueryFullProcessImageNameW(process, 0, path, &size) != 0) {
    name = BaseName(Utf8FromWide(path));
  }
  CloseHandle(process);
  return name;
}

}  // namespace

std::vector<ScreenAudioApp> ScreenAudioAppsForPlatform() {
  std::vector<ScreenAudioApp> apps;

  const HRESULT com = CoInitializeEx(nullptr, COINIT_MULTITHREADED);
  const bool uninitialize = SUCCEEDED(com);

  IMMDeviceEnumerator* enumerator = nullptr;
  IMMDevice* device = nullptr;
  IAudioSessionManager2* manager = nullptr;
  IAudioSessionEnumerator* sessions = nullptr;

  auto release_all = [&]() {
    if (sessions != nullptr) sessions->Release();
    if (manager != nullptr) manager->Release();
    if (device != nullptr) device->Release();
    if (enumerator != nullptr) enumerator->Release();
    if (uninitialize) CoUninitialize();
  };

  HRESULT hr = CoCreateInstance(__uuidof(MMDeviceEnumerator), nullptr,
                                CLSCTX_ALL, IID_PPV_ARGS(&enumerator));
  if (FAILED(hr)) {
    release_all();
    return apps;
  }
  hr = enumerator->GetDefaultAudioEndpoint(eRender, eConsole, &device);
  if (FAILED(hr)) {
    release_all();
    return apps;
  }
  hr = device->Activate(__uuidof(IAudioSessionManager2), CLSCTX_ALL, nullptr,
                        reinterpret_cast<void**>(&manager));
  if (FAILED(hr)) {
    release_all();
    return apps;
  }
  hr = manager->GetSessionEnumerator(&sessions);
  if (FAILED(hr)) {
    release_all();
    return apps;
  }

  int count = 0;
  sessions->GetCount(&count);
  const DWORD self = GetCurrentProcessId();
  for (int index = 0; index < count; ++index) {
    IAudioSessionControl* control = nullptr;
    if (FAILED(sessions->GetSession(index, &control)) || control == nullptr) {
      continue;
    }
    IAudioSessionControl2* control2 = nullptr;
    if (SUCCEEDED(control->QueryInterface(IID_PPV_ARGS(&control2))) &&
        control2 != nullptr) {
      DWORD pid = 0;
      AudioSessionState state = AudioSessionStateInactive;
      control2->GetProcessId(&pid);
      control2->GetState(&state);
      const bool system_sounds =
          control2->IsSystemSoundsSession() == S_OK;
      control2->Release();

      if (!system_sounds && pid != 0 && pid != self &&
          state != AudioSessionStateExpired) {
        ScreenAudioApp app;
        app.id = "win:pid:" + std::to_string(pid);
        app.name = ProcessName(pid);
        if (app.name.empty()) app.name = "Application " + std::to_string(pid);
        bool duplicate = false;
        for (const auto& existing : apps) {
          if (existing.id == app.id) {
            duplicate = true;
            break;
          }
        }
        if (!duplicate) apps.push_back(std::move(app));
      }
    }
    control->Release();
  }

  release_all();
  return apps;
}

}  // namespace novyse_screen_audio

#endif  // _WIN32
