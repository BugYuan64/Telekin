package com.bugyuan64.telekin.media

import android.content.Context
import android.media.AudioAttributes
import android.media.AudioFormat
import android.media.AudioManager
import android.media.AudioTrack
import android.media.MediaCodec
import android.media.MediaFormat
import android.os.Handler
import android.os.HandlerThread
import android.os.Message
import android.os.Process
import android.os.SystemClock
import android.util.Log
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.ArrayDeque
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean

private sealed interface AudioPacket {
    class Opus(val data: ByteArray, val ptsUs: Long) : AudioPacket
    class Pcm(val data: ByteArray) : AudioPacket
}

/**
 * Low-latency 48kHz stereo PCM/Opus audio player backed by [AudioTrack] and Android's
 * built-in [MediaCodec] Opus decoder (API 29+).
 *
 * All decoding and [AudioTrack.write] calls run on a dedicated
 * [Process.THREAD_PRIORITY_URGENT_AUDIO] worker thread with a bounded packet queue so
 * audio latency stays tightly bounded even under network jitter.
 */
class AudioPlayer(
    initialMuted: Boolean = false,
    initialVolume: Float = 1.0f,
    initialVoiceAec: Boolean = false,
) {
    private val queueLock = Any()
    private val packetQueue = ArrayDeque<AudioPacket>(MAX_QUEUED_PACKETS + 1)

    private val released = AtomicBoolean(false)

    @Volatile
    private var muted: Boolean = initialMuted

    @Volatile
    private var volume: Float = initialVolume.coerceIn(0f, 1f)

    @Volatile
    private var voiceAec: Boolean = initialVoiceAec

    @Volatile
    private var aecAudioContext: Context? = null

    private val audioThread = HandlerThread(
        "TelekinAudioPlayer",
        Process.THREAD_PRIORITY_URGENT_AUDIO,
    ).apply { start() }

    private val audioHandler: Handler = Handler(audioThread.looper) { msg ->
        handleAudioMessage(msg)
        true
    }

    // Worker-thread-only state.
    private var audioTrack: AudioTrack? = null
    private var trackVoiceAecMode: Boolean = initialVoiceAec
    private var opusDecoder: MediaCodec? = null
    private var opusConsecutiveFailures: Int = 0
    private var opusNextRetryAtMs: Long = 0L
    private val opusBufferInfo = MediaCodec.BufferInfo()
    private var syntheticPtsUs: Long = 0L

    /**
     * Non-blocking enqueue of a raw Opus packet (typically 20ms @ 48kHz stereo) for decoding
     * and playback on the dedicated audio thread.
     */
    fun enqueueOpus(opusFrame: ByteArray, ptsUs: Long = -1L) {
        if (released.get() || muted || opusFrame.isEmpty()) return
        offerPacket(AudioPacket.Opus(opusFrame.copyOf(), ptsUs))
    }

    /**
     * Non-blocking enqueue of already-decoded 48kHz 16-bit stereo PCM bytes.
     */
    fun enqueuePcm(pcm: ByteArray) {
        if (released.get() || muted || pcm.isEmpty()) return
        offerPacket(AudioPacket.Pcm(pcm.copyOf()))
    }

    fun setMuted(muted: Boolean) {
        this.muted = muted
        if (muted) {
            synchronized(queueLock) { packetQueue.clear() }
        }
        if (!released.get()) {
            audioHandler.sendEmptyMessage(MSG_APPLY_GAIN)
        }
    }

    fun isMuted(): Boolean = muted

    fun setVolume(volume: Float) {
        this.volume = if (volume.isFinite()) volume.coerceIn(0f, 1f) else 1.0f
        if (!released.get()) {
            audioHandler.sendEmptyMessage(MSG_APPLY_GAIN)
        }
    }

    fun getVolume(): Float = volume

    /**
     * Toggles Android communication-mode AEC routing (`MODE_IN_COMMUNICATION` +
     * `USAGE_VOICE_COMMUNICATION`) vs standard media playback (`MODE_NORMAL` + `USAGE_MEDIA`).
     */
    fun setVoiceAec(enabled: Boolean, context: Context) {
        val appCtx = context.applicationContext
        aecAudioContext = appCtx
        voiceAec = enabled
        applyAudioManagerMode(appCtx, enabled)
        if (!released.get()) {
            audioHandler.sendEmptyMessage(MSG_REBUILD_TRACK)
        }
    }

    /** 会话结束/重连时清空待播放队列，避免旧会话音频跨会话播放。 */
    fun resetSession() {
        synchronized(queueLock) { packetQueue.clear() }
    }

    fun release() {
        if (!released.compareAndSet(false, true)) return
        synchronized(queueLock) { packetQueue.clear() }

        aecAudioContext?.let { ctx ->
            if (voiceAec) {
                applyAudioManagerMode(ctx, enabled = false)
            }
        }
        aecAudioContext = null

        val latch = CountDownLatch(1)
        audioHandler.removeCallbacksAndMessages(null)
        if (audioHandler.sendMessage(audioHandler.obtainMessage(MSG_RELEASE, latch))) {
            try {
                latch.await(RELEASE_TIMEOUT_MS, TimeUnit.MILLISECONDS)
            } catch (_: InterruptedException) {
                Thread.currentThread().interrupt()
            }
        }
        audioThread.quitSafely()
    }

    private fun offerPacket(packet: AudioPacket) {
        synchronized(queueLock) {
            while (packetQueue.size >= MAX_QUEUED_PACKETS) {
                packetQueue.removeFirst()
            }
            packetQueue.addLast(packet)
        }
        if (!audioHandler.hasMessages(MSG_DRAIN)) {
            audioHandler.sendEmptyMessage(MSG_DRAIN)
        }
    }

    private fun pollPacket(): AudioPacket? = synchronized(queueLock) {
        if (packetQueue.isEmpty()) null else packetQueue.removeFirst()
    }

    private fun handleAudioMessage(msg: Message) {
        when (msg.what) {
            MSG_DRAIN -> drainPackets()
            MSG_APPLY_GAIN -> applyGainToTrack()
            MSG_REBUILD_TRACK -> {
                if (audioTrack != null && trackVoiceAecMode != voiceAec) {
                    releaseAudioTrack()
                    ensureAudioTrack()
                }
            }

            MSG_RELEASE -> {
                releaseOpusDecoder()
                opusConsecutiveFailures = 0
                opusNextRetryAtMs = 0L
                releaseAudioTrack()
                (msg.obj as? CountDownLatch)?.countDown()
            }
        }
    }

    private fun drainPackets() {
        if (released.get() || muted) return
        while (!released.get() && !muted) {
            val packet = pollPacket() ?: break
            when (packet) {
                is AudioPacket.Pcm -> writePcm(packet.data)
                is AudioPacket.Opus -> decodeAndWriteOpus(packet.data, packet.ptsUs)
            }
        }
    }

    private fun decodeAndWriteOpus(opusData: ByteArray, ptsUs: Long) {
        val decoder = ensureOpusDecoder() ?: return
        val timestampUs = if (ptsUs >= 0L) {
            ptsUs
        } else {
            val ts = syntheticPtsUs
            syntheticPtsUs += OPUS_FRAME_DURATION_US
            ts
        }

        try {
            val inputIdx = decoder.dequeueInputBuffer(OPUS_TIMEOUT_US)
            if (inputIdx >= 0) {
                val inputBuf = decoder.getInputBuffer(inputIdx)
                if (inputBuf != null && inputBuf.capacity() >= opusData.size) {
                    inputBuf.clear()
                    inputBuf.put(opusData)
                    decoder.queueInputBuffer(inputIdx, 0, opusData.size, timestampUs, 0)
                } else {
                    decoder.queueInputBuffer(inputIdx, 0, 0, timestampUs, 0)
                }
            }

            var drained = 0
            while (drained < MAX_OPUS_OUTPUT_DRAIN) {
                val outIdx = decoder.dequeueOutputBuffer(opusBufferInfo, OPUS_TIMEOUT_US)
                when {
                    outIdx >= 0 -> {
                        val outBuf = decoder.getOutputBuffer(outIdx)
                        if (outBuf != null && opusBufferInfo.size > 0) {
                            val pcm = ByteArray(opusBufferInfo.size)
                            outBuf.position(opusBufferInfo.offset)
                            outBuf.limit(opusBufferInfo.offset + opusBufferInfo.size)
                            outBuf.get(pcm)
                            writePcm(pcm)
                        }
                        decoder.releaseOutputBuffer(outIdx, false)
                        drained++
                    }

                    outIdx == MediaCodec.INFO_OUTPUT_FORMAT_CHANGED -> {
                        // Output format is already 48kHz stereo PCM_16BIT.
                    }

                    else -> break
                }
            }
            if (drained > 0) {
                opusConsecutiveFailures = 0
                opusNextRetryAtMs = 0L
            }
        } catch (t: Throwable) {
            releaseOpusDecoder()
            opusConsecutiveFailures++
            val backoffMs = computeOpusRetryDelayMs(opusConsecutiveFailures)
            opusNextRetryAtMs = SystemClock.elapsedRealtime() + backoffMs
            Log.w(
                TAG,
                "Opus MediaCodec error; resetting decoder (failures=$opusConsecutiveFailures, retryInMs=$backoffMs)",
                t,
            )
        }
    }

    private fun writePcm(pcm: ByteArray) {
        if (pcm.isEmpty() || muted || released.get()) return
        val track = ensureAudioTrack() ?: return
        try {
            if (track.playState != AudioTrack.PLAYSTATE_PLAYING) {
                track.play()
            }
            var offset = 0
            while (offset < pcm.size && !released.get() && !muted) {
                val written = track.write(
                    pcm,
                    offset,
                    pcm.size - offset,
                    AudioTrack.WRITE_BLOCKING,
                )
                if (written <= 0) {
                    if (written == AudioTrack.ERROR_DEAD_OBJECT) {
                        releaseAudioTrack()
                    }
                    break
                }
                offset += written
            }
        } catch (t: Throwable) {
            Log.w(TAG, "AudioTrack write failed; recreating track", t)
            releaseAudioTrack()
        }
    }

    private fun ensureAudioTrack(): AudioTrack? {
        val current = audioTrack
        if (current != null &&
            current.state == AudioTrack.STATE_INITIALIZED &&
            trackVoiceAecMode == voiceAec
        ) {
            return current
        }
        releaseAudioTrack()

        val minBuf = AudioTrack.getMinBufferSize(
            SAMPLE_RATE_HZ,
            AudioFormat.CHANNEL_OUT_STEREO,
            AudioFormat.ENCODING_PCM_16BIT,
        )
        if (minBuf <= 0) {
            Log.e(TAG, "Invalid AudioTrack minBufferSize: $minBuf")
            return null
        }

        val targetBufferBytes = maxOf(minBuf, PCM_20MS_FRAME_BYTES * 3)
        val useVoice = voiceAec
        val attributes = AudioAttributes.Builder()
            .setUsage(
                if (useVoice) {
                    AudioAttributes.USAGE_VOICE_COMMUNICATION
                } else {
                    AudioAttributes.USAGE_MEDIA
                },
            )
            .setContentType(
                if (useVoice) {
                    AudioAttributes.CONTENT_TYPE_SPEECH
                } else {
                    AudioAttributes.CONTENT_TYPE_MUSIC
                },
            )
            .build()

        val format = AudioFormat.Builder()
            .setSampleRate(SAMPLE_RATE_HZ)
            .setChannelMask(AudioFormat.CHANNEL_OUT_STEREO)
            .setEncoding(AudioFormat.ENCODING_PCM_16BIT)
            .build()

        return try {
            val track = AudioTrack.Builder()
                .setAudioAttributes(attributes)
                .setAudioFormat(format)
                .setBufferSizeInBytes(targetBufferBytes)
                .setTransferMode(AudioTrack.MODE_STREAM)
                .setPerformanceMode(AudioTrack.PERFORMANCE_MODE_LOW_LATENCY)
                .build()

            if (track.state != AudioTrack.STATE_INITIALIZED) {
                track.release()
                null
            } else {
                trackVoiceAecMode = useVoice
                audioTrack = track
                applyGainToTrack()
                track.play()
                track
            }
        } catch (t: Throwable) {
            Log.e(TAG, "Failed to create low-latency AudioTrack", t)
            null
        }
    }

    private fun ensureOpusDecoder(): MediaCodec? {
        opusDecoder?.let { return it }

        val nowMs = SystemClock.elapsedRealtime()
        if (opusNextRetryAtMs > 0L && nowMs < opusNextRetryAtMs) {
            return null
        }

        var created: MediaCodec? = null
        return try {
            val codec = MediaCodec.createDecoderByType(MIME_AUDIO_OPUS)
            created = codec
            val format = MediaFormat.createAudioFormat(MIME_AUDIO_OPUS, SAMPLE_RATE_HZ, CHANNEL_COUNT)
            format.setInteger(MediaFormat.KEY_MAX_INPUT_SIZE, MAX_OPUS_INPUT_BYTES)
            format.setByteBuffer("csd-0", ByteBuffer.wrap(buildOpusHeadHeader(CHANNEL_COUNT, SAMPLE_RATE_HZ)))
            format.setByteBuffer("csd-1", ByteBuffer.wrap(longToNativeOrderBytes(OPUS_PRE_SKIP_NS)))
            format.setByteBuffer("csd-2", ByteBuffer.wrap(longToNativeOrderBytes(OPUS_SEEK_PREROLL_NS)))
            codec.configure(format, null, null, 0)
            codec.start()
            opusDecoder = codec
            opusNextRetryAtMs = 0L
            codec
        } catch (t: Throwable) {
            try {
                created?.release()
            } catch (_: Throwable) {
                // Ignore cleanup failure for partially configured decoder.
            }
            opusConsecutiveFailures++
            val backoffMs = computeOpusRetryDelayMs(opusConsecutiveFailures)
            opusNextRetryAtMs = nowMs + backoffMs
            Log.e(
                TAG,
                "Failed to initialize MediaCodec Opus decoder (failures=$opusConsecutiveFailures, retryInMs=$backoffMs)",
                t,
            )
            null
        }
    }

    private fun computeOpusRetryDelayMs(consecutiveFailures: Int): Long {
        if (consecutiveFailures <= OPUS_MAX_CONSECUTIVE_FAILURES) {
            return OPUS_REINIT_COOLDOWN_MS
        }
        val extraSteps = (consecutiveFailures - OPUS_MAX_CONSECUTIVE_FAILURES).coerceAtMost(4)
        return (OPUS_REINIT_COOLDOWN_MS shl extraSteps).coerceAtMost(OPUS_MAX_BACKOFF_MS)
    }

    private fun applyGainToTrack() {
        val track = audioTrack ?: return
        val gain = if (muted) 0f else volume
        try {
            track.setVolume(gain)
        } catch (_: Throwable) {
            // Ignore gain error on torn-down track.
        }
    }

    private fun applyAudioManagerMode(context: Context, enabled: Boolean) {
        try {
            val audioManager = context.getSystemService(Context.AUDIO_SERVICE) as? AudioManager ?: return
            audioManager.mode = if (enabled) {
                AudioManager.MODE_IN_COMMUNICATION
            } else {
                AudioManager.MODE_NORMAL
            }
        } catch (t: Throwable) {
            Log.w(TAG, "Unable to change AudioManager mode (voiceAec=$enabled)", t)
        }
    }

    private fun releaseAudioTrack() {
        val track = audioTrack ?: return
        audioTrack = null
        try {
            if (track.playState == AudioTrack.PLAYSTATE_PLAYING) {
                track.pause()
                track.flush()
            }
            track.stop()
        } catch (_: Throwable) {
            // Ignore stop failures.
        }
        try {
            track.release()
        } catch (_: Throwable) {
            // Ignore release failures.
        }
    }

    private fun releaseOpusDecoder() {
        val decoder = opusDecoder ?: return
        opusDecoder = null
        try {
            decoder.stop()
        } catch (_: Throwable) {
            // Ignore stop failures.
        }
        try {
            decoder.release()
        } catch (_: Throwable) {
            // Ignore release failures.
        }
    }

    companion object {
        private const val TAG = "AudioPlayer"
        private const val MIME_AUDIO_OPUS = "audio/opus"

        const val SAMPLE_RATE_HZ = 48_000
        const val CHANNEL_COUNT = 2
        private const val BYTES_PER_SAMPLE = 2
        private const val PCM_20MS_FRAME_BYTES = (SAMPLE_RATE_HZ / 50) * CHANNEL_COUNT * BYTES_PER_SAMPLE
        private const val OPUS_FRAME_DURATION_US = 20_000L
        private const val MAX_OPUS_INPUT_BYTES = 4_096
        private const val MAX_QUEUED_PACKETS = 6
        private const val OPUS_TIMEOUT_US = 4_000L
        private const val MAX_OPUS_OUTPUT_DRAIN = 4
        private const val RELEASE_TIMEOUT_MS = 600L
        private const val OPUS_REINIT_COOLDOWN_MS = 2_000L
        private const val OPUS_MAX_CONSECUTIVE_FAILURES = 5
        private const val OPUS_MAX_BACKOFF_MS = 30_000L

        // Standard libopus encoder lookahead (312 samples @ 48kHz = 6.5ms) and 80ms seek pre-roll.
        private const val OPUS_PRE_SKIP_SAMPLES = 120
        private const val OPUS_PRE_SKIP_NS = 2_500_000L
        private const val OPUS_SEEK_PREROLL_NS = 80_000_000L

        private const val MSG_DRAIN = 1
        private const val MSG_APPLY_GAIN = 2
        private const val MSG_REBUILD_TRACK = 3
        private const val MSG_RELEASE = 4

        /**
         * Builds the 19-byte RFC 7845 `OpusHead` CSD-0 buffer expected by Android's Opus MediaCodec.
         */
        internal fun buildOpusHeadHeader(channels: Int, sampleRateHz: Int): ByteArray {
            val buf = ByteBuffer.allocate(19).order(ByteOrder.LITTLE_ENDIAN)
            buf.put("OpusHead".toByteArray(Charsets.US_ASCII))
            buf.put(1.toByte()) // Version 1
            buf.put(channels.toByte())
            buf.putShort(OPUS_PRE_SKIP_SAMPLES.toShort())
            buf.putInt(sampleRateHz)
            buf.putShort(0.toShort()) // Output gain (0 dB)
            buf.put(0.toByte()) // Channel mapping family 0 (RTP mono/stereo)
            return buf.array()
        }

        private fun longToNativeOrderBytes(value: Long): ByteArray =
            ByteBuffer.allocate(8).order(ByteOrder.nativeOrder()).putLong(value).array()
    }
}
