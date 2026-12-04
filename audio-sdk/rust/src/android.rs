use jni::objects::{JByteBuffer, JClass};
use jni::sys::{jint, jlong};
use jni::JNIEnv;

use crate::{nf_create, nf_destroy, nf_global_attach, nf_process_s16_inplace, NfConfig, NfCtx, NF_RATE};

/// Creates the context the plugin drives, once, before any capture: 48 kHz mono
/// with the node off until Dart selects it through `nf_set_mode_global`.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_novyse_audio_NovyseAudioProcessing_nativeCreate(
    _env: JNIEnv,
    _class: JClass,
) -> jlong {
    let config = NfConfig {
        mode: 0,
        in_rate: NF_RATE,
        in_channels: 1,
        target_rate: NF_RATE,
        model_dir: std::ptr::null(),
    };
    let ctx = unsafe { nf_create(&config) };
    if ctx.is_null() {
        return 0;
    }
    unsafe { nf_global_attach(ctx) };
    ctx as jlong
}

/// Processes one captured frame in place. `buffer` must be a direct buffer.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_novyse_audio_NovyseAudioProcessing_nativeProcess(
    env: JNIEnv,
    _class: JClass,
    ctx: jlong,
    buffer: JByteBuffer,
    num_frames: jint,
) {
    if ctx == 0 || num_frames <= 0 {
        return;
    }
    let Ok(address) = env.get_direct_buffer_address(&buffer) else {
        return;
    };
    if address.is_null() {
        return;
    }
    // One deinterleaved plane: libwebrtc hands capture post-processing the
    // channel as it is, and the plugin passes mono.
    unsafe {
        nf_process_s16_inplace(
            ctx as *mut NfCtx,
            address as *mut f32,
            num_frames as u32,
            1,
        );
    }
}

/// Frees the context created by `nativeCreate`.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_novyse_audio_NovyseAudioProcessing_nativeDestroy(
    _env: JNIEnv,
    _class: JClass,
    ctx: jlong,
) {
    if ctx != 0 {
        unsafe { nf_destroy(ctx as *mut NfCtx) };
    }
}
