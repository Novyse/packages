#include "novyse_audio/novyse_audio_plugin.h"

#include <flutter_windows.h>

#include "../src/capture_processor.h"

FLUTTER_PLUGIN_EXPORT void NovyseAudioPluginRegisterWithRegistrar(
    FlutterDesktopPluginRegistrarRef registrar) {
  (void)registrar;
  novyse_capture_processor_install();
}
