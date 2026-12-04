package com.novyse.audio;

import androidx.annotation.NonNull;

import com.cloudwebrtc.webrtc.FlutterWebRTCPlugin;
import com.cloudwebrtc.webrtc.audio.AudioProcessingController;

import io.flutter.embedding.engine.plugins.FlutterPlugin;

public class NovyseAudioPlugin implements FlutterPlugin {

  private NovyseAudioProcessing processing;

  @Override
  public void onAttachedToEngine(@NonNull FlutterPluginBinding binding) {
    final FlutterWebRTCPlugin webrtc = FlutterWebRTCPlugin.sharedSingleton;
    if (webrtc == null) return;
    final AudioProcessingController controller = webrtc.getAudioProcessingController();
    if (controller == null) return;
    processing = new NovyseAudioProcessing();
    controller.capturePostProcessing.addProcessor(processing);
  }

  @Override
  public void onDetachedFromEngine(@NonNull FlutterPluginBinding binding) {
    processing = null;
  }
}
