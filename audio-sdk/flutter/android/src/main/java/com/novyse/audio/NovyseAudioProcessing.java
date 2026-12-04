package com.novyse.audio;

import com.cloudwebrtc.webrtc.audio.AudioProcessingAdapter;

import java.nio.ByteBuffer;

public class NovyseAudioProcessing
    implements AudioProcessingAdapter.ExternalAudioFrameProcessing {

  static {
    System.loadLibrary("novyse_audio");
  }

  private static native long nativeCreate();

  private static native void nativeProcess(long context, ByteBuffer buffer, int numFrames);

  private static native void nativeDestroy(long context);

  /** Created once, before the capture starts: nothing allocates per frame. */
  private volatile long context;

  @Override
  public void initialize(int sampleRateHz, int numChannels) {
    final long previous = context;
    context = nativeCreate();
    if (previous != 0) nativeDestroy(previous);
  }

  @Override
  public void reset(int newRate) {}

  /** Runs on the audio thread: no allocation, no lock, no I/O. */
  @Override
  public void process(int numBands, int numFrames, ByteBuffer buffer) {
    final long current = context;
    if (current == 0 || buffer == null || numFrames <= 0) return;
    nativeProcess(current, buffer, numFrames);
  }
}
