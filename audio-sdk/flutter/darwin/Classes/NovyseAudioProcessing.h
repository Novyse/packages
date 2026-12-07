#import <Foundation/Foundation.h>

// The plugin reaches flutter_webrtc exclusively through the Objective-C runtime:
// it must not import or link WebRTC, because flutter_webrtc may be built with
// either CocoaPods or Swift Package Manager. These mirror the WebRTC types the
// capture adapter passes in, under names local to this pod.
@protocol NovyseAudioBuffer <NSObject>
@property(nonatomic, readonly) size_t frames;
@property(nonatomic, readonly) size_t channels;
- (float *)rawBufferForChannel:(size_t)channel;
@end

// The node WebRTC runs on the captured audio, before Opus.
@interface NovyseAudioProcessing : NSObject

- (instancetype)init;

@end
