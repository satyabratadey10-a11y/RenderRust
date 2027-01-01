package com.renderrust

import android.media.AudioAttributes
import android.media.AudioFormat
import android.media.AudioTrack
import java.io.File
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicLong
import kotlin.concurrent.thread

/**
 * Real-time Android 13+ (API 33+) multi-track audio playback preview player.
 * Uses RenderRust's pure-Rust mixer to pre-mix multi-track WAV timelines (with delay,
 * trim, volume, fade, pan, loop, mute/solo, and soft limiting) into PCM for low-latency
 * `AudioTrack` playback, seeking, and instant export to `.wav` or `.mp4`.
 */
class RenderRustAudioPlayer(
    private val sampleRate: Int = 48_000,
    private val channels: Int = 2,
) {
    private val playing = AtomicBoolean(false)
    private val released = AtomicBoolean(false)
    private val cursorFrames = AtomicLong(0)

    @Volatile
    private var pcmData: ByteArray = ByteArray(0)
    private var audioTrack: AudioTrack? = null
    private var playbackThread: Thread? = null
    private var masterVolume: Float = 1.0f

    private val bytesPerFrame = channels.coerceIn(1, 2) * 2
    private val totalFrames: Long get() = pcmData.size.toLong() / bytesPerFrame

    /** Duration of the currently loaded mix in milliseconds. */
    fun durationMs(): Long = (totalFrames * 1000L) / sampleRate.coerceAtLeast(1)

    /** Current playback position in milliseconds. */
    fun positionMs(): Long = (cursorFrames.get() * 1000L) / sampleRate.coerceAtLeast(1)

    fun isPlaying(): Boolean = playing.get()

    /**
     * Load & mix one or more audio tracks using RenderRust's native mixer, preparing
     * the player for instant gapless playback.
     */
    fun loadTracks(
        tracks: List<RenderRust.AudioTrackConfig>,
        tempWavFile: File,
        options: RenderRust.AudioMixOptions = RenderRust.AudioMixOptions(sampleRate = sampleRate, channels = channels),
    ): Result<Long> {
        pause()
        return RenderRust.mixAudioToWav(tracks, tempWavFile, options).map { wav ->
            val raw = wav.readBytes()
            // Skip standard 44-byte RIFF PCM16 header
            pcmData = if (raw.size > 44) raw.copyOfRange(44, raw.size) else ByteArray(0)
            cursorFrames.set(0)
            durationMs()
        }
    }

    /** Load a pre-mixed 16-bit PCM WAV file directly. */
    fun loadWav(wavFile: File): Long {
        pause()
        val raw = wavFile.readBytes()
        pcmData = if (raw.size > 44) raw.copyOfRange(44, raw.size) else ByteArray(0)
        cursorFrames.set(0)
        return durationMs()
    }

    fun setVolume(volume: Float) {
        masterVolume = volume.coerceIn(0f, 1f)
        audioTrack?.setVolume(masterVolume)
    }

    fun seekTo(ms: Long) {
        val target = ((ms.coerceAtLeast(0) * sampleRate.toLong()) / 1000L).coerceIn(0, totalFrames)
        cursorFrames.set(target)
    }

    fun play(loop: Boolean = false) {
        if (released.get() || pcmData.isEmpty()) return
        if (playing.getAndSet(true)) return

        val chMask = if (channels == 1) AudioFormat.CHANNEL_OUT_MONO else AudioFormat.CHANNEL_OUT_STEREO
        val minBuf = AudioTrack.getMinBufferSize(sampleRate, chMask, AudioFormat.ENCODING_PCM_16BIT)
            .coerceAtLeast(4096)

        val track = AudioTrack.Builder()
            .setAudioAttributes(
                AudioAttributes.Builder()
                    .setUsage(AudioAttributes.USAGE_MEDIA)
                    .setContentType(AudioAttributes.CONTENT_TYPE_MOVIE)
                    .build(),
            )
            .setAudioFormat(
                AudioFormat.Builder()
                    .setEncoding(AudioFormat.ENCODING_PCM_16BIT)
                    .setSampleRate(sampleRate)
                    .setChannelMask(chMask)
                    .build(),
            )
            .setBufferSizeInBytes(minBuf * 2)
            .setTransferMode(AudioTrack.MODE_STREAM)
            .build()

        track.setVolume(masterVolume)
        audioTrack = track
        track.play()

        playbackThread = thread(name = "RenderRustAudioPlayer", isDaemon = true) {
            val chunkBytes = minBuf
            while (playing.get() && !released.get()) {
                val frame = cursorFrames.get()
                val bytePos = (frame * bytesPerFrame).toInt()
                if (bytePos >= pcmData.size) {
                    if (loop) {
                        cursorFrames.set(0)
                        continue
                    } else {
                        playing.set(false)
                        break
                    }
                }
                val toWrite = minOf(chunkBytes, pcmData.size - bytePos)
                val written = track.write(pcmData, bytePos, toWrite)
                if (written > 0) {
                    cursorFrames.addAndGet((written / bytesPerFrame).toLong())
                } else {
                    break
                }
            }
            runCatching {
                track.pause()
                track.flush()
                track.release()
            }
            if (audioTrack === track) audioTrack = null
        }
    }

    fun pause() {
        playing.set(false)
        playbackThread?.join(500)
        playbackThread = null
    }

    fun stop() {
        pause()
        cursorFrames.set(0)
    }

    fun release() {
        if (released.getAndSet(true)) return
        stop()
        pcmData = ByteArray(0)
    }
}
