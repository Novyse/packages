#import "NovyseAudioPlugin.h"

#import "NovyseAudioProcessing.h"

// Registers the node on flutter_webrtc's capture path.
@implementation NovyseAudioPlugin

+ (void)registerWithRegistrar:(NSObject<FlutterPluginRegistrar> *)registrar {
  (void)registrar;
  Class audioManagerClass = NSClassFromString(@"AudioManager");
  if (audioManagerClass == Nil) return;
  id shared = [audioManagerClass performSelector:@selector(sharedInstance)];
  if (shared == nil) return;
  id adapter = [shared valueForKey:@"capturePostProcessingAdapter"];
  if (adapter == nil) return;
  NovyseAudioProcessing *processing = [[NovyseAudioProcessing alloc] init];
  SEL add = NSSelectorFromString(@"addProcessing:");
  if (![adapter respondsToSelector:add]) return;
  [adapter performSelector:add withObject:processing];
  // The adapter keeps the processor for the process lifetime.
  CFBridgingRetain(processing);
}

@end
