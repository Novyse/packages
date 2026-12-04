#import "ScreenAudioCapture.h"

#import <CoreGraphics/CoreGraphics.h>
#import <CoreAudio/CoreAudioTypes.h>
#import <CoreMedia/CoreMedia.h>

#include <unistd.h>

#if __has_include(<ScreenCaptureKit/ScreenCaptureKit.h>)
#import <ScreenCaptureKit/ScreenCaptureKit.h>
#define NOVYSE_HAVE_SCK 1
#endif

#include <atomic>
#include <chrono>
#include <cstring>
#include <memory>
#include <mutex>
#include <string>
#include <thread>
#include <vector>

#include "media_stream_interface.h"
#include "rtc_base/ref_count.h"

// Set to 0 to build macOS without screen audio (the option then reports itself
// unavailable), in case a future WebRTC-SDK stops matching the private hooks.
#ifndef NOVYSE_MACOS_SCREEN_AUDIO
#define NOVYSE_MACOS_SCREEN_AUDIO 1
#endif

#if NOVYSE_MACOS_SCREEN_AUDIO && defined(NOVYSE_HAVE_SCK)

// Private WebRTC hooks, declared here because WebRTC-SDK ships the ObjC
// implementation without a public header, as the plugin already does for
// RTCAudioSource+Private.h. Both are probed at runtime: an SDK without them
// degrades to "no screen audio" instead of crashing.
@interface RTCPeerConnectionFactory (NovyseScreenAudio)
- (rtc::scoped_refptr<webrtc::PeerConnectionFactoryInterface>)nativeFactory;
@end

@interface RTCAudioTrack (NovyseScreenAudio)
- (instancetype)initWithNativeAudioTrack:
    (rtc::scoped_refptr<webrtc::AudioTrackInterface>)nativeAudioTrack;
@end

namespace {

constexpr int kSampleRate = 48000;
constexpr size_t kChannels = 2;
constexpr size_t kFramesPer10ms = kSampleRate / 100;
constexpr size_t kRingFrames = kSampleRate;  // one second of headroom

// Fed by ScreenCaptureKit: libwebrtc registers the send stream as a sink here,
// so pushing a frame delivers it to every sink.
class ScreenAudioSource : public webrtc::AudioSourceInterface {
 public:
  void AddRef() const override { refs_.fetch_add(1, std::memory_order_relaxed); }

  rtc::RefCountReleaseStatus Release() const override {
    if (refs_.fetch_sub(1, std::memory_order_acq_rel) == 1) {
      delete this;
      return rtc::RefCountReleaseStatus::kDroppedLastRef;
    }
    return rtc::RefCountReleaseStatus::kOtherRefsRemained;
  }

  SourceState state() const override { return kLive; }
  bool remote() const override { return false; }

  // Screen audio is content: none of the voice processing applies.
  const cricket::AudioOptions& options() const override {
    static const cricket::AudioOptions kOptions;
    return kOptions;
  }

  void SetVolume(double /*volume*/) override {}
  void RegisterAudioObserver(AudioObserver* /*observer*/) override {}
  void UnregisterAudioObserver(AudioObserver* /*observer*/) override {}

  void AddSink(webrtc::AudioTrackSinkInterface* sink) override {
    std::lock_guard<std::mutex> lock(mutex_);
    for (auto* existing : sinks_) {
      if (existing == sink) return;
    }
    sinks_.push_back(sink);
  }

  void RemoveSink(webrtc::AudioTrackSinkInterface* sink) override {
    std::lock_guard<std::mutex> lock(mutex_);
    for (auto it = sinks_.begin(); it != sinks_.end(); ++it) {
      if (*it == sink) {
        sinks_.erase(it);
        return;
      }
    }
  }

  void Push(const float* interleaved, size_t frames) {
    std::vector<webrtc::AudioTrackSinkInterface*> sinks;
    {
      std::lock_guard<std::mutex> lock(mutex_);
      sinks = sinks_;
    }
    for (auto* sink : sinks) {
      sink->OnData(interleaved, /*bits_per_sample=*/32, kSampleRate,
                   kChannels, frames);
    }
  }

 private:
  mutable std::atomic<int> refs_{1};
  std::mutex mutex_;
  std::vector<webrtc::AudioTrackSinkInterface*> sinks_;
};

}  // namespace

// One capture: ScreenCaptureKit stream + ring + 10 ms feeder.
@interface NovyseScreenAudioStream : NSObject <SCStreamOutput>
@end

@implementation NovyseScreenAudioStream {
#if defined(NOVYSE_HAVE_SCK)
  SCStream* _stream API_AVAILABLE(macos(12.3));
#endif
  rtc::scoped_refptr<ScreenAudioSource> _source;
  std::thread _feeder;
  std::atomic<bool> _running;
  std::mutex _ringMutex;
  std::vector<float> _ring;
  size_t _read;
  size_t _count;
  dispatch_queue_t _queue;
}

- (instancetype)initWithSource:(rtc::scoped_refptr<ScreenAudioSource>)source {
  self = [super init];
  if (self) {
    _source = source;
    _running.store(false);
    _ring.assign(kRingFrames * kChannels, 0.0f);
    _read = 0;
    _count = 0;
    _queue = dispatch_queue_create("com.novyse.screen.audio",
                                   DISPATCH_QUEUE_SERIAL);
  }
  return self;
}

- (void)dealloc {
  [self stop];
}

- (BOOL)startWithFilter:(SCContentFilter*)filter
               config:(SCStreamConfiguration*)config
                error:(NSString**)error API_AVAILABLE(macos(12.3)) {
  _stream = [[SCStream alloc] initWithFilter:filter configuration:config delegate:nil];
  NSError* addError = nil;
  if (![_stream addStreamOutput:self
                           type:SCStreamOutputTypeAudio
             sampleHandlerQueue:_queue
                          error:&addError]) {
    if (error) *error = addError.localizedDescription ?: @"audio output refused";
    return NO;
  }

  dispatch_semaphore_t started = dispatch_semaphore_create(0);
  __block NSError* startError = nil;
  [_stream startCaptureWithCompletionHandler:^(NSError* _Nullable e) {
    startError = e;
    dispatch_semaphore_signal(started);
  }];
  dispatch_semaphore_wait(started, dispatch_time(DISPATCH_TIME_NOW, 5 * NSEC_PER_SEC));
  if (startError != nil) {
    if (error) *error = startError.localizedDescription;
    return NO;
  }

  _running.store(true);
  _feeder = std::thread([self] { [self feed]; });
  return YES;
}

- (void)stop {
  if (!_running.exchange(false)) {
    if (_stream != nil) {
      SCStream* stream = _stream;
      _stream = nil;
      [stream stopCaptureWithCompletionHandler:^(NSError* _Nullable e) {}];
    }
    return;
  }
  if (_feeder.joinable()) _feeder.join();
  if (_stream != nil) {
    SCStream* stream = _stream;
    _stream = nil;
    [stream stopCaptureWithCompletionHandler:^(NSError* _Nullable e) {}];
  }
  _source = nullptr;
}

// Wall-clock paced, like the desktop session feeder: ScreenCaptureKit delivers
// buffers of its own size, the encoder gets 10 ms.
- (void)feed {
  std::vector<float> block(kFramesPer10ms * kChannels, 0.0f);
  auto next = std::chrono::steady_clock::now();
  const auto period = std::chrono::milliseconds(10);
  while (_running.load(std::memory_order_relaxed)) {
    next += period;
    std::this_thread::sleep_until(next);
    if (!_running.load(std::memory_order_relaxed)) break;
    const auto now = std::chrono::steady_clock::now();
    if (now - next > std::chrono::milliseconds(100)) next = now;

    std::fill(block.begin(), block.end(), 0.0f);
    {
      std::lock_guard<std::mutex> lock(_ringMutex);
      const size_t take = std::min(kFramesPer10ms, _count);
      const size_t first = std::min(take, kRingFrames - _read);
      std::memcpy(block.data(), _ring.data() + _read * kChannels,
                  first * kChannels * sizeof(float));
      if (first < take) {
        std::memcpy(block.data() + first * kChannels, _ring.data(),
                    (take - first) * kChannels * sizeof(float));
      }
      _read = (_read + take) % kRingFrames;
      _count -= take;
    }
    if (_source.get() != nullptr) _source->Push(block.data(), kFramesPer10ms);
  }
}

- (void)appendFrames:(const float*)samples count:(size_t)frames {
  if (samples == nullptr || frames == 0) return;
  std::lock_guard<std::mutex> lock(_ringMutex);
  if (frames > kRingFrames) {
    samples += (frames - kRingFrames) * kChannels;
    frames = kRingFrames;
    _count = 0;
    _read = 0;
  }
  if (_count + frames > kRingFrames) {
    const size_t overflow = _count + frames - kRingFrames;
    _read = (_read + overflow) % kRingFrames;
    _count -= overflow;
  }
  const size_t write = (_read + _count) % kRingFrames;
  const size_t first = std::min(frames, kRingFrames - write);
  std::memcpy(_ring.data() + write * kChannels, samples,
              first * kChannels * sizeof(float));
  if (first < frames) {
    std::memcpy(_ring.data(), samples + first * kChannels,
                (frames - first) * kChannels * sizeof(float));
  }
  _count += frames;
}

- (void)stream:(SCStream*)stream
    didOutputSampleBuffer:(CMSampleBufferRef)sampleBuffer
                   ofType:(SCStreamOutputType)type API_AVAILABLE(macos(12.3)) {
  if (type != SCStreamOutputTypeAudio) return;

  CMBlockBufferRef block = CMSampleBufferGetDataBuffer(sampleBuffer);
  if (block == NULL) return;

  size_t length = 0;
  char* data = NULL;
  if (CMBlockBufferGetDataPointer(block, 0, NULL, &length, &data) != noErr ||
      data == NULL) {
    return;
  }

  // ScreenCaptureKit delivers non-interleaved float32: one plane per channel.
  const AudioStreamBasicDescription* format =
      CMAudioFormatDescriptionGetStreamBasicDescription(
          CMSampleBufferGetFormatDescription(sampleBuffer));
  if (format != NULL && format->mFormatFlags & kAudioFormatFlagIsNonInterleaved &&
      format->mChannelsPerFrame > 1) {
    const size_t frames = length / sizeof(float);
    const size_t channels = format->mChannelsPerFrame;
    std::vector<float> interleaved(frames * kChannels, 0.0f);
    const float* left = reinterpret_cast<const float*>(data);
    const float* right = channels > 1 ? left + frames : left;
    for (size_t i = 0; i < frames; ++i) {
      interleaved[i * kChannels] = left[i];
      interleaved[i * kChannels + 1] = right[i];
    }
    [self appendFrames:interleaved.data() count:frames];
    return;
  }

  [self appendFrames:reinterpret_cast<const float*>(data)
               count:length / (sizeof(float) * kChannels)];
}

@end

@implementation ScreenAudioCapture

+ (NSMutableDictionary<NSString*, NSString*>*)liveTrackIds {
  static NSMutableDictionary* ids = nil;
  static dispatch_once_t once;
  dispatch_once(&once, ^{
    ids = [NSMutableDictionary dictionary];
  });
  return ids;
}

+ (NSString*)trackIdForStream:(NSString*)streamId {
  return [self liveTrackIds][streamId];
}

+ (NSMutableDictionary<NSString*, NovyseScreenAudioStream*>*)liveStreams {
  static NSMutableDictionary* streams = nil;
  static dispatch_once_t once;
  dispatch_once(&once, ^{
    streams = [NSMutableDictionary dictionary];
  });
  return streams;
}

+ (BOOL)privateHooksAvailable:(RTCPeerConnectionFactory*)factory {
  return [factory respondsToSelector:@selector(nativeFactory)] &&
         [RTCAudioTrack instancesRespondToSelector:
                             @selector(initWithNativeAudioTrack:)];
}

+ (BOOL)available {
  if (@available(macOS 13.0, *)) {
    return [self privateHooksAvailable:[[RTCPeerConnectionFactory alloc] init]];
  }
  return NO;
}

+ (NSArray<NSDictionary*>*)apps {
  if (@available(macOS 13.0, *)) {
    __block NSArray<SCRunningApplication*>* applications = nil;
    dispatch_semaphore_t done = dispatch_semaphore_create(0);
    [SCShareableContent
        getShareableContentExcludingDesktopWindows:NO
                               onScreenWindowsOnly:NO
                                 completionHandler:^(SCShareableContent* content,
                                                     NSError* error) {
                                   applications = content.applications;
                                   dispatch_semaphore_signal(done);
                                 }];
    dispatch_semaphore_wait(done, dispatch_time(DISPATCH_TIME_NOW, 5 * NSEC_PER_SEC));
    NSMutableArray* out = [NSMutableArray array];
    for (SCRunningApplication* app in applications) {
      if (app.bundleIdentifier.length == 0) continue;
      if (app.processID == getpid()) continue;
      [out addObject:@{
        @"id" : app.bundleIdentifier,
        @"name" : app.applicationName.length > 0 ? app.applicationName
                                                 : app.bundleIdentifier
      }];
    }
    return out;
  }
  return @[];
}

// The video picker gives a window number: ScreenCaptureKit wants the app that
// owns it, and the window list is the only bridge between the two.
+ (pid_t)pidForWindow:(NSString*)windowId {
  const char* raw = windowId.UTF8String;
  if (raw == NULL) return -1;
  // Base 0: decimal from the capturer, and an 0x prefix in some window lists.
  const unsigned long parsed = strtoul(raw, NULL, 0);
  const unsigned int number = (unsigned int)parsed;
  NSArray* windows = CFBridgingRelease(CGWindowListCopyWindowInfo(
      kCGWindowListOptionIncludingWindow, number));
  if (windows.count == 0) return -1;
  NSNumber* pid = windows.firstObject[(id)kCGWindowOwnerPID];
  return pid != nil ? pid.intValue : -1;
}

+ (NSDictionary*)startWithTarget:(NSString*)target
                            appId:(NSString*)appId
                          factory:(RTCPeerConnectionFactory*)factory
                            error:(NSString**)error {
  if (@available(macOS 13.0, *)) {
    if (![self privateHooksAvailable:factory]) {
      if (error) *error = @"this WebRTC build has no custom audio source hook";
      return nil;
    }

    __block SCShareableContent* content = nil;
    __block NSError* contentError = nil;
    dispatch_semaphore_t done = dispatch_semaphore_create(0);
    [SCShareableContent
        getShareableContentExcludingDesktopWindows:NO
                               onScreenWindowsOnly:NO
                                 completionHandler:^(SCShareableContent* c,
                                                     NSError* e) {
                                   content = c;
                                   contentError = e;
                                   dispatch_semaphore_signal(done);
                                 }];
    dispatch_semaphore_wait(done, dispatch_time(DISPATCH_TIME_NOW, 5 * NSEC_PER_SEC));
    if (content == nil || content.displays.count == 0) {
      if (error) {
        *error = contentError.localizedDescription
                     ?: @"screen recording permission missing";
      }
      return nil;
    }

    SCDisplay* display = content.displays.firstObject;
    SCContentFilter* filter = nil;
    NSArray<SCRunningApplication*>* apps = content.applications;

    if ([target isEqualToString:@"app"] || [target isEqualToString:@"window"]) {
      pid_t pid = -1;
      if ([target isEqualToString:@"window"]) {
        pid = [self pidForWindow:appId];
      }
      SCRunningApplication* match = nil;
      for (SCRunningApplication* app in apps) {
        const bool bundleMatches = [target isEqualToString:@"app"] &&
                                   [app.bundleIdentifier isEqualToString:appId];
        const bool pidMatches = pid > 0 && app.processID == pid;
        if (bundleMatches || pidMatches) {
          match = app;
          break;
        }
      }
      if (match == nil) {
        if (error) *error = @"application not found";
        return nil;
      }
      filter = [[SCContentFilter alloc] initWithDisplay:display
                                  includingApplications:@[ match ]
                                       exceptingWindows:@[]];
    } else {
      filter = [[SCContentFilter alloc] initWithDisplay:display
                                      excludingWindows:@[]];
    }

    SCStreamConfiguration* config = [SCStreamConfiguration new];
    config.capturesAudio = YES;
    config.excludesCurrentProcessAudio = YES;
    config.sampleRate = kSampleRate;
    config.channelCount = (int)kChannels;
    // Audio only: the smallest video surface ScreenCaptureKit accepts, so no
    // frame is ever scaled or encoded for this stream.
    config.width = 2;
    config.height = 2;
    config.minimumFrameInterval = CMTimeMake(1, 1);

    rtc::scoped_refptr<ScreenAudioSource> source(new ScreenAudioSource());
    auto* capture = [[NovyseScreenAudioStream alloc] initWithSource:source];
    NSString* failure = nil;
    if (![capture startWithFilter:filter config:config error:&failure]) {
      if (error) *error = failure ?: @"capture did not start";
      return nil;
    }

    const std::string streamId = [[[NSUUID UUID] UUIDString] UTF8String];
    const std::string trackId = [[[NSUUID UUID] UUIDString] UTF8String];
    rtc::scoped_refptr<webrtc::PeerConnectionFactoryInterface> native =
        [factory nativeFactory];
    rtc::scoped_refptr<webrtc::AudioTrackInterface> nativeTrack =
        native->CreateAudioTrack(trackId, source.get());
    if (nativeTrack.get() == nullptr) {
      [capture stop];
      if (error) *error = @"audio track creation failed";
      return nil;
    }

    RTCAudioTrack* track =
        [[RTCAudioTrack alloc] initWithNativeAudioTrack:nativeTrack];
    RTCMediaStream* stream = [factory mediaStreamWithStreamId:
                                          [NSString stringWithUTF8String:streamId.c_str()]];
    [stream addAudioTrack:track];

    [self liveStreams][[NSString stringWithUTF8String:streamId.c_str()]] = capture;
    [self liveTrackIds][[NSString stringWithUTF8String:streamId.c_str()]] =
        [NSString stringWithUTF8String:trackId.c_str()];
    return @{
      @"streamId" : [NSString stringWithUTF8String:streamId.c_str()],
      @"trackId" : [NSString stringWithUTF8String:trackId.c_str()],
      @"stream" : stream,
      @"track" : track,
    };
  }

  if (error) *error = @"screen audio needs macOS 13 or later";
  return nil;
}

+ (BOOL)stopWithStreamId:(NSString*)streamId {
  NovyseScreenAudioStream* capture = [self liveStreams][streamId];
  if (capture == nil) return NO;
  [capture stop];
  [[self liveStreams] removeObjectForKey:streamId];
  [[self liveTrackIds] removeObjectForKey:streamId];
  return YES;
}

@end

#else  // !NOVYSE_MACOS_SCREEN_AUDIO || !NOVYSE_HAVE_SCK

@implementation ScreenAudioCapture

+ (BOOL)available {
  return NO;
}

+ (NSArray<NSDictionary*>*)apps {
  return @[];
}

+ (NSDictionary*)startWithTarget:(NSString*)target
                            appId:(NSString*)appId
                          factory:(RTCPeerConnectionFactory*)factory
                            error:(NSString**)error {
  if (error) *error = @"screen audio is not built for this target";
  return nil;
}

+ (NSString*)trackIdForStream:(NSString*)streamId {
  return nil;
}

+ (BOOL)stopWithStreamId:(NSString*)streamId {
  return NO;
}

@end

#endif
