
crate = File.expand_path('../../rust', File.realpath(File.dirname(__FILE__)))
library = "#{crate}/target/framework/libnovyse_audio.a"

Pod::Spec.new do |s|
  s.name             = 'novyse_audio'
  s.version          = '0.1.0'
  s.summary          = 'Client-side noise reduction for the captured microphone.'
  s.description      = <<-DESC
RNNoise and DeepFilterNet run on WebRTC's capture path, before Opus.
                       DESC
  s.homepage         = 'https://novyse.com'
  s.license          = { :file => '../LICENSE' }
  s.author           = { 'Novyse' => 'dev@novyse.com' }
  s.source           = { :path => '.' }
  s.source_files     = 'Classes/**/*.{h,m}'
  s.public_header_files = 'Classes/NovyseAudioPlugin.h'

  s.dependency 'Flutter'
  # flutter_webrtc owns the capture adapter the node is registered on.
  s.dependency 'flutter_webrtc'

  s.ios.deployment_target = '13.0'
  s.osx.deployment_target = '10.15'

  # The crate is built by build_darwin.sh into a static library for the
  # architectures of the target, then linked into the app.
  s.script_phase = {
    :name => 'Build novyse_audio',
    :script => '"${PODS_TARGET_SRCROOT}/build_darwin.sh"',
    :execution_position => :before_compile,
    :output_files => [library]
  }

  s.pod_target_xcconfig = {
    'DEFINES_MODULE' => 'YES',
    'OTHER_LDFLAGS' => "-force_load \"#{library}\""
  }
end
