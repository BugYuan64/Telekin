package com.bugyuan64.telekin.media

import android.annotation.SuppressLint
import android.media.AudioFormat
import android.media.AudioRecord
import android.media.MediaRecorder
import android.media.audiofx.AcousticEchoCanceler
import android.media.audiofx.NoiseSuppressor
import android.os.Process
import android.util.Log
import java.util.concurrent.atomic.AtomicBoolean

/**
 * 16kHz 单声道 16-bit PCM 麦克风采集器：按 20ms 帧回调，供 `mic_up` DataChannel 上行发送。
 *
 * 使用 VOICE_COMMUNICATION 音源并尽力启用平台 AEC/降噪；权限由调用方在 UI 层申请。
 */
class MicUplink(private val onFrame: (ByteArray) -> Unit) {
    private val running = AtomicBoolean(false)
    private var thread: Thread? = null
    @Volatile
    private var record: AudioRecord? = null
    private var echoCanceler: AcousticEchoCanceler? = null
    private var noiseSuppressor: NoiseSuppressor? = null

    val isRunning: Boolean
        get() = running.get()

    @SuppressLint("MissingPermission")
    fun start(enableAec: Boolean): Boolean {
        if (running.get()) return true
        val minBuffer = runCatching {
            AudioRecord.getMinBufferSize(SAMPLE_RATE, CHANNEL_MASK, ENCODING)
        }.getOrDefault(-1)
        if (minBuffer <= 0) {
            Log.w(TAG, "AudioRecord minBufferSize unavailable: $minBuffer")
            return false
        }
        val audioRecord = runCatching {
            AudioRecord(
                MediaRecorder.AudioSource.VOICE_COMMUNICATION,
                SAMPLE_RATE,
                CHANNEL_MASK,
                ENCODING,
                maxOf(minBuffer, FRAME_BYTES * 8),
            )
        }.getOrElse { error ->
            Log.w(TAG, "创建 AudioRecord 失败", error)
            return false
        }
        if (audioRecord.state != AudioRecord.STATE_INITIALIZED) {
            runCatching { audioRecord.release() }
            Log.w(TAG, "AudioRecord 未初始化")
            return false
        }
        if (enableAec) {
            echoCanceler = runCatching {
                AcousticEchoCanceler.create(audioRecord.audioSessionId)?.apply { enabled = true }
            }.getOrNull()
            noiseSuppressor = runCatching {
                NoiseSuppressor.create(audioRecord.audioSessionId)?.apply { enabled = true }
            }.getOrNull()
        }
        record = audioRecord
        running.set(true)
        if (runCatching { audioRecord.startRecording() }.isFailure) {
            Log.w(TAG, "AudioRecord.startRecording 失败")
            running.set(false)
            releaseRecord()
            return false
        }
        thread = Thread({
            Process.setThreadPriority(Process.THREAD_PRIORITY_URGENT_AUDIO)
            try {
                val frame = ByteArray(FRAME_BYTES)
                var offset = 0
                while (running.get()) {
                    val read = runCatching { audioRecord.read(frame, offset, FRAME_BYTES - offset) }
                        .getOrDefault(-1)
                    if (read > 0) {
                        offset += read
                        if (offset >= FRAME_BYTES) {
                            if (running.get()) {
                                onFrame(frame.copyOf())
                            }
                            offset = 0
                        }
                    } else if (read < 0) {
                        Log.w(TAG, "AudioRecord 读取失败: $read")
                        break
                    }
                }
            } finally {
                running.set(false)
                runCatching { audioRecord.stop() }
                releaseRecord()
            }
        }, "TelekinMicUplink").apply {
            isDaemon = true
            start()
        }
        return true
    }

    fun stop() {
        running.getAndSet(false)
        runCatching { record?.stop() }
        val worker = thread
        if (worker != null && worker !== Thread.currentThread()) {
            runCatching { worker.join(500) }
        }
        if (worker == null || !worker.isAlive) {
            thread = null
            releaseRecord()
        }
    }

    @Synchronized
    private fun releaseRecord() {
        runCatching { echoCanceler?.release() }
        echoCanceler = null
        runCatching { noiseSuppressor?.release() }
        noiseSuppressor = null
        runCatching { record?.release() }
        record = null
    }

    companion object {
        private const val TAG = "MicUplink"
        const val SAMPLE_RATE = 16_000
        const val FRAME_BYTES = 640
        private const val CHANNEL_MASK = AudioFormat.CHANNEL_IN_MONO
        private const val ENCODING = AudioFormat.ENCODING_PCM_16BIT
    }
}
