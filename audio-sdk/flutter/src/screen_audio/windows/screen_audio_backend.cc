#if defined(_WIN32)

#include <windows.h>
#include <winternl.h>

#include <iostream>
#include <memory>

#include "application_loopback_capturer.h"

namespace novyse_screen_audio {

namespace {

// ApplicationLoopback (and therefore both targets) needs Win10 2004 / build
// 19041. GetVersionEx lies without a manifest, RtlGetVersion does not.
bool ApplicationLoopbackAvailable() {
  static const bool available = [] {
    HMODULE ntdll = GetModuleHandleW(L"ntdll.dll");
    if (ntdll == nullptr) return false;
    using RtlGetVersionFn = LONG(WINAPI*)(PRTL_OSVERSIONINFOW);
    auto fn = reinterpret_cast<RtlGetVersionFn>(
        GetProcAddress(ntdll, "RtlGetVersion"));
    if (fn == nullptr) return false;
    RTL_OSVERSIONINFOW info{};
    info.dwOSVersionInfoSize = sizeof(info);
    if (fn(&info) != 0) return false;
    if (info.dwMajorVersion < 10) return false;
    if (info.dwMajorVersion == 10 && info.dwBuildNumber < 19041) return false;
    std::cerr << "[ScreenAudio] ApplicationLoopback available (build "
              << info.dwBuildNumber << ")\n";
    return true;
  }();
  return available;
}

}  // namespace

std::unique_ptr<ScreenAudioBackend> CreateScreenAudioBackend() {
  if (!ApplicationLoopbackAvailable()) return nullptr;
  return std::unique_ptr<ScreenAudioBackend>(
      new ApplicationLoopbackCapturer());
}

ScreenAudioCapabilities ScreenAudioCapabilitiesForPlatform() {
  ScreenAudioCapabilities caps;
  if (!ApplicationLoopbackAvailable()) {
    caps.note = "applications can only be captured on Windows 10 2004 (build 19041) or later";
    return caps;
  }
  caps.desktop = true;
  caps.per_app = true;
  // WASAPI process loopback excludes this process tree by construction.
  caps.excludes_self = true;
  return caps;
}

}  // namespace novyse_screen_audio

#endif  // _WIN32
