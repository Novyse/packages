#import "NovyseAudioProcessing.h"

#import "novyse_audio.h"

// WebRTC's audio processing module runs capture post-processing at 48 kHz:
// any other rate passes the frame through untouched instead of resampling on
// the audio thread.
static const int32_t kRate = 48000;

@implementation NovyseAudioProcessing {
  nf_ctx *_ctx;
}

- (instancetype)init {
  if (self = [super init]) {
    // Created once, before any capture: the audio thread never allocates.
    // The node starts off: Dart selects it through `nf_set_mode_global`.
    nf_config config = {0, kRate, 1, kRate, NULL};
    _ctx = nf_create(&config);
    if (_ctx != NULL) nf_global_attach(_ctx);
  }
  return self;
}

- (void)audioProcessingInitializeWithSampleRate:(size_t)sampleRateHz
                                        channels:(size_t)channels {
  (void)sampleRateHz;
  (void)channels;
}

// Runs on the audio thread: no allocation, no lock, no I/O.
- (void)audioProcessingProcess:(id<NovyseAudioBuffer>)audioBuffer {
  if (_ctx == NULL || audioBuffer == nil) return;
  const size_t numFrames = audioBuffer.frames;
  if (numFrames == 0) return;
  for (size_t channel = 0; channel < audioBuffer.channels; channel++) {
    float *samples = [audioBuffer rawBufferForChannel:channel];
    if (samples == NULL) continue;
    nf_process_s16_inplace(_ctx, samples, (uint32_t)numFrames, 1);
  }
}

- (void)audioProcessingRelease {
  if (_ctx != NULL) {
    nf_destroy(_ctx);
    _ctx = NULL;
  }
}

@end
