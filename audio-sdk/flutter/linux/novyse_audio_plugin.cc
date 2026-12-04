#include "novyse_audio/novyse_audio_plugin.h"

#include <flutter_linux/flutter_linux.h>

#include "../src/capture_processor.h"

FLUTTER_PLUGIN_EXPORT void novyse_audio_plugin_register_with_registrar(
    FlPluginRegistrar* registrar) {
  (void)registrar;
  novyse_capture_processor_install();
}
