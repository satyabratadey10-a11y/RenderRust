#include <jni.h>
#include <stdint.h>
#include <stddef.h>
#include <android/log.h>
#include "render_rust.h"

#define LOG_TAG "RenderRust"
#define LOGE(...) __android_log_print(ANDROID_LOG_ERROR, LOG_TAG, __VA_ARGS__)

JNIEXPORT jint JNICALL
Java_com_renderrust_RenderRust_nativeEncodeYuv420p(
    JNIEnv* env,
    jclass clazz,
    jbyteArray yuv_data,
    jint width,
    jint height,
    jint fps,
    jint qp,
    jint gop_size,
    jint preset_id,
    jint threads,
    jstring out_path
) {
    (void)clazz;
    if (!yuv_data || !out_path) return -1;
    jsize len = (*env)->GetArrayLength(env, yuv_data);
    jbyte* ptr = (*env)->GetByteArrayElements(env, yuv_data, NULL);
    const char* path = (*env)->GetStringUTFChars(env, out_path, NULL);
    if (!ptr || !path) {
        if (ptr) (*env)->ReleaseByteArrayElements(env, yuv_data, ptr, JNI_ABORT);
        if (path) (*env)->ReleaseStringUTFChars(env, out_path, path);
        return -2;
    }

    int32_t rc = render_rust_encode_yuv420p_file(
        (const uint8_t*)ptr,
        (size_t)len,
        (uint32_t)width,
        (uint32_t)height,
        (uint32_t)fps,
        (uint8_t)qp,
        (uint32_t)gop_size,
        (uint32_t)preset_id,
        (uint32_t)threads,
        path
    );

    (*env)->ReleaseByteArrayElements(env, yuv_data, ptr, JNI_ABORT);
    (*env)->ReleaseStringUTFChars(env, out_path, path);
    if (rc != 0) LOGE("YUV420p encode failed with code %d", rc);
    return (jint)rc;
}

JNIEXPORT jint JNICALL
Java_com_renderrust_RenderRust_nativeEncodeRgba(
    JNIEnv* env,
    jclass clazz,
    jbyteArray rgba_data,
    jint width,
    jint height,
    jint fps,
    jint qp,
    jint gop_size,
    jint preset_id,
    jint threads,
    jstring out_path
) {
    (void)clazz;
    if (!rgba_data || !out_path) return -1;
    jsize len = (*env)->GetArrayLength(env, rgba_data);
    jbyte* ptr = (*env)->GetByteArrayElements(env, rgba_data, NULL);
    const char* path = (*env)->GetStringUTFChars(env, out_path, NULL);
    if (!ptr || !path) {
        if (ptr) (*env)->ReleaseByteArrayElements(env, rgba_data, ptr, JNI_ABORT);
        if (path) (*env)->ReleaseStringUTFChars(env, out_path, path);
        return -2;
    }

    int32_t rc = render_rust_encode_rgba_file(
        (const uint8_t*)ptr,
        (size_t)len,
        (uint32_t)width,
        (uint32_t)height,
        (uint32_t)fps,
        (uint8_t)qp,
        (uint32_t)gop_size,
        (uint32_t)preset_id,
        (uint32_t)threads,
        path
    );

    (*env)->ReleaseByteArrayElements(env, rgba_data, ptr, JNI_ABORT);
    (*env)->ReleaseStringUTFChars(env, out_path, path);
    if (rc != 0) LOGE("RGBA encode failed with code %d", rc);
    return (jint)rc;
}

JNIEXPORT jint JNICALL
Java_com_renderrust_RenderRust_nativeMixAudioToWav(
    JNIEnv* env,
    jclass clazz,
    jstring track_specs,
    jint sample_rate,
    jint channels,
    jlong duration_ms,
    jfloat master_gain,
    jboolean enable_limiter,
    jstring out_wav_path
) {
    (void)clazz;
    if (!track_specs || !out_wav_path) return -1;
    const char* specs = (*env)->GetStringUTFChars(env, track_specs, NULL);
    const char* out_p = (*env)->GetStringUTFChars(env, out_wav_path, NULL);
    if (!specs || !out_p) {
        if (specs) (*env)->ReleaseStringUTFChars(env, track_specs, specs);
        if (out_p) (*env)->ReleaseStringUTFChars(env, out_wav_path, out_p);
        return -2;
    }
    int32_t rc = render_rust_mix_audio_to_wav(
        specs,
        (uint32_t)sample_rate,
        (uint16_t)channels,
        (uint64_t)(duration_ms < 0 ? 0 : duration_ms),
        (float)master_gain,
        enable_limiter ? 1 : 0,
        out_p
    );
    (*env)->ReleaseStringUTFChars(env, track_specs, specs);
    (*env)->ReleaseStringUTFChars(env, out_wav_path, out_p);
    if (rc != 0) LOGE("Audio mix failed with code %d", rc);
    return (jint)rc;
}

JNIEXPORT jint JNICALL
Java_com_renderrust_RenderRust_nativeMuxMp4WithAudio(
    JNIEnv* env,
    jclass clazz,
    jstring in_mp4_path,
    jstring track_specs,
    jint sample_rate,
    jint channels,
    jint audio_bitrate_bps,
    jboolean shortest,
    jstring out_mp4_path
) {
    (void)clazz;
    if (!in_mp4_path || !track_specs || !out_mp4_path) return -1;
    const char* in_p = (*env)->GetStringUTFChars(env, in_mp4_path, NULL);
    const char* specs = (*env)->GetStringUTFChars(env, track_specs, NULL);
    const char* out_p = (*env)->GetStringUTFChars(env, out_mp4_path, NULL);
    if (!in_p || !specs || !out_p) {
        if (in_p) (*env)->ReleaseStringUTFChars(env, in_mp4_path, in_p);
        if (specs) (*env)->ReleaseStringUTFChars(env, track_specs, specs);
        if (out_p) (*env)->ReleaseStringUTFChars(env, out_mp4_path, out_p);
        return -2;
    }
    int32_t rc = render_rust_remux_mp4_with_wav(
        in_p,
        specs,
        (uint32_t)sample_rate,
        (uint16_t)channels,
        (uint32_t)audio_bitrate_bps,
        shortest ? 1 : 0,
        out_p
    );
    (*env)->ReleaseStringUTFChars(env, in_mp4_path, in_p);
    (*env)->ReleaseStringUTFChars(env, track_specs, specs);
    (*env)->ReleaseStringUTFChars(env, out_mp4_path, out_p);
    if (rc != 0) LOGE("MP4 audio remux failed with code %d", rc);
    return (jint)rc;
}

JNIEXPORT jint JNICALL
Java_com_renderrust_RenderRust_nativeEncodeYuv420pWithAudio(
    JNIEnv* env,
    jclass clazz,
    jbyteArray yuv_data,
    jint width,
    jint height,
    jint fps,
    jint qp,
    jint gop_size,
    jint preset_id,
    jint threads,
    jstring track_specs,
    jint sample_rate,
    jint channels,
    jint audio_bitrate_bps,
    jboolean shortest,
    jstring out_path
) {
    (void)clazz;
    if (!yuv_data || !track_specs || !out_path) return -1;
    jsize len = (*env)->GetArrayLength(env, yuv_data);
    jbyte* ptr = (*env)->GetByteArrayElements(env, yuv_data, NULL);
    const char* specs = (*env)->GetStringUTFChars(env, track_specs, NULL);
    const char* path = (*env)->GetStringUTFChars(env, out_path, NULL);
    if (!ptr || !specs || !path) {
        if (ptr) (*env)->ReleaseByteArrayElements(env, yuv_data, ptr, JNI_ABORT);
        if (specs) (*env)->ReleaseStringUTFChars(env, track_specs, specs);
        if (path) (*env)->ReleaseStringUTFChars(env, out_path, path);
        return -2;
    }
    int32_t rc = render_rust_encode_yuv420p_with_wav(
        (const uint8_t*)ptr,
        (size_t)len,
        (uint32_t)width,
        (uint32_t)height,
        (uint32_t)fps,
        (uint8_t)qp,
        (uint32_t)gop_size,
        (uint32_t)preset_id,
        (uint32_t)threads,
        specs,
        (uint32_t)sample_rate,
        (uint16_t)channels,
        (uint32_t)audio_bitrate_bps,
        shortest ? 1 : 0,
        path
    );
    (*env)->ReleaseByteArrayElements(env, yuv_data, ptr, JNI_ABORT);
    (*env)->ReleaseStringUTFChars(env, track_specs, specs);
    (*env)->ReleaseStringUTFChars(env, out_path, path);
    if (rc != 0) LOGE("A/V encode failed with code %d", rc);
    return (jint)rc;
}

JNIEXPORT jboolean JNICALL
Java_com_renderrust_RenderRust_nativeHasAndroidMediaCodec(JNIEnv* env, jclass clazz) {
    (void)env;
    (void)clazz;
    return render_rust_has_android_mediacodec() != 0 ? JNI_TRUE : JNI_FALSE;
}

JNIEXPORT jstring JNICALL
Java_com_renderrust_RenderRust_nativeVersion(JNIEnv* env, jclass clazz) {
    (void)clazz;
    return (*env)->NewStringUTF(env, render_rust_version());
}
