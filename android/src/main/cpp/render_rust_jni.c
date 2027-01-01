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
