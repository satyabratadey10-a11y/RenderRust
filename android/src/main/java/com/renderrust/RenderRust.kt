package com.renderrust

import android.media.MediaCodec
import android.media.MediaCodecInfo
import android.media.MediaFormat
import android.media.MediaMuxer
import java.io.File
import java.nio.ByteBuffer

/**
 * RenderRust — High-speed pure-Rust GOP-parallel H.264 (AVC Constrained Baseline)
 * + AAC-LC (`mp4a`) audio mixer, muxer, zero-reencode remuxer, and faststart `.mp4`
 * renderer for Android 13+ (API 33+).
 */
object RenderRust {
    enum class Engine {
        /** Pure-Rust GOP-parallel H.264 + AAC-LC software engine (deterministic, supports Lossless I_PCM). */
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

    /**
     * Per-track audio mixing configuration mirroring FFmpeg filters
     * (`adelay`, `atrim`, `volume`, `afade`, `pan`, loop, mute/solo).
     */
    data class AudioTrackConfig(
        val wavFile: File,
        val startMs: Long = 0,
        val trimStartMs: Long = 0,
        val trimEndMs: Long? = null,
        val volume: Float = 1.0f,
        val pan: Float = 0.0f,
        val fadeInMs: Long = 0,
        val fadeOutMs: Long = 0,
        val loop: Boolean = false,
        val muted: Boolean = false,
        val solo: Boolean = false,
    ) {
        internal fun toSpecLine(): String {
            val sb = StringBuilder(wavFile.absolutePath)
            sb.append(":vol=").append(volume)
            if (startMs > 0) sb.append(":start=").append(startMs)
            if (trimStartMs > 0) sb.append(":trim_start=").append(trimStartMs)
            if (trimEndMs != null) sb.append(":trim_end=").append(trimEndMs)
            if (fadeInMs > 0) sb.append(":fadein=").append(fadeInMs)
            if (fadeOutMs > 0) sb.append(":fadeout=").append(fadeOutMs)
            if (pan != 0.0f) sb.append(":pan=").append(pan.coerceIn(-1f, 1f))
            if (loop) sb.append(":loop")
            if (muted) sb.append(":mute")
            if (solo) sb.append(":solo")
            return sb.toString()
        }
    }

    data class AudioMixOptions(
        val sampleRate: Int = 48_000,
        val channels: Int = 2,
        val durationMs: Long = 0,
        val masterGain: Float = 1.0f,
        val enableLimiter: Boolean = true,
        val audioBitrateBps: Int = 192_000,
        val shortest: Boolean = true,
    )

    init {
        System.loadLibrary("render_rust")
        System.loadLibrary("render_rust_jni")
    }

    @JvmStatic
    private external fun nativeEncodeYuv420p(
        yuvData: ByteArray, width: Int, height: Int, fps: Int, qp: Int,
        gopSize: Int, presetId: Int, threads: Int, outPath: String,
    ): Int

    @JvmStatic
    private external fun nativeEncodeRgba(
        rgbaData: ByteArray, width: Int, height: Int, fps: Int, qp: Int,
        gopSize: Int, presetId: Int, threads: Int, outPath: String,
    ): Int

    @JvmStatic
    private external fun nativeMixAudioToWav(
        trackSpecs: String, sampleRate: Int, channels: Int, durationMs: Long,
        masterGain: Float, enableLimiter: Boolean, outWavPath: String,
    ): Int

    @JvmStatic
    private external fun nativeMuxMp4WithAudio(
        inMp4Path: String, trackSpecs: String, sampleRate: Int, channels: Int,
        audioBitrateBps: Int, shortest: Boolean, outMp4Path: String,
    ): Int

    @JvmStatic
    private external fun nativeEncodeYuv420pWithAudio(
        yuvData: ByteArray, width: Int, height: Int, fps: Int, qp: Int,
        gopSize: Int, presetId: Int, threads: Int, trackSpecs: String,
        sampleRate: Int, channels: Int, audioBitrateBps: Int, shortest: Boolean, outPath: String,
    ): Int

    @JvmStatic
    private external fun nativeHasAndroidMediaCodec(): Boolean

    @JvmStatic
    private external fun nativeVersion(): String

    fun version(): String = nativeVersion()

    fun hasHardwareMediaCodec(): Boolean = nativeHasAndroidMediaCodec()

    /** Encode tightly-packed YUV420p frames into a faststart BT.709 H.264 `.mp4` file. */
    fun encodeYuv420p(yuvData: ByteArray, outFile: File, options: Options): Result<File> {
        return runCatching {
            val rc = when (options.engine) {
                Engine.RUST_SW -> nativeEncodeYuv420p(
                    yuvData, options.width, options.height, options.fps,
                    options.qp, options.gopSize, options.preset.id, options.threads, outFile.absolutePath,
                )
                Engine.HARDWARE_MEDIACODEC -> {
                    val hwOk = encodeWithMediaCodec(yuvData, outFile, options)
                    if (hwOk) 0 else nativeEncodeYuv420p(
                        yuvData, options.width, options.height, options.fps,
                        options.qp, options.gopSize, options.preset.id, options.threads, outFile.absolutePath,
                    )
                }
            }
            check(rc == 0) { "RenderRust YUV420p encode failed with error code $rc" }
            outFile
        }
    }

    /** Encode tightly-packed YUV420p video + mixed multi-track AAC-LC audio in a single pass. */
    fun encodeYuv420pWithAudio(
        yuvData: ByteArray,
        audioTracks: List<AudioTrackConfig>,
        outFile: File,
        options: Options,
        audioOptions: AudioMixOptions = AudioMixOptions(),
    ): Result<File> {
        if (audioTracks.isEmpty()) return encodeYuv420p(yuvData, outFile, options)
        return runCatching {
            val specs = audioTracks.joinToString("\n") { it.toSpecLine() }
            val rc = nativeEncodeYuv420pWithAudio(
                yuvData, options.width, options.height, options.fps,
                options.qp, options.gopSize, options.preset.id, options.threads,
                specs, audioOptions.sampleRate, audioOptions.channels,
                audioOptions.audioBitrateBps, audioOptions.shortest, outFile.absolutePath,
            )
            check(rc == 0) { "RenderRust A/V encode failed with error code $rc" }
            outFile
        }
    }

    /** Encode tightly-packed RGBA8888 frames (fixed-point BT.709 conversion + H.264) to `.mp4`. */
    fun encodeRgba(rgbaData: ByteArray, outFile: File, options: Options): Result<File> {
        return runCatching {
            val rc = nativeEncodeRgba(
                rgbaData, options.width, options.height, options.fps,
                options.qp, options.gopSize, options.preset.id, options.threads, outFile.absolutePath,
            )
            check(rc == 0) { "RenderRust RGBA encode failed with error code $rc" }
            outFile
        }
    }

    /**
     * Mix multiple WAV audio tracks (with delay, trim, volume, fade, pan, loop, mute/solo,
     * resampling, and soft-knee limiter) and export a 16-bit PCM WAV file.
     */
    fun mixAudioToWav(
        tracks: List<AudioTrackConfig>,
        outWavFile: File,
        audioOptions: AudioMixOptions = AudioMixOptions(),
    ): Result<File> {
        return runCatching {
            require(tracks.isNotEmpty()) { "At least one audio track is required" }
            val specs = tracks.joinToString("\n") { it.toSpecLine() }
            val rc = nativeMixAudioToWav(
                specs, audioOptions.sampleRate, audioOptions.channels,
                audioOptions.durationMs, audioOptions.masterGain,
                audioOptions.enableLimiter, outWavFile.absolutePath,
            )
            check(rc == 0) { "RenderRust audio mix failed with error code $rc" }
            outWavFile
        }
    }

    /**
     * Zero-reencode MP4 remux (like `ffmpeg -i video.mp4 -i audio.wav -c:v copy -c:a aac`):
     * copies compressed H.264 video packets untouched and muxes mixed AAC-LC audio into
     * a faststart `.mp4` file.
     */
    fun muxAudioIntoMp4(
        videoMp4: File,
        audioTracks: List<AudioTrackConfig>,
        outMp4File: File,
        audioOptions: AudioMixOptions = AudioMixOptions(),
    ): Result<File> {
        return runCatching {
            require(audioTracks.isNotEmpty()) { "At least one audio track is required" }
            val specs = audioTracks.joinToString("\n") { it.toSpecLine() }
            val rc = nativeMuxMp4WithAudio(
                videoMp4.absolutePath, specs, audioOptions.sampleRate,
                audioOptions.channels, audioOptions.audioBitrateBps,
                audioOptions.shortest, outMp4File.absolutePath,
            )
            check(rc == 0) { "RenderRust MP4 audio remux failed with error code $rc" }
            outMp4File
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
