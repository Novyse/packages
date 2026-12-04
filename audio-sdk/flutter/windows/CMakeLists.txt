cmake_minimum_required(VERSION 3.14)
set(PROJECT_NAME "novyse_audio")
project(${PROJECT_NAME} LANGUAGES CXX)

set(CMAKE_CXX_STANDARD 17)

get_filename_component(NOVYSE_AUDIO_PLUGIN_DIR
  "${CMAKE_CURRENT_SOURCE_DIR}/.." REALPATH)
set(NOVYSE_AUDIO_CRATE "${NOVYSE_AUDIO_PLUGIN_DIR}/../rust")
set(NOVYSE_AUDIO_LIB "${NOVYSE_AUDIO_CRATE}/target/release/novyse_audio.dll")
if(EXISTS "${NOVYSE_AUDIO_CRATE}/Cargo.toml")
  execute_process(
    COMMAND cargo build --release --manifest-path "${NOVYSE_AUDIO_CRATE}/Cargo.toml"
    RESULT_VARIABLE NOVYSE_AUDIO_RESULT
    OUTPUT_QUIET
  )
  if(NOT NOVYSE_AUDIO_RESULT EQUAL 0 OR NOT EXISTS "${NOVYSE_AUDIO_LIB}")
    message(WARNING "novyse_audio: cargo build failed, noise reduction will be unavailable")
  endif()
else()
  message(WARNING "novyse_audio: crate not found, noise reduction will be unavailable")
endif()

set(PLUGIN_NAME "${PROJECT_NAME}_plugin")

add_library(${PLUGIN_NAME} SHARED
  "novyse_audio_plugin.cc"
  "${CMAKE_CURRENT_SOURCE_DIR}/../src/capture_processor.cc"
  "${CMAKE_CURRENT_SOURCE_DIR}/../src/screen_audio/screen_audio_capture.cc"
  "${CMAKE_CURRENT_SOURCE_DIR}/../src/screen_audio/screen_audio_bridge.cc"
  "${CMAKE_CURRENT_SOURCE_DIR}/../src/screen_audio/screen_audio_api.cc"
  "${CMAKE_CURRENT_SOURCE_DIR}/../src/screen_audio/windows/application_loopback_capturer.cc"
  "${CMAKE_CURRENT_SOURCE_DIR}/../src/screen_audio/windows/screen_audio_apps.cc"
  "${CMAKE_CURRENT_SOURCE_DIR}/../src/screen_audio/windows/screen_audio_backend.cc"
)

apply_standard_settings(${PLUGIN_NAME})

target_compile_definitions(${PLUGIN_NAME} PRIVATE FLUTTER_PLUGIN_IMPL)

target_include_directories(${PLUGIN_NAME} INTERFACE
  "${CMAKE_CURRENT_SOURCE_DIR}/include"
)
target_include_directories(${PLUGIN_NAME} PRIVATE
  "${CMAKE_CURRENT_SOURCE_DIR}/include"
  "${CMAKE_CURRENT_SOURCE_DIR}/../src"
)

# WASAPI process loopback (Windows 10 2004+) and the COM session enumeration.
target_include_directories(${PLUGIN_NAME} PRIVATE
  "${CMAKE_CURRENT_SOURCE_DIR}/../src/screen_audio"
  "${CMAKE_CURRENT_SOURCE_DIR}/../src/screen_audio/windows")
target_link_libraries(${PLUGIN_NAME} PRIVATE ole32 oleaut32 uuid avrt mmdevapi)

target_link_libraries(${PLUGIN_NAME} PRIVATE flutter flutter_wrapper_plugin)

# Installed by the app next to the other plugin libraries, which on Windows is
# the bundle directory itself.
if(EXISTS "${NOVYSE_AUDIO_LIB}")
  set(novyse_audio_bundled_libraries
    "${NOVYSE_AUDIO_LIB}"
    PARENT_SCOPE)
  install(FILES "${NOVYSE_AUDIO_LIB}"
    DESTINATION "${INSTALL_BUNDLE_LIB_DIR}"
    COMPONENT Runtime)
else()
  set(novyse_audio_bundled_libraries PARENT_SCOPE)
endif()

install(TARGETS ${PLUGIN_NAME}
  ARCHIVE DESTINATION "${INSTALL_BUNDLE_LIB_DIR}"
  COMPONENT Runtime)
