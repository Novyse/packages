#import <Foundation/Foundation.h>
#import <WebRTC/RTCAudioTrack.h>
#import <WebRTC/RTCMediaStream.h>
#import <WebRTC/RTCPeerConnectionFactory.h>

NS_ASSUME_NONNULL_BEGIN

// Screen-share audio on macOS through ScreenCaptureKit (13+): desktop minus
// this app, one bundle, or the application owning a window. The PCM goes into
// a custom WebRTC audio source, never through the microphone path.
@interface ScreenAudioCapture : NSObject

// macOS 13, ScreenCaptureKit present and the WebRTC hooks available.
+ (BOOL)available;

// Every running application: macOS can capture one even while it is silent.
+ (NSArray<NSDictionary*>*)apps;

// Creates the stream, the custom source and the track; nil plus |error| when
// the target cannot be captured.
+ (nullable NSDictionary*)startWithTarget:(NSString*)target
                                    appId:(nullable NSString*)appId
                                  factory:(RTCPeerConnectionFactory*)factory
                                    error:(NSString**)error;

+ (BOOL)stopWithStreamId:(NSString*)streamId;

// Track created for |streamId|, so the plugin can drop both from its maps.
+ (nullable NSString*)trackIdForStream:(NSString*)streamId;

@end

NS_ASSUME_NONNULL_END
