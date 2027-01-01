package com.renderrust

import android.media.MediaCodec
import android.media.MediaCodecInfo
import android.media.MediaFormat
import android.media.MediaMuxer
import java.io.File
import java.nio.ByteBuffer

/**
 * RenderRust — High-speed pure-Rust GOP-parallel H.264 (AVC Constrained Baseline)
 * to faststart `.mp4` renderer for Android 13+ (API 33+).
 *
 * Usage:
 * ```kotlin
 * val result = RenderRust.encodeYuv420p(
 *     yuvData = frames,
 *     outFile = File(context.cacheDir, "out.mp4"),
 *     options = RenderRust.Options(width = 1280, height = 720, fps = 30, qp = 20)
 * )
 * ```
 */
object RenderRust {
    enum class Engine {
        /** Pure-Rust GOP-parallel H.264 software encoder (deterministic, supports Lossless I_PCM). */
        RUST_SW,

        /** Android 13+ hardware MediaCodec H.264 encoder with automatic fallback to RUST_SW. */
        HARDWARE_MEDIACODEC,
    }

    enum class Preset(val id: Int) {
        ULTRAFAST(0),
        FAST(1),
        QUALITY(2),
        LOSSLESS(3),
    }

    data class Options(
        val width: Int,
        val height: Int,
        val fps: Int = 30,
        val qp: Int = 20,
        val gopSize: Int = 15,
        val preset: Preset = Preset.FAST,
        val engine: Engine = Engine.RUST_SW,
        val threads: Int = Runtime.getRuntime().availableProcessors().coerceAtLeast(1),
        val bitrateBps: Int = 8_000_000,
    )

    init {
        System.loadLibrary("render_rust_jni")
    }

    @JvmStatic
    private external fun nativeEncodeYuv420p(
        yuvData: ByteArray,
        width: Int,
        height: Int,
        fps: Int,
        qp: Int,
        gopSize: Int,
        presetId: Int,
        threads: Int,
        outPath: String,
    ): Int

    @JvmStatic
    private external fun nativeEncodeRgba(
        rgbaData: ByteArray,
        width: Int,
        height: Int,
        fps: Int,
        qp: Int,
        gopSize: Int,
        presetId: Int,
        threads: Int,
        outPath: String,
    ): Int

    @JvmStatic
    private external fun nativeHasAndroidMediaCodec(): Boolean

    @JvmStatic
    private external fun nativeVersion(): String

    /** Returns the semantic version string of the underlying Rust renderer library. */
    fun version(): String = nativeVersion()

    /** Returns true when compiled with Android 13+ NDK AMediaCodec hardware backend support. */
    fun hasHardwareMediaCodec(): Boolean = nativeHasAndroidMediaCodec()

    /**
     * Encode tightly-packed YUV420p frames into a faststart BT.709 H.264 `.mp4` file.
     */
    fun encodeYuv420p(yuvData: ByteArray, outFile: File, options: Options): Result<File> {
        return runCatching {
            val rc = when (options.engine) {
                Engine.RUST_SW -> nativeEncodeYuv420p(
                    yuvData,
                    options.width,
                    options.height,
                    options.fps,
                    options.qp,
                    options.gopSize,
                    options.preset.id,
                    options.threads,
                    outFile.absolutePath,
                )
                Engine.HARDWARE_MEDIACODEC -> {
                    val hwOk = encodeWithMediaCodec(yuvData, outFile, options)
                    if (hwOk) 0 else nativeEncodeYuv420p(
                        yuvData,
                        options.width,
                        options.height,
                        options.fps,
                        options.qp,
                        options.gopSize,
                        options.preset.id,
                        options.threads,
                        outFile.absolutePath,
                    )
                }
            }
            check(rc == 0) { "RenderRust YUV420p encode failed with error code $rc" }
            outFile
        }
    }

    /**
     * Encode tightly-packed RGBA8888 frames (fixed-point BT.709 conversion + H.264) to `.mp4`.
     */
    fun encodeRgba(rgbaData: ByteArray, outFile: File, options: Options): Result<File> {
        return runCatching {
            val rc = nativeEncodeRgba(
                rgbaData,
                options.width,
                options.height,
                options.fps,
                options.qp,
                options.gopSize,
                options.preset.id,
                options.threads,
                outFile.absolutePath,
            )
            check(rc == 0) { "RenderRust RGBA encode failed with error code $rc" }
            outFile
        }
    }

    private fun encodeWithMediaCodec(yuvData: ByteArray, outFile: File, opts: Options): Boolean {
        val frameSize = opts.width * opts.height * 3 / 2
        if (frameSize <= 0 || yuvData.size % frameSize != 0) return false
        val frameCount = yuvData.size / frameSize
        val mime = MediaFormat.MIMETYPE_VIDEO_AVC
        val fmt = MediaFormat.createVideoFormat(mime, opts.width, opts.height).apply {
            setInteger(MediaFormat.KEY_COLOR_FORMAT, MediaCodecInfo.CodecCapabilities.COLOR_FormatYUV420Flexible)
            setInteger(MediaFormat.KEY_BIT_RATE, opts.bitrateBps)
            setInteger(MediaFormat.KEY_FRAME_RATE, opts.fps)
            setInteger(MediaFormat.KEY_I_FRAME_INTERVAL, (opts.gopSize / opts.fps.coerceAtLeast(1)).coerceAtLeast(1))
            setInteger(MediaFormat.KEY_COLOR_STANDARD, MediaFormat.COLOR_STANDARD_BT709)
            setInteger(MediaFormat.KEY_COLOR_TRANSFER, MediaFormat.COLOR_TRANSFER_SDR_VIDEO)
            setInteger(MediaFormat.KEY_COLOR_RANGE, MediaFormat.COLOR_RANGE_LIMITED)
        }

        val codec = MediaCodec.createEncoderByType(mime)
        val muxer = MediaMuxer(outFile.absolutePath, MediaMuxer.OutputFormat.MUXER_OUTPUT_MPEG_4)
        var trackIdx = -1
        var muxerStarted = false

        return try {
            codec.configure(fmt, null, null, MediaCodec.CONFIGURE_FLAG_ENCODE)
            codec.start()
            val bufInfo = MediaCodec.BufferInfo()
            val frameDurationUs = 1_000_000L / opts.fps.coerceAtLeast(1)
            var inputIdx = 0
            var eosSent = false

            while (true) {
                if (!eosSent) {
                    val inId = codec.dequeueInputBuffer(10_000)
                    if (inId >= 0) {
                        val inBuf: ByteBuffer? = codec.getInputBuffer(inId)
                        if (inputIdx < frameCount && inBuf != null) {
                            inBuf.clear()
                            inBuf.put(yuvData, inputIdx * frameSize, frameSize)
                            codec.queueInputBuffer(inId, 0, frameSize, inputIdx * frameDurationUs, 0)
                            inputIdx++
                        } else {
                            codec.queueInputBuffer(inId, 0, 0, inputIdx * frameDurationUs, MediaCodec.BUFFER_FLAG_END_OF_STREAM)
                            eosSent = true
                        }
                    }
                }
                val outId = codec.dequeueOutputBuffer(bufInfo, 10_000)
                when {
                    outId == MediaCodec.INFO_OUTPUT_FORMAT_CHANGED -> {
                        trackIdx = muxer.addTrack(codec.outputFormat)
                        muxer.start()
                        muxerStarted = true
                    }
                    outId >= 0 -> {
                        val outBuf = codec.getOutputBuffer(outId)
                        if (outBuf != null && bufInfo.size > 0 && muxerStarted && (bufInfo.flags and MediaCodec.BUFFER_FLAG_CODEC_CONFIG) == 0) {
                            outBuf.position(bufInfo.offset)
                            outBuf.limit(bufInfo.offset + bufInfo.size)
                            muxer.writeSampleData(trackIdx, outBuf, bufInfo)
                        }
                        codec.releaseOutputBuffer(outId, false)
                        if ((bufInfo.flags and MediaCodec.BUFFER_FLAG_END_OF_STREAM) != 0) break
                    }
                }
            }
            muxerStarted
        } catch (_: Throwable) {
            false
        } finally {
            runCatching { codec.stop() }
            runCatching { codec.release() }
            if (muxerStarted) runCatching { muxer.stop() }
            runCatching { muxer.release() }
        }
    }
}
