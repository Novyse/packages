#import <Foundation/Foundation.h>
#import <WebRTC/WebRTC.h>

// The node WebRTC runs on the captured audio, before Opus.
@interface NovyseAudioProcessing : NSObject <RTCAudioCustomProcessingDelegate>

- (instancetype)init;

@end
