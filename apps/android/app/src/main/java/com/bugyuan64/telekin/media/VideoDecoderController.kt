package com.bugyuan64.telekin.media

import android.media.MediaCodec
import android.media.MediaCodecList
import android.media.MediaFormat
import android.os.Build
import android.os.Handler
import android.os.HandlerThread
import android.os.Looper
import android.os.Message
import android.os.Process
import android.os.SystemClock
import android.util.Log
import android.view.Surface
import java.nio.ByteBuffer
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean
import kotlin.math.roundToInt

/**
 * Single encoded video access unit delivered from `telekin-core`.
 */
data class EncodedAu(
    val data: ByteArray,
    val ptsUs: Long,
    val isKeyframe: Boolean,
    val codecMime: String,
    val width: Int,
    val height: Int,
    val receivedAtMs: Long,
) {
    override fun equals(other: Any?): Boolean {
        if (this === other) return true
        if (other !is EncodedAu) return false
        return ptsUs == other.ptsUs &&
            isKeyframe == other.isKeyframe &&
            codecMime == other.codecMime &&
            width == other.width &&
            height == other.height &&
            receivedAtMs == other.receivedAtMs &&
            data.contentEquals(other.data)
    }

    override fun hashCode(): Int {
        var result = data.contentHashCode()
        result = 31 * result + ptsUs.hashCode()
        result = 31 * result + isKeyframe.hashCode()
        result = 31 * result + codecMime.hashCode()
        result = 31 * result + width
        result = 31 * result + height
        result = 31 * result + receivedAtMs.hashCode()
        return result
    }
}

/**
 * Low-latency bounded video AU queue (pure JVM-testable, zero Android dependencies).
 *
 * Policy:
 * - Capped to [maxDepth] (default 4) so decode latency cannot accumulate while
 *   tolerating short TURN/WAN jitter bursts without keyframe resync storms.
 * - Always preserves the latest keyframe over delta frames when full.
 * - Supports [requeueFront] so a keyframe rejected on temporary codec input saturation stays
 *   ahead of newer delta frames.
 * - On dequeue ([poll]), drops non-keyframes older than [staleDeltaThresholdMs] (default 350ms)
 *   and increments [droppedStale].
 */
class VideoAuQueue(
    val maxDepth: Int = DEFAULT_MAX_DEPTH,
    val staleDeltaThresholdMs: Long = DEFAULT_STALE_DELTA_THRESHOLD_MS,
) {
    private val lock = Any()
    private val items = ArrayList<EncodedAu>(maxDepth.coerceAtLeast(1) + 1)

    @Volatile
    var droppedOverflow: Long = 0L
        private set

    @Volatile
    var droppedStale: Long = 0L
        private set

    val size: Int
        get() = synchronized(lock) { items.size }

    val isEmpty: Boolean
        get() = synchronized(lock) { items.isEmpty() }

    /**
     * Non-blocking O(1) offer. Drops the oldest non-keyframe first if the queue is full,
     * always preserving the latest keyframe.
     */
    fun offer(au: EncodedAu): Boolean = synchronized(lock) {
        if (maxDepth <= 0) {
            droppedOverflow++
            return false
        }
        while (items.size >= maxDepth) {
            val oldestDeltaIdx = items.indexOfFirst { !it.isKeyframe }
            if (oldestDeltaIdx >= 0) {
                items.removeAt(oldestDeltaIdx)
                droppedOverflow++
            } else if (au.isKeyframe || items.size > 1) {
                // Only keyframes are queued; evict the oldest keyframe so the latest survives.
                items.removeAt(0)
                droppedOverflow++
            } else {
                // maxDepth == 1 and the sole queued frame is a keyframe while incoming is a delta:
                // keep the keyframe and drop the incoming delta.
                droppedOverflow++
                return false
            }
        }
        items.add(au)
        true
    }

    /**
     * Places a previously polled AU (typically a keyframe rejected when `dequeueInputBuffer`
     * returns `< 0`) back at the front of the queue (index 0) ahead of any newer P-frames.
     */
    fun requeueFront(au: EncodedAu) {
        synchronized(lock) {
            if (maxDepth <= 0) {
                droppedOverflow++
                return
            }
            if (items.size >= maxDepth &&
                au.isKeyframe &&
                items.any { it.isKeyframe && it.ptsUs >= au.ptsUs }
            ) {
                // A newer keyframe is already queued; do not displace it with an older keyframe.
                droppedOverflow++
                return
            }
            while (items.size >= maxDepth) {
                val lastDeltaIdx = items.indexOfLast { !it.isKeyframe }
                if (lastDeltaIdx >= 0) {
                    items.removeAt(lastDeltaIdx)
                    droppedOverflow++
                } else {
                    items.removeAt(0)
                    droppedOverflow++
                }
            }
            items.add(0, au)
        }
    }

    /**
     * Dequeues the next valid AU, skipping non-keyframes older than [staleDeltaThresholdMs].
     */
    fun poll(nowMs: Long): EncodedAu? = synchronized(lock) {
        while (items.isNotEmpty()) {
            val head = items.removeAt(0)
            if (!head.isKeyframe && (nowMs - head.receivedAtMs) > staleDeltaThresholdMs) {
                droppedStale++
                continue
            }
            return head
        }
        return null
    }

    fun clear() = synchronized(lock) {
        items.clear()
    }

    companion object {
        const val DEFAULT_MAX_DEPTH = 4
        const val DEFAULT_STALE_DELTA_THRESHOLD_MS = 350L
    }
}

/**
 * Pure JVM-testable state machine governing `waitingForKeyframe` recovery transitions so
 * lost delta frames (queue overflow, stale eviction, or saturated codec input buffers) never
 * cause subsequent P-frames to be fed into the decoder without a clean keyframe resync.
 */
class VideoDecodeRecoveryTracker(
    initialWaitingForKeyframe: Boolean = true,
) {
    var waitingForKeyframe: Boolean = initialWaitingForKeyframe
        private set

    var lastObservedOverflow: Long = 0L
        private set

    /**
     * Checks whether [currentOverflow] increased since the last drain tick.
     * When true, locks [waitingForKeyframe] = true and returns `true` to request a keyframe.
     * (If the next polled frame is a keyframe, it will still decode cleanly and clear the lock.)
     */
    fun observeOverflow(currentOverflow: Long): Boolean {
        if (currentOverflow > lastObservedOverflow) {
            lastObservedOverflow = currentOverflow
            waitingForKeyframe = true
            return true
        }
        return false
    }

    /**
     * Records whether stale delta frames were evicted while polling the queue.
     * When [droppedStaleDelta] is true, locks [waitingForKeyframe] = true and returns `true`
     * to request a keyframe.
     */
    fun observeStaleDrop(droppedStaleDelta: Boolean): Boolean {
        if (droppedStaleDelta) {
            waitingForKeyframe = true
            return true
        }
        return false
    }

    /**
     * Returns `true` if [au] can be queued into the codec now. Non-keyframes arriving while
     * [waitingForKeyframe] is true are skipped (`false`) until a keyframe arrives.
     */
    fun shouldFeedFrame(au: EncodedAu): Boolean = !waitingForKeyframe || au.isKeyframe

    /**
     * Records that [au] was successfully fed to `MediaCodec`.
     * A queued keyframe re-establishes the reference chain and clears [waitingForKeyframe].
     */
    fun onFrameQueued(au: EncodedAu) {
        if (au.isKeyframe) {
            waitingForKeyframe = false
        }
    }

    /**
     * Handles `dequeueInputBuffer(...) < 0` (codec input buffer momentarily saturated).
     *
     * - If [au] is a keyframe: returns `false` (caller re-queues it at the front of [VideoAuQueue]).
     * - If [au] is a non-keyframe: dropping this P-frame breaks subsequent P-frame references,
     *   so this locks [waitingForKeyframe] = true and returns `true` to request a keyframe.
     */
    fun onInputBufferUnavailable(au: EncodedAu): Boolean {
        if (au.isKeyframe) {
            return false
        }
        waitingForKeyframe = true
        return true
    }

    /**
     * Forces the tracker into keyframe-wait mode (on surface detach, reconfigure, or codec error).
     */
    fun markWaitingForKeyframe() {
        waitingForKeyframe = true
    }

    fun reset(waitingForKeyframe: Boolean = true, overflowBaseline: Long = 0L) {
        this.waitingForKeyframe = waitingForKeyframe
        this.lastObservedOverflow = overflowBaseline
    }
}

private data class VideoDecoderConfig(
    val codecMime: String,
    val width: Int,
    val height: Int,
    val sps: ByteArray,
    val pps: ByteArray,
    val hdr10: Boolean = false,
    val yuv444: Boolean = false,
) {
    override fun equals(other: Any?): Boolean {
        if (this === other) return true
        if (other !is VideoDecoderConfig) return false
        return codecMime == other.codecMime &&
            width == other.width &&
            height == other.height &&
            hdr10 == other.hdr10 &&
            yuv444 == other.yuv444 &&
            sps.contentEquals(other.sps) &&
            pps.contentEquals(other.pps)
    }

    override fun hashCode(): Int {
        var result = codecMime.hashCode()
        result = 31 * result + width
        result = 31 * result + height
        result = 31 * result + hdr10.hashCode()
        result = 31 * result + yuv444.hashCode()
        result = 31 * result + sps.contentHashCode()
        result = 31 * result + pps.contentHashCode()
        return result
    }
}

/**
 * Pure JVM-testable state machine governing `Surface` attach/detach/reconfigure/timeout lifecycles
 * so a stale `surfaceDestroyed`, `onDispose`, or timed-out detach never leaves `MediaCodec`
 * bound to or rendering onto a destroyed `Surface`.
 */
class SurfaceDetachCoordinator {
    private val lock = Any()
    private var attachGeneration: Long = 0L
    private var desiredSurfaceId: Int? = null
    private var activeSurfaceId: Int? = null
    private var pendingDetachCount: Int = 0
    private val invalidatedSurfaceIds = LinkedHashSet<Int>()

    @Volatile
    var surfaceDetaching: Boolean = false
        private set

    @Volatile
    var timedOutDetachCount: Int = 0
        private set

    fun onAttachRequested(surfaceId: Int): Long = synchronized(lock) {
        invalidatedSurfaceIds.remove(surfaceId)
        val gen = ++attachGeneration
        desiredSurfaceId = surfaceId
        if (pendingDetachCount == 0) {
            surfaceDetaching = false
        }
        gen
    }

    fun canCommitAttach(surfaceId: Int, generation: Long): Boolean = synchronized(lock) {
        !surfaceDetaching &&
            desiredSurfaceId == surfaceId &&
            generation == attachGeneration &&
            surfaceId !in invalidatedSurfaceIds
    }

    fun markAttached(surfaceId: Int) = synchronized(lock) {
        activeSurfaceId = surfaceId
    }

    fun onDetachRequested(targetSurfaceId: Int?): Boolean = synchronized(lock) {
        if (targetSurfaceId != null) {
            recordInvalidatedLocked(targetSurfaceId)
        } else {
            desiredSurfaceId?.let(::recordInvalidatedLocked)
            activeSurfaceId?.let(::recordInvalidatedLocked)
        }
        if (targetSurfaceId == null || desiredSurfaceId == targetSurfaceId) {
            desiredSurfaceId = null
        }
        val shouldDispatch = targetSurfaceId == null ||
            activeSurfaceId == targetSurfaceId ||
            desiredSurfaceId == null
        pendingDetachCount++
        surfaceDetaching = true
        shouldDispatch
    }

    fun onDetachDispatchFailed() = synchronized(lock) {
        if (pendingDetachCount > 0) {
            pendingDetachCount--
        }
        if (pendingDetachCount == 0) {
            surfaceDetaching = false
        }
    }

    fun onDetachTimedOut(targetSurfaceId: Int?) = synchronized(lock) {
        timedOutDetachCount++
        if (targetSurfaceId != null) {
            recordInvalidatedLocked(targetSurfaceId)
        } else {
            activeSurfaceId?.let(::recordInvalidatedLocked)
            desiredSurfaceId?.let(::recordInvalidatedLocked)
        }
        if (targetSurfaceId == null || desiredSurfaceId == targetSurfaceId) {
            desiredSurfaceId = null
        }
    }

    /** 强制解除超时 detach 对后续 attach 的阻塞（仅在 worker 长时间无响应时由看门狗调用）。 */
    fun onDetachTimeoutCleared() = synchronized(lock) {
        if (pendingDetachCount > 0) {
            pendingDetachCount--
        }
        if (pendingDetachCount == 0) {
            surfaceDetaching = false
        }
    }

    fun onWorkerHandleDetach(targetSurfaceId: Int?): Boolean = synchronized(lock) {
        val shouldRelease = targetSurfaceId == null || activeSurfaceId == targetSurfaceId
        if (shouldRelease) {
            activeSurfaceId?.let(::recordInvalidatedLocked)
            activeSurfaceId = null
        }
        shouldRelease
    }

    fun onWorkerFinishDetach(released: Boolean) = synchronized(lock) {
        if (pendingDetachCount > 0) {
            pendingDetachCount--
        }
        if (pendingDetachCount == 0 && !released) {
            surfaceDetaching = false
        }
    }

    fun isSurfaceValidForCodec(surfaceId: Int): Boolean = synchronized(lock) {
        !surfaceDetaching &&
            activeSurfaceId == surfaceId &&
            surfaceId !in invalidatedSurfaceIds
    }

    fun onRelease() = synchronized(lock) {
        desiredSurfaceId?.let(::recordInvalidatedLocked)
        activeSurfaceId?.let(::recordInvalidatedLocked)
        desiredSurfaceId = null
        activeSurfaceId = null
        surfaceDetaching = true
    }

    fun activeSurfaceIdentity(): Int? = synchronized(lock) { activeSurfaceId }

    fun desiredSurfaceIdentity(): Int? = synchronized(lock) { desiredSurfaceId }

    private fun recordInvalidatedLocked(surfaceId: Int) {
        invalidatedSurfaceIds.add(surfaceId)
        while (invalidatedSurfaceIds.size > MAX_TRACKED_INVALIDATED_SURFACES) {
            val oldest = invalidatedSurfaceIds.firstOrNull() ?: break
            invalidatedSurfaceIds.remove(oldest)
        }
    }

    companion object {
        private const val MAX_TRACKED_INVALIDATED_SURFACES = 32
    }
}

private data class AttachSurfaceRequest(
    val surface: Surface,
    val surfaceId: Int,
    val attachGeneration: Long,
)

private data class DetachSurfaceRequest(
    val targetSurface: Surface?,
    val targetSurfaceId: Int?,
    val releaseSurface: Boolean = true,
    val onDetached: (() -> Unit)? = null,
    val completed: AtomicBoolean = AtomicBoolean(false),
    val timedOut: AtomicBoolean = AtomicBoolean(false),
)

/**
 * Hardware-accelerated low-latency [MediaCodec] video decoder rendering directly to a [Surface].
 *
 * All [MediaCodec] operations execute exclusively on a dedicated
 * [Process.THREAD_PRIORITY_URGENT_DISPLAY] worker thread so neither the UI thread nor
 * Rust/JNI callbacks ever block on codec I/O.
 */
class VideoDecoderController(
    private val onRequestKeyframe: () -> Unit,
    private val onVideoSizeChanged: (Int, Int) -> Unit,
    private val onRenderedFps: (Int) -> Unit,
    private val onError: ((String) -> Unit)? = null,
    private val onDecoderConfigFallback: ((codecMime: String, hdr10: Boolean, yuv444: Boolean, reason: String) -> Unit)? = null,
    private val onFrameAvailabilityChanged: ((Boolean) -> Unit)? = null,
) {
    val auQueue: VideoAuQueue = VideoAuQueue()

    private val released = AtomicBoolean(false)
    private val surfaceCoordinator = SurfaceDetachCoordinator()

    private val workerThread = HandlerThread(
        "TelekinVideoDecoder",
        Process.THREAD_PRIORITY_URGENT_DISPLAY,
    ).apply { start() }

    private val workerHandler: Handler = Handler(workerThread.looper) { msg ->
        handleWorkerMessage(msg)
        true
    }
    private val mainHandler: Handler = Handler(Looper.getMainLooper())

    // Worker-thread-only state below.
    private var activeSurface: Surface? = null
    private var activeSurfaceId: Int? = null
    private var pendingAttachRequest: AttachSurfaceRequest? = null
    private var desiredConfig: VideoDecoderConfig? = null
    private var configuredConfig: VideoDecoderConfig? = null
    private var codec: MediaCodec? = null
    private val recoveryTracker = VideoDecodeRecoveryTracker(initialWaitingForKeyframe = true)
    private var lastKeyframeRequestAtMs: Long = 0L
    private var lastReportedWidth: Int = 0
    private var lastReportedHeight: Int = 0
    private var renderedFramesInWindow: Int = 0
    private var fpsWindowStartMs: Long = SystemClock.elapsedRealtime()
    private var smoothedRenderedFps: Float = 0f
    private var preferSoftwareCodec: Boolean = false
    private var disableLowLatencyHints: Boolean = false
    private var configuredAtMs: Long = 0L
    private var fedSinceConfigure: Int = 0
    private var renderedSinceConfigure: Int = 0
    private var stallReported: Boolean = false
    private var drainTicksRemaining: Int = 0
    private var frameAvailable: Boolean = false
    private var deferredDetach: DetachSurfaceRequest? = null
    private val bufferInfo = MediaCodec.BufferInfo()

    private fun setFrameAvailable(available: Boolean) {
        if (frameAvailable == available) return
        frameAvailable = available
        onFrameAvailabilityChanged?.invoke(available)
    }

    init {
        workerHandler.sendEmptyMessageDelayed(MSG_FPS_TICK, FPS_REPORT_INTERVAL_MS)
    }

    fun attachSurface(surface: Surface) {
        if (released.get()) return
        val surfaceId = System.identityHashCode(surface)
        val gen = surfaceCoordinator.onAttachRequested(surfaceId)
        workerHandler.obtainMessage(
            MSG_ATTACH_SURFACE,
            AttachSurfaceRequest(surface, surfaceId, gen),
        ).sendToTarget()
    }

    /**
     * Detaches the output [Surface] asynchronously (non-blocking for the UI thread).
     *
     * The decoder worker stops/releases any [MediaCodec] bound to [surface], optionally releases
     * the [Surface] wrapper, then posts [onDetached] back to the main thread (used by TextureView
     * to release its SurfaceTexture only after the codec has fully detached).
     *
     * When [surface] is non-null, only tears down the codec if [surface] matches the currently
     * bound surface (preventing a stale `surfaceDestroyed` or `onDispose` callback from detaching
     * a newly attached surface during rapid rotation). Passing `null` unconditionally detaches.
     */
    fun detachSurface(
        surface: Surface? = null,
        releaseSurface: Boolean = true,
        onDetached: (() -> Unit)? = null,
    ) {
        if (released.get()) {
            if (releaseSurface && surface != null) runCatching { surface.release() }
            onDetached?.invoke()
            return
        }
        val targetId = surface?.let { System.identityHashCode(it) }
        // 竖屏/横屏切换或布局重建会先销毁旧 TextureView、紧接着创建新 TextureView。
        // 当前仍在解码的活跃 Surface 先延迟释放，等新 Surface 到达后通过
        // MediaCodec.setOutputSurface 热切换，避免释放重建解码器与等待新关键帧。
        val canDeferHandoff = targetId != null &&
            surfaceCoordinator.activeSurfaceIdentity() == targetId &&
            !surfaceCoordinator.surfaceDetaching
        val req = DetachSurfaceRequest(
            targetSurface = surface,
            targetSurfaceId = targetId,
            releaseSurface = releaseSurface,
            onDetached = onDetached,
        )
        if (canDeferHandoff) {
            val deferredMsg = workerHandler.obtainMessage(MSG_DEFER_DETACH, req)
            if (workerHandler.sendMessageAtFrontOfQueue(deferredMsg)) {
                return
            }
        }
        surfaceCoordinator.onDetachRequested(targetId)
        workerHandler.removeMessages(MSG_DRAIN)
        val msg = workerHandler.obtainMessage(MSG_DETACH_SURFACE, req)
        if (!workerHandler.sendMessageAtFrontOfQueue(msg)) {
            surfaceCoordinator.onDetachDispatchFailed()
            if (releaseSurface && surface != null) runCatching { surface.release() }
            onDetached?.invoke()
        } else {
            mainHandler.postDelayed({
                if (req.completed.get()) return@postDelayed
                if (req.timedOut.compareAndSet(false, true)) {
                    Log.w(TAG, "Surface detach timeout target=$targetId; force clearing coordinator state")
                    surfaceCoordinator.onDetachTimedOut(targetId)
                    surfaceCoordinator.onDetachTimeoutCleared()
                    if (releaseSurface && surface != null) runCatching { surface.release() }
                    onDetached?.let { cb -> runCatching { cb() } }
                }
            }, SURFACE_DETACH_TIMEOUT_MS)
        }
    }

    fun onVideoConfig(
        codecMime: String,
        width: Int,
        height: Int,
        sps: ByteArray,
        pps: ByteArray,
        hdr10: Boolean = false,
        yuv444: Boolean = false,
    ) {
        if (released.get()) return
        val cfg = VideoDecoderConfig(
            codecMime = codecMime.ifBlank { MIME_VIDEO_AVC },
            width = width.coerceAtLeast(16),
            height = height.coerceAtLeast(16),
            sps = sps.copyOf(),
            pps = pps.copyOf(),
            hdr10 = hdr10,
            yuv444 = yuv444,
        )
        workerHandler.obtainMessage(MSG_CONFIG, cfg).sendToTarget()
    }

    /**
     * Non-blocking O(1) entry point safe to call directly from Rust/JNI callback threads.
     *
     * Expects [EncodedAu.receivedAtMs] in monotonic milliseconds (`SystemClock.elapsedRealtime()`).
     * If `receivedAtMs <= 0`, stamps the current monotonic timestamp automatically.
     */
    fun enqueueAu(au: EncodedAu) {
        if (released.get()) return
        val stamped = if (au.receivedAtMs <= 0L) {
            au.copy(receivedAtMs = SystemClock.elapsedRealtime())
        } else {
            au
        }
        auQueue.offer(stamped)
        if (!surfaceCoordinator.surfaceDetaching && !workerHandler.hasMessages(MSG_DRAIN)) {
            workerHandler.sendEmptyMessage(MSG_DRAIN)
        }
    }

    /** 会话开始/结束/重连时重置解码器状态，避免复用旧会话的解码器与首帧标志。 */
    fun resetForSession() {
        if (released.get()) return
        workerHandler.obtainMessage(MSG_RESET).sendToTarget()
    }

    /** 控制端加载超时兜底：强制重建解码器并立即请求新的关键帧。 */
    fun forceRecover() {
        if (released.get()) return
        workerHandler.obtainMessage(MSG_FORCE_RECOVER).sendToTarget()
    }

    /** 画质档位/分辨率上限变化时恢复尝试硬解（清除软解与低延迟关闭回退标记）。 */
    fun onStreamProfileChanged() {
        if (released.get()) return
        workerHandler.obtainMessage(MSG_PROFILE_CHANGED).sendToTarget()
    }

    fun release() {
        if (!released.compareAndSet(false, true)) return
        surfaceCoordinator.onRelease()
        auQueue.clear()
        val latch = CountDownLatch(1)
        workerHandler.removeCallbacksAndMessages(null)
        val msg = workerHandler.obtainMessage(MSG_RELEASE, latch)
        if (workerHandler.sendMessageAtFrontOfQueue(msg)) {
            try {
                latch.await(RELEASE_TIMEOUT_MS, TimeUnit.MILLISECONDS)
            } catch (_: InterruptedException) {
                Thread.currentThread().interrupt()
            }
        }
        workerThread.quitSafely()
    }

    private fun handleWorkerMessage(msg: Message) {
        when (msg.what) {
            MSG_ATTACH_SURFACE -> {
                val req = msg.obj as? AttachSurfaceRequest ?: return
                pendingAttachRequest = null
                tryCommitAttach(req)
            }

            MSG_DETACH_SURFACE -> {
                finalizeDetachNow(msg.obj as? DetachSurfaceRequest)
            }

            MSG_DEFER_DETACH -> {
                val req = msg.obj as? DetachSurfaceRequest ?: return
                val target = req.targetSurface
                if (target != null &&
                    activeSurface === target &&
                    codec != null &&
                    !released.get() &&
                    !surfaceCoordinator.surfaceDetaching
                ) {
                    // 旧 Surface 暂时保持有效，解码器继续输出到旧 Surface，等待新 Surface 热切换。
                    deferredDetach?.let { previous ->
                        if (previous !== req) {
                            if (previous.targetSurface === target) {
                                // 同一 Surface 的重复 detach 请求：保留原延迟请求，仅完成重复请求。
                                completeDetachRequest(req)
                                return
                            }
                            deferredDetach = null
                            completeDetachRequest(previous)
                        }
                    }
                    deferredDetach = req
                    workerHandler.sendMessageDelayed(
                        workerHandler.obtainMessage(MSG_FINALIZE_DEFERRED_DETACH, req),
                        SURFACE_HANDOFF_TIMEOUT_MS,
                    )
                    return
                }
                // 非活跃 Surface 或解码器已停：标记 detach 并清理（若已不再绑定活跃 Surface，
                // SurfaceDetachCoordinator 会拒绝释放新解码器，仅释放目标 Surface）。
                surfaceCoordinator.onDetachRequested(req.targetSurfaceId)
                finalizeDetachNow(req)
            }

            MSG_FINALIZE_DEFERRED_DETACH -> {
                val req = msg.obj as? DetachSurfaceRequest ?: return
                if (deferredDetach !== req) return
                deferredDetach = null
                surfaceCoordinator.onDetachRequested(req.targetSurfaceId)
                finalizeDetachNow(req)
            }

            MSG_CONFIG -> {
                val cfg = msg.obj as? VideoDecoderConfig ?: return
                val changed = desiredConfig != cfg
                desiredConfig = cfg
                if (changed || codec == null) {
                    reconfigureIfReady(forceReconfigure = changed)
                    scheduleImmediateDrain()
                }
            }

            MSG_DRAIN -> {
                drainPipeline()
            }

            MSG_FPS_TICK -> {
                // 静态桌面仅每 500ms 重发一帧；兜底周期性 drain，避免单个关键帧输出晚于
                // 短延迟 drain 后长期留在解码器输出队列里不渲染。
                if (!surfaceCoordinator.surfaceDetaching && codec != null && !auQueue.isEmpty) {
                    drainPipeline()
                } else if (!surfaceCoordinator.surfaceDetaching && codec != null) {
                    drainOutputBuffers()
                }
                checkDecodeStall()
                reportFpsWindow()
                if (!released.get()) {
                    workerHandler.sendEmptyMessageDelayed(MSG_FPS_TICK, FPS_REPORT_INTERVAL_MS)
                }
            }

            MSG_PROFILE_CHANGED -> {
                if (preferSoftwareCodec || disableLowLatencyHints) {
                    Log.i(TAG, "Stream profile changed; retrying hardware decoder with default low-latency hints")
                    preferSoftwareCodec = false
                    disableLowLatencyHints = false
                    stallReported = false
                    stopAndReleaseCodec()
                    recoveryTracker.markWaitingForKeyframe()
                    reconfigureIfReady(forceReconfigure = true)
                    lastKeyframeRequestAtMs = 0L
                    requestKeyframeThrottled()
                }
            }

            MSG_FORCE_RECOVER -> {
                Log.i(
                    TAG,
                    "forceRecover surface=${activeSurface != null} config=${desiredConfig != null} codec=${codec != null} fed=$fedSinceConfigure rendered=$renderedSinceConfigure",
                )
                stopAndReleaseCodec()
                recoveryTracker.markWaitingForKeyframe()
                stallReported = false
                // 保留 stall 检测设置的 disableLowLatencyHints，避免看门狗覆盖 stall 恢复策略。
                reconfigureIfReady(forceReconfigure = true)
                // 即使参数集仍不完整，也必须继续请求关键帧，不能只等下一次 GOP。
                lastKeyframeRequestAtMs = 0L
                requestKeyframeThrottled()
                if (!auQueue.isEmpty) scheduleImmediateDrain()
            }

            MSG_RESET -> {
                auQueue.clear()
                pendingAttachRequest = null
                desiredConfig = null
                configuredConfig = null
                stopAndReleaseCodec()
                dropDeferredDetach()
                recoveryTracker.reset(waitingForKeyframe = true, overflowBaseline = auQueue.droppedOverflow)
                stallReported = false
                disableLowLatencyHints = false
                preferSoftwareCodec = false
                lastKeyframeRequestAtMs = 0L
                lastReportedWidth = 0
                lastReportedHeight = 0
                renderedFramesInWindow = 0
                fpsWindowStartMs = SystemClock.elapsedRealtime()
                smoothedRenderedFps = 0f
                setFrameAvailable(false)
                // 新 Surface 可能已建立但尚未收到参数集，复位后立即唤醒主机首帧。
                requestKeyframeThrottled()
            }

            MSG_RELEASE -> {
                activeSurface = null
                activeSurfaceId = null
                pendingAttachRequest = null
                desiredConfig = null
                stopAndReleaseCodec()
                dropDeferredDetach()
                (msg.obj as? CountDownLatch)?.countDown()
            }
        }
    }

    private fun trySetOutputSurface(activeCodec: MediaCodec, surface: Surface): Boolean {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.M) return false
        return try {
            activeCodec.setOutputSurface(surface)
            true
        } catch (t: Throwable) {
            Log.w(TAG, "MediaCodec.setOutputSurface failed; falling back to decoder rebuild", t)
            false
        }
    }

    private fun completeDetachRequest(req: DetachSurfaceRequest?) {
        if (req == null || req.completed.get()) return
        req.completed.set(true)
        workerHandler.removeMessages(MSG_FINALIZE_DEFERRED_DETACH, req)
        if (!req.timedOut.get()) {
            if (req.releaseSurface) {
                req.targetSurface?.let { runCatching { it.release() } }
            }
            req.onDetached?.let { cb -> mainHandler.post { runCatching { cb() } } }
        }
    }

    /** 会话复位/释放时丢弃尚未等到新 Surface 的延迟 detach，避免旧 Surface 泄漏。 */
    /** 必须在 `stopAndReleaseCodec()` 之后调用：此时解码器已脱离 Surface，可安全释放。 */
    private fun dropDeferredDetach() {
        val pending = deferredDetach ?: return
        deferredDetach = null
        workerHandler.removeMessages(MSG_FINALIZE_DEFERRED_DETACH, pending)
        val targetId = pending.targetSurfaceId
        if (targetId != null) {
            surfaceCoordinator.onDetachRequested(targetId)
            surfaceCoordinator.onWorkerHandleDetach(targetId)
            surfaceCoordinator.onWorkerFinishDetach(released.get())
        }
        if (activeSurface === pending.targetSurface) {
            activeSurface = null
            activeSurfaceId = null
        }
        completeDetachRequest(pending)
    }

    private fun finalizeDetachNow(req: DetachSurfaceRequest?) {
        val target = req?.targetSurface
        val targetId = req?.targetSurfaceId
        // 若同一目标 Surface 还存在尚未完成的延迟 detach，一并取消定时器并在 codec 停止后完成回调，
        // 避免延迟请求残留导致 Surface/SurfaceTexture 泄漏。
        val pendingDeferred = deferredDetach?.takeIf { deferred ->
            req == null || deferred.targetSurface === target || targetId == null || deferred.targetSurfaceId == targetId
        }
        if (pendingDeferred !== null) {
            deferredDetach = null
            workerHandler.removeMessages(MSG_FINALIZE_DEFERRED_DETACH, pendingDeferred)
        }
        try {
            val coordinatorSaysRelease = surfaceCoordinator.onWorkerHandleDetach(targetId)
            if (coordinatorSaysRelease || target == null || activeSurface === target) {
                activeSurface = null
                activeSurfaceId = null
                stopAndReleaseCodec()
                recoveryTracker.markWaitingForKeyframe()
            }
        } finally {
            surfaceCoordinator.onWorkerFinishDetach(released.get())
            completeDetachRequest(req)
            if (pendingDeferred !== req) {
                completeDetachRequest(pendingDeferred)
            }
        }
        // A new Surface may have arrived while the previous detach was still pending.
        val pending = pendingAttachRequest
        pendingAttachRequest = null
        if (!released.get() && pending != null && !surfaceCoordinator.surfaceDetaching) {
            tryCommitAttach(pending)
        }
        if (!released.get() && !surfaceCoordinator.surfaceDetaching && activeSurface != null && !auQueue.isEmpty) {
            scheduleImmediateDrain()
        }
    }

    private fun tryCommitAttach(req: AttachSurfaceRequest) {
        if (released.get()) return
        if (!surfaceCoordinator.canCommitAttach(req.surfaceId, req.attachGeneration) ||
            !req.surface.isValid
        ) {
            if (req.surface.isValid && surfaceCoordinator.desiredSurfaceIdentity() == req.surfaceId) {
                pendingAttachRequest = req
            }
            return
        }
        if (activeSurface === req.surface) return
        val previousSurface = activeSurface
        val activeCodec = codec
        if (previousSurface != null && activeCodec != null) {
            // 同一会话内切换竖屏/横屏或重建 TextureView：优先热切换输出 Surface，
            // 保留 MediaCodec 已配置状态与参考帧，无需重新等待关键帧。
            if (trySetOutputSurface(activeCodec, req.surface)) {
                activeSurface = req.surface
                activeSurfaceId = req.surfaceId
                surfaceCoordinator.markAttached(req.surfaceId)
                deferredDetach?.let { pending ->
                    deferredDetach = null
                    completeDetachRequest(pending)
                }
                Log.i(TAG, "switched decoder output surface without restart surface=${req.surfaceId}")
                scheduleImmediateDrain()
                return
            }
            // 个别厂商解码器不支持热切换：回收旧解码器后按新 Surface 重新配置。
            stopAndReleaseCodec()
            recoveryTracker.markWaitingForKeyframe()
            deferredDetach?.let { pending ->
                deferredDetach = null
                completeDetachRequest(pending)
            }
        } else {
            deferredDetach?.let { pending ->
                deferredDetach = null
                completeDetachRequest(pending)
            }
        }
        activeSurface = req.surface
        activeSurfaceId = req.surfaceId
        surfaceCoordinator.markAttached(req.surfaceId)
        reconfigureIfReady(forceReconfigure = true)
        // Surface 挂接后若尚未配置解码器，立即请求关键帧以提前唤醒主机编码器。
        if (codec == null) {
            lastKeyframeRequestAtMs = 0L
            requestKeyframeThrottled()
        }
        scheduleImmediateDrain()
    }

    private fun drainPipeline() {
        if (released.get() || surfaceCoordinator.surfaceDetaching) return
        val surface = activeSurface
        val surfaceId = activeSurfaceId
        if (surface == null || surfaceId == null || !surface.isValid ||
            !surfaceCoordinator.isSurfaceValidForCodec(surfaceId)
        ) {
            if (codec != null) {
                activeSurface = null
                activeSurfaceId = null
                stopAndReleaseCodec()
                recoveryTracker.markWaitingForKeyframe()
            }
            return
        }

        // Detect queue overflow since last drain: lock waitingForKeyframe and request resync.
        // If the next polled frame is a keyframe, it will decode cleanly and clear the lock.
        if (recoveryTracker.observeOverflow(auQueue.droppedOverflow)) {
            requestKeyframeThrottled()
        }

        val nowMs = SystemClock.elapsedRealtime()
        val staleBefore = auQueue.droppedStale
        val au = auQueue.poll(nowMs)
        if (recoveryTracker.observeStaleDrop(auQueue.droppedStale > staleBefore)) {
            requestKeyframeThrottled()
        }

        if (au != null) {
            processAccessUnit(au)
        }

        drainOutputBuffers()

        if (!released.get() && !surfaceCoordinator.surfaceDetaching) {
            if (!auQueue.isEmpty && !workerHandler.hasMessages(MSG_DRAIN)) {
                workerHandler.sendEmptyMessage(MSG_DRAIN)
            } else if (drainTicksRemaining > 0 && !workerHandler.hasMessages(MSG_DRAIN)) {
                // 输入已送入解码器后继续短周期轮询输出队列，覆盖高分辨率关键帧解码延迟。
                drainTicksRemaining--
                workerHandler.sendEmptyMessageDelayed(MSG_DRAIN, SHORT_DRAIN_RETRY_DELAY_MS)
            }
        }
    }

    private fun processAccessUnit(au: EncodedAu) {
        if (released.get() || surfaceCoordinator.surfaceDetaching) return

        // Bootstrap config from an inline keyframe if onVideoConfig was not called yet.
        val existingConfig = desiredConfig
        if (existingConfig == null) {
            if (au.width > 0 && au.height > 0 && au.isKeyframe) {
                val mime = au.codecMime.ifBlank { MIME_VIDEO_AVC }
                val (sps, pps) = extractInlineConfigForMime(mime, au.data)
                desiredConfig = VideoDecoderConfig(
                    codecMime = mime,
                    width = au.width,
                    height = au.height,
                    sps = sps,
                    pps = pps,
                )
            } else {
                recoveryTracker.markWaitingForKeyframe()
                requestKeyframeThrottled()
                return
            }
        } else if (
            au.width > 0 &&
            au.height > 0 &&
            (au.width != existingConfig.width ||
                au.height != existingConfig.height ||
                (au.codecMime.isNotBlank() &&
                    !au.codecMime.equals(existingConfig.codecMime, ignoreCase = true)))
        ) {
            val targetMime = au.codecMime.ifBlank { existingConfig.codecMime }
            val mimeChanged = !targetMime.equals(existingConfig.codecMime, ignoreCase = true)
            val (extractedSps, extractedPps) = if (au.isKeyframe) {
                extractInlineConfigForMime(targetMime, au.data)
            } else {
                ByteArray(0) to ByteArray(0)
            }
            val nextSps = when {
                extractedSps.isNotEmpty() -> extractedSps
                mimeChanged -> ByteArray(0)
                else -> existingConfig.sps
            }
            val nextPps = when {
                extractedPps.isNotEmpty() -> extractedPps
                mimeChanged -> ByteArray(0)
                else -> existingConfig.pps
            }
            desiredConfig = existingConfig.copy(
                codecMime = targetMime,
                width = au.width,
                height = au.height,
                sps = nextSps,
                pps = nextPps,
            )
            reconfigureIfReady(forceReconfigure = true)
        } else if (
            au.isKeyframe &&
            (existingConfig.sps.isEmpty() || existingConfig.pps.isEmpty()) &&
            (existingConfig.codecMime.equals(MIME_VIDEO_AVC, ignoreCase = true) ||
                existingConfig.codecMime.equals(MIME_VIDEO_HEVC, ignoreCase = true))
        ) {
            // 首配可能仅携带部分参数集（例如已收到 SPS、PPS 尚未到达）。只补缺失项，
            // 否则 missingCsd 会让后续每个关键帧都被丢弃，加载遮罩永远无法解除。
            val (extractedSps, extractedPps) = extractInlineConfigForMime(existingConfig.codecMime, au.data)
            val nextSps = if (existingConfig.sps.isEmpty()) extractedSps else existingConfig.sps
            val nextPps = if (existingConfig.pps.isEmpty()) extractedPps else existingConfig.pps
            if (nextSps !== existingConfig.sps || nextPps !== existingConfig.pps) {
                desiredConfig = existingConfig.copy(sps = nextSps, pps = nextPps)
                reconfigureIfReady(forceReconfigure = true)
            }
        }

        if (codec == null) {
            reconfigureIfReady(forceReconfigure = false)
        }
        val activeCodec = codec ?: return

        if (!recoveryTracker.shouldFeedFrame(au)) {
            requestKeyframeThrottled()
            return
        }

        try {
            var inputIndex = activeCodec.dequeueInputBuffer(INPUT_DEQUEUE_TIMEOUT_US)
            if (inputIndex < 0) {
                // 输入缓冲被占满通常是已解码输出未及时 release：在短预算内主动排空输出并重试，
                // 避免仅 2ms 拿不到输入缓冲就丢弃 P 帧并锁死等关键帧。
                val retryDeadline = SystemClock.elapsedRealtime() + INPUT_SATURATION_RETRY_BUDGET_MS
                while (inputIndex < 0 && SystemClock.elapsedRealtime() < retryDeadline) {
                    drainOutputBuffers()
                    inputIndex = activeCodec.dequeueInputBuffer(INPUT_DEQUEUE_TIMEOUT_US)
                }
            }
            if (inputIndex < 0) {
                Log.w(
                    TAG,
                    "Input buffer still saturated after ${INPUT_SATURATION_RETRY_BUDGET_MS}ms; " +
                        "requeue keyframe or resync P-frame (isKeyframe=${au.isKeyframe})",
                )
                if (au.isKeyframe) {
                    auQueue.requeueFront(au)
                } else if (recoveryTracker.onInputBufferUnavailable(au)) {
                    requestKeyframeThrottled()
                }
                drainOutputBuffers()
                scheduleShortDrain()
                return
            }

            val inputBuffer = activeCodec.getInputBuffer(inputIndex)
            if (inputBuffer == null || inputBuffer.capacity() < au.data.size) {
                activeCodec.queueInputBuffer(inputIndex, 0, 0, au.ptsUs, 0)
                handleCodecFailure("Input buffer too small for AU (${au.data.size} bytes)")
                return
            }

            inputBuffer.clear()
            inputBuffer.put(au.data)
            val flags = if (au.isKeyframe) MediaCodec.BUFFER_FLAG_KEY_FRAME else 0
            activeCodec.queueInputBuffer(inputIndex, 0, au.data.size, au.ptsUs, flags)
            recoveryTracker.onFrameQueued(au)
            fedSinceConfigure++
            drainTicksRemaining = maxOf(drainTicksRemaining, 10)
            scheduleShortDrain()
        } catch (t: Throwable) {
            handleCodecFailure("MediaCodec queueInputBuffer failed: ${t.message}")
        }
    }

    private fun drainOutputBuffers() {
        if (released.get() || surfaceCoordinator.surfaceDetaching) return
        val surface = activeSurface
        val surfaceId = activeSurfaceId
        if (surface == null || surfaceId == null || !surface.isValid ||
            !surfaceCoordinator.isSurfaceValidForCodec(surfaceId)
        ) {
            return
        }
        val activeCodec = codec ?: return

        try {
            var drained = 0
            while (drained < MAX_OUTPUT_DRAIN_PER_TICK) {
                if (released.get() || surfaceCoordinator.surfaceDetaching ||
                    !surfaceCoordinator.isSurfaceValidForCodec(surfaceId)
                ) {
                    break
                }
                val outIndex = activeCodec.dequeueOutputBuffer(bufferInfo, 0L)
                when {
                    outIndex >= 0 -> {
                        // Surface 输出模式下部分硬件解码器（MediaTek 等）会把 BufferInfo.size 置 0，
                        // 不能以 size > 0 判断是否渲染，否则会 releaseOutputBuffer(render=false) 导致整屏黑。
                        val render = !surfaceCoordinator.surfaceDetaching &&
                            surfaceCoordinator.isSurfaceValidForCodec(surfaceId) &&
                            activeSurface?.isValid == true
                        activeCodec.releaseOutputBuffer(outIndex, render)
                        if (render) {
                            renderedFramesInWindow++
                            renderedSinceConfigure++
                            if (renderedSinceConfigure == 1) {
                                Log.i(
                                    TAG,
                                    "first frame rendered after ${SystemClock.elapsedRealtime() - configuredAtMs}ms (software=$preferSoftwareCodec)",
                                )
                                setFrameAvailable(true)
                            }
                        }
                        drained++
                    }

                    outIndex == MediaCodec.INFO_OUTPUT_FORMAT_CHANGED -> {
                        handleOutputFormatChanged(activeCodec.outputFormat)
                    }

                    outIndex == MediaCodec.INFO_TRY_AGAIN_LATER -> {
                        break
                    }

                    else -> {
                        break
                    }
                }
            }
        } catch (t: Throwable) {
            handleCodecFailure("MediaCodec dequeueOutputBuffer failed: ${t.message}")
        }
    }

    private fun handleOutputFormatChanged(format: MediaFormat) {
        val width = if (
            format.containsKey("crop-left") && format.containsKey("crop-right")
        ) {
            format.getInteger("crop-right") - format.getInteger("crop-left") + 1
        } else if (format.containsKey(MediaFormat.KEY_WIDTH)) {
            format.getInteger(MediaFormat.KEY_WIDTH)
        } else {
            desiredConfig?.width ?: 0
        }

        val height = if (
            format.containsKey("crop-top") && format.containsKey("crop-bottom")
        ) {
            format.getInteger("crop-bottom") - format.getInteger("crop-top") + 1
        } else if (format.containsKey(MediaFormat.KEY_HEIGHT)) {
            format.getInteger(MediaFormat.KEY_HEIGHT)
        } else {
            desiredConfig?.height ?: 0
        }

        if (width > 0 && height > 0 && (width != lastReportedWidth || height != lastReportedHeight)) {
            lastReportedWidth = width
            lastReportedHeight = height
            onVideoSizeChanged(width, height)
        }
    }

    private fun reconfigureIfReady(forceReconfigure: Boolean) {
        if (released.get() || surfaceCoordinator.surfaceDetaching) return
        val surface = activeSurface
        val surfaceId = activeSurfaceId
        val cfg = desiredConfig
        if (surface == null || surfaceId == null || !surface.isValid || cfg == null ||
            !surfaceCoordinator.isSurfaceValidForCodec(surfaceId)
        ) {
            return
        }
        if (!forceReconfigure && codec != null && configuredConfig == cfg) return
        // media_raw 的 VideoConfig 首配可能不带参数集：等待首个关键帧提取 inline SPS/PPS/VPS 后再配置。
        val missingCsd = (
            cfg.codecMime.equals(MIME_VIDEO_AVC, ignoreCase = true) &&
                (cfg.sps.isEmpty() || cfg.pps.isEmpty())
            ) || (
            cfg.codecMime.equals(MIME_VIDEO_HEVC, ignoreCase = true) &&
                cfg.sps.isEmpty()
            )
        if (missingCsd) {
            return
        }

        stopAndReleaseCodec()
        recoveryTracker.markWaitingForKeyframe()

        // 优先硬件解码器；配置失败时自动尝试软件解码器（如 c2.android.avc.decoder），
        // 避免个别厂商硬解对非对齐尺寸或低延迟参数直接黑屏且无任何画面。
        val candidates = buildList {
            if (preferSoftwareCodec) {
                softwareDecoderName(cfg.codecMime)?.let { add(it to true) }
                add(null to false)
            } else {
                add(null to false)
                softwareDecoderName(cfg.codecMime)?.let { add(it to true) }
            }
        }.distinctBy { it.first }

        var selected: MediaCodec? = null
        var selectedSoftware = false
        var lastFailure: String? = null
        for ((codecName, isSoftware) in candidates) {
            if (released.get() || surfaceCoordinator.surfaceDetaching ||
                !surface.isValid || !surfaceCoordinator.isSurfaceValidForCodec(surfaceId)
            ) {
                return
            }
            val created = try {
                if (codecName == null) {
                    MediaCodec.createDecoderByType(cfg.codecMime)
                } else {
                    MediaCodec.createByCodecName(codecName)
                }
            } catch (t: Throwable) {
                lastFailure = "Unable to create decoder (${codecName ?: cfg.codecMime}): ${t.message}"
                continue
            }
            if (released.get() || surfaceCoordinator.surfaceDetaching ||
                !surface.isValid || !surfaceCoordinator.isSurfaceValidForCodec(surfaceId)
            ) {
                runCatching { created.release() }
                return
            }
            var configuredOk = configureCodec(
                created,
                cfg,
                surface,
                enableLowLatencyHints = !isSoftware && !disableLowLatencyHints,
            )
            if (!configuredOk && !released.get() && !surfaceCoordinator.surfaceDetaching &&
                surface.isValid && surfaceCoordinator.isSurfaceValidForCodec(surfaceId)
            ) {
                runCatching { created.reset() }
                configuredOk = configureCodec(created, cfg, surface, enableLowLatencyHints = false)
            }
            if (!configuredOk) {
                runCatching { created.release() }
                lastFailure = "Failed to configure MediaCodec for ${cfg.codecMime} ${cfg.width}x${cfg.height} (hdr10=${cfg.hdr10}, yuv444=${cfg.yuv444})"
                continue
            }
            if (released.get() || surfaceCoordinator.surfaceDetaching ||
                !surface.isValid || !surfaceCoordinator.isSurfaceValidForCodec(surfaceId)
            ) {
                runCatching { created.release() }
                return
            }
            selected = created
            selectedSoftware = isSoftware
            if (isSoftware && !preferSoftwareCodec) {
                Log.w(TAG, "Hardware decoder unavailable for ${cfg.codecMime} ${cfg.width}x${cfg.height}; using software decoder $codecName")
            }
            break
        }

        val created = selected
        if (created == null) {
            val reason = lastFailure
                ?: "Failed to configure MediaCodec for ${cfg.codecMime} ${cfg.width}x${cfg.height} (hdr10=${cfg.hdr10}, yuv444=${cfg.yuv444})"
            handleCodecFailure(reason)
            notifyFallbackIfAdvanced(cfg, reason)
            return
        }

        try {
            created.start()
            codec = created
            configuredConfig = cfg
            preferSoftwareCodec = selectedSoftware
            configuredAtMs = SystemClock.elapsedRealtime()
            fedSinceConfigure = 0
            renderedSinceConfigure = 0
            stallReported = false
            drainTicksRemaining = 0
            if (cfg.width != lastReportedWidth || cfg.height != lastReportedHeight) {
                lastReportedWidth = cfg.width
                lastReportedHeight = cfg.height
                onVideoSizeChanged(cfg.width, cfg.height)
            }
            Log.i(
                TAG,
                "decoder configured mime=${cfg.codecMime} size=${cfg.width}x${cfg.height} software=$selectedSoftware",
            )
            lastKeyframeRequestAtMs = 0L
            requestKeyframeThrottled()
        } catch (t: Throwable) {
            runCatching { created.release() }
            val reason = "MediaCodec start failed: ${t.message}"
            handleCodecFailure(reason)
            notifyFallbackIfAdvanced(cfg, reason)
        }
    }

    private fun notifyFallbackIfAdvanced(cfg: VideoDecoderConfig, reason: String) {
        val isAdvanced = cfg.hdr10 ||
            cfg.yuv444 ||
            !cfg.codecMime.equals(MIME_VIDEO_AVC, ignoreCase = true)
        if (isAdvanced) {
            onDecoderConfigFallback?.invoke(cfg.codecMime, cfg.hdr10, cfg.yuv444, reason)
        }
    }

    private fun configureCodec(
        mediaCodec: MediaCodec,
        cfg: VideoDecoderConfig,
        surface: Surface,
        enableLowLatencyHints: Boolean,
    ): Boolean {
        return try {
            val (formatWidth, formatHeight) = alignedVideoSize(mediaCodec, cfg)
            val format = MediaFormat.createVideoFormat(cfg.codecMime, formatWidth, formatHeight)
            // 部分硬件解码器默认输入缓冲过小，高分辨率/4:4:4/10-bit 首帧 IDR 会直接入队失败；按像素 4 字节预留。
            val suggestedInputBytes = cfg.width.toLong() * cfg.height.toLong() * 4L
            format.setInteger(
                MediaFormat.KEY_MAX_INPUT_SIZE,
                suggestedInputBytes.coerceIn(4L * 1024L * 1024L, 32L * 1024L * 1024L).toInt(),
            )
            when {
                cfg.codecMime.equals(MIME_VIDEO_AVC, ignoreCase = true) -> {
                    if (cfg.sps.isNotEmpty()) {
                        format.setByteBuffer("csd-0", ByteBuffer.wrap(ensureAnnexB(cfg.sps)))
                    }
                    if (cfg.pps.isNotEmpty()) {
                        format.setByteBuffer("csd-1", ByteBuffer.wrap(ensureAnnexB(cfg.pps)))
                    }
                }

                cfg.codecMime.equals(MIME_VIDEO_HEVC, ignoreCase = true) -> {
                    val combined = concatAnnexB(cfg.sps, cfg.pps)
                    if (combined.isNotEmpty()) {
                        format.setByteBuffer("csd-0", ByteBuffer.wrap(combined))
                    }
                }

                cfg.codecMime.equals(MIME_VIDEO_AV1, ignoreCase = true) -> {
                    // AV1 decoders parse inline Sequence Header OBUs directly; csd-0 is not required.
                }

                else -> {
                    val combined = concatAnnexB(cfg.sps, cfg.pps)
                    if (combined.isNotEmpty()) {
                        format.setByteBuffer("csd-0", ByteBuffer.wrap(combined))
                    }
                }
            }

            // 主机管线统一输出 BT.709 有限范围（HDR10 为 BT.2020/PQ），显式声明颜色元数据，
            // 避免解码器因 SPS VUI 未描述传输函数而自行推断造成画面偏暗/偏色。
            format.setInteger(
                MediaFormat.KEY_COLOR_STANDARD,
                if (cfg.hdr10) MediaFormat.COLOR_STANDARD_BT2020 else MediaFormat.COLOR_STANDARD_BT709,
            )
            format.setInteger(
                MediaFormat.KEY_COLOR_TRANSFER,
                if (cfg.hdr10) MediaFormat.COLOR_TRANSFER_ST2084 else MediaFormat.COLOR_TRANSFER_SDR_VIDEO,
            )
            format.setInteger(MediaFormat.KEY_COLOR_RANGE, MediaFormat.COLOR_RANGE_LIMITED)

            if (enableLowLatencyHints) {
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                    format.setInteger(MediaFormat.KEY_LOW_LATENCY, 1)
                }
                format.setInteger(MediaFormat.KEY_PRIORITY, 0)
            }

            mediaCodec.configure(format, surface, null, 0)
            true
        } catch (t: Throwable) {
            Log.w(TAG, "MediaCodec.configure(lowLatency=$enableLowLatencyHints) failed", t)
            false
        }
    }

    private fun handleCodecFailure(reason: String) {
        Log.e(TAG, reason)
        val wasConfigured = codec != null
        val failedConfig = configuredConfig ?: desiredConfig
        stopAndReleaseCodec()
        recoveryTracker.markWaitingForKeyframe()
        onError?.invoke(reason)
        if (wasConfigured && failedConfig != null) {
            notifyFallbackIfAdvanced(failedConfig, reason)
        }
        requestKeyframeThrottled()
    }

    private fun softwareDecoderName(mime: String): String? {
        val infos = runCatching { MediaCodecList(MediaCodecList.REGULAR_CODECS).codecInfos }.getOrNull() ?: return null
        return infos.asSequence()
            .filter { info ->
                !info.isEncoder &&
                    info.supportedTypes.any { it.equals(mime, ignoreCase = true) } &&
                    info.isSoftwareOnly
            }
            .sortedByDescending { it.name.contains("android", ignoreCase = true) }
            .map { it.name }
            .firstOrNull()
    }

    /** 将 MediaFormat 宽高对齐到解码器要求的对齐粒度，避免 16 像素宏块未对齐导致黑屏。 */
    private fun alignedVideoSize(codec: MediaCodec, cfg: VideoDecoderConfig): Pair<Int, Int> {
        val videoCaps = runCatching {
            codec.codecInfo.getCapabilitiesForType(cfg.codecMime).videoCapabilities
        }.getOrNull() ?: return cfg.width to cfg.height
        val widthAlign = videoCaps.widthAlignment.takeIf { it > 0 } ?: 2
        val heightAlign = videoCaps.heightAlignment.takeIf { it > 0 } ?: 2
        val alignedW = ((cfg.width + widthAlign - 1) / widthAlign) * widthAlign
        val alignedH = ((cfg.height + heightAlign - 1) / heightAlign) * heightAlign
        val supported = runCatching { videoCaps.isSizeSupported(alignedW, alignedH) }.getOrDefault(false)
        return if (supported) alignedW to alignedH else cfg.width to cfg.height
    }

    /** 解码器配置成功后连续 3 秒有输入帧但没有任何输出渲染时，切换到软件解码器，避免厂商硬解静默黑屏。 */
    private fun checkDecodeStall() {
        if (released.get() || surfaceCoordinator.surfaceDetaching) return
        if (codec == null || configuredAtMs == 0L) return
        if (renderedSinceConfigure > 0 || fedSinceConfigure < 3) return
        val now = SystemClock.elapsedRealtime()
        if (now - configuredAtMs < DECODE_STALL_TIMEOUT_MS) return
        val cfg = desiredConfig ?: return
        if (!preferSoftwareCodec) {
            if (!disableLowLatencyHints) {
                Log.w(
                    TAG,
                    "No frames rendered after $fedSinceConfigure queued inputs; retry hardware decoder without low-latency hints",
                )
                disableLowLatencyHints = true
                stopAndReleaseCodec()
                recoveryTracker.markWaitingForKeyframe()
                reconfigureIfReady(forceReconfigure = true)
                if (codec != null) {
                    lastKeyframeRequestAtMs = 0L
                    requestKeyframeThrottled()
                    return
                }
            }
            val swName = softwareDecoderName(cfg.codecMime)
            if (swName != null) {
                Log.w(TAG, "No frames rendered after $fedSinceConfigure queued inputs; switching to software decoder $swName")
                preferSoftwareCodec = true
                stopAndReleaseCodec()
                recoveryTracker.markWaitingForKeyframe()
                reconfigureIfReady(forceReconfigure = true)
                if (codec != null) {
                    lastKeyframeRequestAtMs = 0L
                    requestKeyframeThrottled()
                    return
                }
            }
        }
        if (!stallReported) {
            stallReported = true
            val reason =
                "视频解码器未输出画面（codec=${configuredConfig?.codecMime ?: cfg.codecMime}, fed=$fedSinceConfigure）"
            onError?.invoke(reason)
            notifyFallbackIfAdvanced(cfg, reason)
        }
    }

    private fun stopAndReleaseCodec() {
        setFrameAvailable(false)
        configuredAtMs = 0L
        fedSinceConfigure = 0
        renderedSinceConfigure = 0
        drainTicksRemaining = 0
        val existing = codec ?: return
        codec = null
        configuredConfig = null
        try {
            existing.stop()
        } catch (_: Throwable) {
            // Codec may already be in an error or uninitialized state.
        }
        try {
            existing.release()
        } catch (_: Throwable) {
            // Ignore release errors during teardown.
        }
    }

    private fun requestKeyframeThrottled() {
        val now = SystemClock.elapsedRealtime()
        if (now - lastKeyframeRequestAtMs >= KEYFRAME_REQUEST_COOLDOWN_MS) {
            lastKeyframeRequestAtMs = now
            onRequestKeyframe()
        }
    }

    private fun reportFpsWindow() {
        val now = SystemClock.elapsedRealtime()
        val elapsedMs = now - fpsWindowStartMs
        if (elapsedMs >= FPS_REPORT_INTERVAL_MS) {
            val instantFps = ((renderedFramesInWindow * 1000L) / elapsedMs.coerceAtLeast(1L)).toInt()
            renderedFramesInWindow = 0
            fpsWindowStartMs = now
            // 平滑 1 秒瞬时窗口，避免静止画面省流补帧与动态画面之间出现 2↔60 的显示跳变。
            smoothedRenderedFps = when {
                instantFps <= 0 -> 0f
                smoothedRenderedFps <= 0f -> instantFps.toFloat()
                else -> smoothedRenderedFps * 0.75f + instantFps * 0.25f
            }
            onRenderedFps(smoothedRenderedFps.roundToInt())
        }
    }

    private fun scheduleImmediateDrain() {
        if (!released.get() && !surfaceCoordinator.surfaceDetaching && !workerHandler.hasMessages(MSG_DRAIN)) {
            workerHandler.sendEmptyMessage(MSG_DRAIN)
        }
    }

    private fun scheduleShortDrain() {
        if (!released.get() && !surfaceCoordinator.surfaceDetaching && !workerHandler.hasMessages(MSG_DRAIN)) {
            workerHandler.sendEmptyMessageDelayed(MSG_DRAIN, SHORT_DRAIN_DELAY_MS)
        }
    }

    private fun extractInlineConfigForMime(mime: String, data: ByteArray): Pair<ByteArray, ByteArray> =
        when {
            mime.equals(MIME_VIDEO_AVC, ignoreCase = true) -> extractH264SpsPps(data)
            mime.equals(MIME_VIDEO_HEVC, ignoreCase = true) -> extractHevcParameterSets(data) to ByteArray(0)
            else -> ByteArray(0) to ByteArray(0)
        }

    private fun ensureAnnexB(nal: ByteArray): ByteArray {
        if (nal.size >= 4 && nal[0] == 0.toByte() && nal[1] == 0.toByte() &&
            ((nal[2] == 0.toByte() && nal[3] == 1.toByte()) || nal[2] == 1.toByte())
        ) {
            return nal
        }
        if (nal.size >= 3 && nal[0] == 0.toByte() && nal[1] == 0.toByte() && nal[2] == 1.toByte()) {
            return nal
        }
        val out = ByteArray(4 + nal.size)
        out[0] = 0
        out[1] = 0
        out[2] = 0
        out[3] = 1
        System.arraycopy(nal, 0, out, 4, nal.size)
        return out
    }

    private fun concatAnnexB(first: ByteArray, second: ByteArray): ByteArray {
        val a = if (first.isNotEmpty()) ensureAnnexB(first) else ByteArray(0)
        val b = if (second.isNotEmpty()) ensureAnnexB(second) else ByteArray(0)
        val out = ByteArray(a.size + b.size)
        System.arraycopy(a, 0, out, 0, a.size)
        System.arraycopy(b, 0, out, a.size, b.size)
        return out
    }

    companion object {
        private const val TAG = "VideoDecoderController"

        private const val MSG_ATTACH_SURFACE = 1
        private const val MSG_DETACH_SURFACE = 2
        private const val MSG_CONFIG = 3
        private const val MSG_DRAIN = 4
        private const val MSG_FPS_TICK = 5
        private const val MSG_RELEASE = 6
        private const val MSG_FORCE_RECOVER = 7
        private const val MSG_RESET = 8
        private const val MSG_DEFER_DETACH = 9
        private const val MSG_FINALIZE_DEFERRED_DETACH = 10
        private const val MSG_PROFILE_CHANGED = 11

        private const val INPUT_DEQUEUE_TIMEOUT_US = 2_000L
        private const val INPUT_SATURATION_RETRY_BUDGET_MS = 24L
        private const val MAX_OUTPUT_DRAIN_PER_TICK = 8
        private const val SHORT_DRAIN_DELAY_MS = 4L
        private const val SHORT_DRAIN_RETRY_DELAY_MS = 12L
        private const val KEYFRAME_REQUEST_COOLDOWN_MS = 1_000L
        private const val DECODE_STALL_TIMEOUT_MS = 2_000L
        private const val FPS_REPORT_INTERVAL_MS = 1_000L
        private const val SURFACE_DETACH_TIMEOUT_MS = 2_000L
        private const val SURFACE_HANDOFF_TIMEOUT_MS = 2_000L
        private const val RELEASE_TIMEOUT_MS = 800L

        private const val HEVC_NAL_VPS = 32
        private const val HEVC_NAL_SPS = 33
        private const val HEVC_NAL_PPS = 34

        private fun findAnnexBStartCodes(data: ByteArray): List<Int> {
            val starts = ArrayList<Int>(6)
            var i = 0
            while (i + 2 < data.size) {
                if (data[i] == 0.toByte() && data[i + 1] == 0.toByte()) {
                    if (data[i + 2] == 1.toByte()) {
                        starts.add(i)
                        i += 3
                        continue
                    } else if (i + 3 < data.size &&
                        data[i + 2] == 0.toByte() &&
                        data[i + 3] == 1.toByte()
                    ) {
                        starts.add(i)
                        i += 4
                        continue
                    }
                }
                i++
            }
            return starts
        }

        /**
         * Best-effort Annex-B H.264 SPS (NAL type 7) / PPS (NAL type 8) extractor for keyframes
         * arriving before an explicit `onVideoConfig` callback.
         */
        internal fun extractH264SpsPps(data: ByteArray): Pair<ByteArray, ByteArray> {
            var sps = ByteArray(0)
            var pps = ByteArray(0)
            val starts = findAnnexBStartCodes(data)
            for (idx in starts.indices) {
                val start = starts[idx]
                val end = if (idx + 1 < starts.size) starts[idx + 1] else data.size
                val prefixLen = if (start + 3 < data.size &&
                    data[start + 2] == 0.toByte() &&
                    data[start + 3] == 1.toByte()
                ) {
                    4
                } else {
                    3
                }
                val nalHeaderPos = start + prefixLen
                if (nalHeaderPos >= end) continue
                val nalType = data[nalHeaderPos].toInt() and 0x1F
                if (nalType == 7 && sps.isEmpty()) {
                    sps = data.copyOfRange(start, end)
                } else if (nalType == 8 && pps.isEmpty()) {
                    pps = data.copyOfRange(start, end)
                }
            }
            return sps to pps
        }

        /**
         * Best-effort Annex-B HEVC parameter-set extractor collecting VPS (NAL type 32),
         * SPS (NAL type 33), and PPS (NAL type 34) concatenated in canonical Annex-B order
         * for `MediaFormat`'s `csd-0` buffer.
         */
        internal fun extractHevcParameterSets(data: ByteArray): ByteArray {
            var vps = ByteArray(0)
            var sps = ByteArray(0)
            var pps = ByteArray(0)
            val starts = findAnnexBStartCodes(data)
            for (idx in starts.indices) {
                val start = starts[idx]
                val end = if (idx + 1 < starts.size) starts[idx + 1] else data.size
                val prefixLen = if (start + 3 < data.size &&
                    data[start + 2] == 0.toByte() &&
                    data[start + 3] == 1.toByte()
                ) {
                    4
                } else {
                    3
                }
                val nalHeaderPos = start + prefixLen
                if (nalHeaderPos + 1 >= end) continue
                val nalType = ((data[nalHeaderPos].toInt() and 0xFF) ushr 1) and 0x3F
                when (nalType) {
                    HEVC_NAL_VPS -> if (vps.isEmpty()) vps = data.copyOfRange(start, end)
                    HEVC_NAL_SPS -> if (sps.isEmpty()) sps = data.copyOfRange(start, end)
                    HEVC_NAL_PPS -> if (pps.isEmpty()) pps = data.copyOfRange(start, end)
                }
            }
            val total = vps.size + sps.size + pps.size
            if (total == 0) return ByteArray(0)
            val out = ByteArray(total)
            var offset = 0
            if (vps.isNotEmpty()) {
                System.arraycopy(vps, 0, out, offset, vps.size)
                offset += vps.size
            }
            if (sps.isNotEmpty()) {
                System.arraycopy(sps, 0, out, offset, sps.size)
                offset += sps.size
            }
            if (pps.isNotEmpty()) {
                System.arraycopy(pps, 0, out, offset, pps.size)
            }
            return out
        }
    }
}
