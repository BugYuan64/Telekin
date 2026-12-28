package com.bugyuan64.telekin.input

import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.view.MotionEvent
import com.bugyuan64.telekin.data.MobileTouchMode
import kotlin.math.abs
import kotlin.math.hypot

/**
 * Remote mouse button dispatched by [TouchController].
 */
enum class PointerButton {
    LEFT,
    RIGHT,
    MIDDLE,
}

/**
 * Tactile feedback events emitted by [TouchController] when haptics are enabled.
 */
enum class HapticCue {
    TAP,
    LONG_PRESS_LEFT_HOLD,
    DRAG_START,
    MIDDLE_CLICK,
}

/**
 * Decoupled action sink wired to Compose viewport state and `CoreBridge` in Wave 2.
 */
interface TouchActionListener {
    /** Called synchronously on cursor update for zero-recomposition `graphicsLayer` positioning. */
    fun onCursorMoved(position: NormalizedPoint)

    /** Called when cursor is synchronized from remote host (not a local touch movement). */
    fun onRemoteCursorMoved(position: NormalizedPoint) {
        onCursorMoved(position)
    }

    /** Dispatches normalized `(0..1, 0..1)` remote pointer movement. */
    fun onPointerMove(x: Float, y: Float)

    /** Dispatches remote mouse button press or release at the virtual cursor. */
    fun onMouseButton(button: PointerButton, pressed: Boolean, x: Float, y: Float)

    /** Dispatches remote mouse wheel delta (already scaled by speed and scroll direction). */
    fun onMouseWheel(deltaX: Float, deltaY: Float)

    /** Updates local viewport zoom (`1.0f..4.0f`) and pan offset in stage pixels. */
    fun onViewportTransformChanged(zoom: Float, panX: Float, panY: Float)

    /** Emits a haptic feedback cue when [TouchController.hapticFeedback] is true. */
    fun onHaptic(cue: HapticCue) {}
}

/**
 * Native Android [MotionEvent] gesture state machine supporting exclusively
 * [MobileTouchMode.IMMERSIVE] and [MobileTouchMode.TRACKPAD].
 *
 * Trackpad gesture matrix（与桌面触控板一致）:
 * - 1-finger drag: relative cursor motion (with optional adaptive precision/flick curve).
 * - 1-finger tap: left click down+up at virtual cursor.
 * - 1-finger long-press (450ms, no movement): hold LEFT button; dragging while held drags the
 *   remote cursor with the left button down; releasing the finger releases the left button.
 * - 1-finger double-tap & hold (within 280ms and 28dp): alternate fast left-button drag.
 * - Right click / middle (wheel) click are dispatched by dedicated on-screen buttons or 3-finger tap.
 * - 2-finger pinch: local viewport zoom (1.0x–4.0x) anchored to midpoint + pan when zoomed > 1.05x.
 * - 2-finger parallel drag (when zoom <= 1.05x): 2D wheel scrolling with inertial momentum release.
 */
class TouchController(
    private val listener: TouchActionListener,
    density: Float = 1.0f,
    private val mainHandler: Handler = Handler(Looper.getMainLooper()),
) {
    private enum class TwoFingerMode {
        UNDECIDED,
        PINCH_OR_PAN,
        SCROLL,
    }

    var touchMode: MobileTouchMode = MobileTouchMode.TRACKPAD
    var sensitivity: Float = 1.0f
    var wheelSpeed: Float = 1.0f
    var naturalScroll: Boolean = false
    var adaptivePointerCurve: Boolean = true
    var inertialScroll: Boolean = true
    var hapticFeedback: Boolean = true

    var density: Float = if (density.isFinite() && density > 0f) density else 1.0f
        set(value) {
            field = if (value.isFinite() && value > 0f) value else 1.0f
        }

    var cursor: NormalizedPoint = NormalizedPoint(0.5f, 0.5f)
        private set

    var zoom: Float = 1.0f
        private set

    var panX: Float = 0f
        private set

    var panY: Float = 0f
        private set

    var isTapDragging: Boolean = false
        private set

    private var stageWidth: Float = 1f
    private var stageHeight: Float = 1f
    private var videoBox: VideoViewportRect = VideoViewportRect(0f, 0f, 1f, 1f)

    // Gesture tracking state
    private var primaryPointerId: Int = MotionEvent.INVALID_POINTER_ID
    private var maxPointerCount: Int = 0
    private var downTimeMs: Long = 0L
    private var downX: Float = 0f
    private var downY: Float = 0f
    private var lastX: Float = 0f
    private var lastY: Float = 0f
    private var lastMoveTimeMs: Long = 0L
    private var movedBeyondSlop: Boolean = false
    private var longPressTriggered: Boolean = false
    private var isLongPressLeftHeld: Boolean = false

    // Double-tap & hold memory
    private var lastTapAtMs: Long = -1L
    private var lastTapX: Float = 0f
    private var lastTapY: Float = 0f

    // Two-finger state
    private var twoFingerMode: TwoFingerMode = TwoFingerMode.UNDECIDED
    private var twoFingerStartSpan: Float = 0f
    private var twoFingerStartMidX: Float = 0f
    private var twoFingerStartMidY: Float = 0f
    private var prevMidX: Float = 0f
    private var prevMidY: Float = 0f
    private var prevSpan: Float = 0f
    private var twoFingerScrolled: Boolean = false
    private var pinchZoomEngaged: Boolean = false

    // Three-finger tap state
    private var threeFingerDownTimeMs: Long = 0L
    private var threeFingerStartX: Float = 0f
    private var threeFingerStartY: Float = 0f
    private var threeFingerMoved: Boolean = false

    // Inertial scroll driver
    private val inertialScroller = InertialScroller()
    private var inertialRunning: Boolean = false
    private var lastInertialTickMs: Long = 0L

    private val longPressRunnable = Runnable {
        if (maxPointerCount == 1 && !movedBeyondSlop && !isTapDragging && primaryPointerId != MotionEvent.INVALID_POINTER_ID) {
            longPressTriggered = true
            isLongPressLeftHeld = true
            clearTapMemory()
            emitHaptic(HapticCue.LONG_PRESS_LEFT_HOLD)
            // 长按 = 按住左键，直到手指抬起才释放；期间移动手指即左键拖拽。
            listener.onMouseButton(PointerButton.LEFT, pressed = true, x = cursor.x, y = cursor.y)
        }
    }

    private val inertialTickRunnable = object : Runnable {
        override fun run() {
            if (!inertialRunning) return
            val now = SystemClock.uptimeMillis()
            val frameMs = (now - lastInertialTickMs).toFloat().coerceIn(4f, 64f)
            lastInertialTickMs = now

            val step = inertialScroller.step(frameMs)
            if (step.deltaX != 0f || step.deltaY != 0f) {
                dispatchScaledWheel(step.deltaX, step.deltaY)
            }
            if (step.active && inertialRunning) {
                mainHandler.postDelayed(this, INERTIAL_FRAME_INTERVAL_MS)
            } else {
                inertialRunning = false
            }
        }
    }

    fun updateViewportGeometry(
        stageWidth: Float,
        stageHeight: Float,
        videoWidth: Int,
        videoHeight: Int,
    ) {
        this.stageWidth = if (stageWidth.isFinite() && stageWidth > 0f) stageWidth else 1f
        this.stageHeight = if (stageHeight.isFinite() && stageHeight > 0f) stageHeight else 1f
        this.videoBox = computeContainedVideoRect(this.stageWidth, this.stageHeight, videoWidth, videoHeight)

        val (clampedX, clampedY) = clampPanOffset(panX, panY, this.stageWidth, this.stageHeight, zoom)
        if (clampedX != panX || clampedY != panY) {
            panX = clampedX
            panY = clampedY
            listener.onViewportTransformChanged(zoom, panX, panY)
        }
    }

    fun syncCursorFromRemote(x: Float, y: Float) {
        if (!x.isFinite() || !y.isFinite()) return
        cursor = NormalizedPoint(x.coerceIn(0f, 1f), y.coerceIn(0f, 1f))
        listener.onRemoteCursorMoved(cursor)
    }

    fun resetViewportTransform() {
        if (zoom != 1.0f || panX != 0f || panY != 0f) {
            zoom = 1.0f
            panX = 0f
            panY = 0f
            listener.onViewportTransformChanged(zoom, panX, panY)
        }
    }

    /**
     * Releases any active drag, cancels timers/momentum, and resets all gesture state.
     */
    fun reset() {
        cancelLongPress()
        stopInertialScroll()
        releaseTapDragIfActive()
        releaseLongPressLeftIfActive()
        clearTapMemory()
        resetTransientGestureState()
    }

    fun onTouchEvent(event: MotionEvent): Boolean {
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN -> handleActionDown(event)
            MotionEvent.ACTION_POINTER_DOWN -> handlePointerDown(event)
            MotionEvent.ACTION_MOVE -> handleActionMove(event)
            MotionEvent.ACTION_POINTER_UP -> handlePointerUp(event)
            MotionEvent.ACTION_UP -> handleActionUp(event)
            MotionEvent.ACTION_CANCEL -> handleActionCancel()
            else -> return false
        }
        return true
    }

    private fun handleActionDown(event: MotionEvent) {
        stopInertialScroll()
        cancelLongPress()

        primaryPointerId = event.getPointerId(0)
        maxPointerCount = 1
        downTimeMs = event.eventTime
        downX = event.x
        downY = event.y
        lastX = event.x
        lastY = event.y
        lastMoveTimeMs = event.eventTime
        movedBeyondSlop = false
        longPressTriggered = false
        isLongPressLeftHeld = false
        twoFingerMode = TwoFingerMode.UNDECIDED
        twoFingerScrolled = false
        pinchZoomEngaged = false
        threeFingerMoved = false

        val tapDragRadiusPx = TAP_DRAG_MAX_DISTANCE_DP * density
        if (shouldStartTapDrag(
                lastTapAtMs = lastTapAtMs,
                lastTapX = lastTapX,
                lastTapY = lastTapY,
                nowMs = event.eventTime,
                x = event.x,
                y = event.y,
                windowMs = TAP_DRAG_WINDOW_MS,
                maxDistancePx = tapDragRadiusPx,
            )
        ) {
            clearTapMemory()
            isTapDragging = true
            listener.onMouseButton(PointerButton.LEFT, pressed = true, x = cursor.x, y = cursor.y)
            emitHaptic(HapticCue.DRAG_START)
        } else {
            scheduleLongPress()
        }
    }

    private fun handlePointerDown(event: MotionEvent) {
        cancelLongPress()
        releaseTapDragIfActive()
        releaseLongPressLeftIfActive()
        stopInertialScroll()

        val count = event.pointerCount
        if (count > maxPointerCount) {
            maxPointerCount = count
        }

        when (count) {
            2 -> initTwoFingerTracking(event)
            3 -> initThreeFingerTracking(event)
        }
    }

    private fun handleActionMove(event: MotionEvent) {
        when (event.pointerCount) {
            1 -> {
                if (maxPointerCount == 1) {
                    handleSingleFingerMove(event)
                }
            }

            2 -> {
                if (maxPointerCount <= 2) {
                    handleTwoFingerMove(event)
                }
            }

            3 -> {
                val (cx, cy) = computeCentroid(event, 3)
                if (hypot(cx - threeFingerStartX, cy - threeFingerStartY) > THREE_FINGER_SLOP_DP * density) {
                    threeFingerMoved = true
                }
            }
        }
    }

    private fun handlePointerUp(event: MotionEvent) {
        cancelLongPress()
        val countBeforeUp = event.pointerCount
        val liftedIdx = event.actionIndex

        if (countBeforeUp == 2) {
            if (twoFingerScrolled) {
                startInertialScrollIfEligible()
                twoFingerScrolled = false
            }
            val remainingIdx = if (liftedIdx == 0) 1 else 0
            primaryPointerId = event.getPointerId(remainingIdx)
            lastX = event.getX(remainingIdx)
            lastY = event.getY(remainingIdx)
            lastMoveTimeMs = event.eventTime
            twoFingerMode = TwoFingerMode.UNDECIDED
        } else if (countBeforeUp == 3) {
            // Re-anchor 2-finger midpoint on remaining 2 fingers without jumping.
            val indices = ArrayList<Int>(2)
            for (i in 0 until countBeforeUp) {
                if (i != liftedIdx) indices.add(i)
            }
            if (indices.size == 2) {
                val x0 = event.getX(indices[0])
                val y0 = event.getY(indices[0])
                val x1 = event.getX(indices[1])
                val y1 = event.getY(indices[1])
                prevMidX = (x0 + x1) * 0.5f
                prevMidY = (y0 + y1) * 0.5f
                prevSpan = hypot(x1 - x0, y1 - y0)
            }
        }
    }

    private fun handleActionUp(event: MotionEvent) {
        cancelLongPress()

        if (isTapDragging) {
            releaseTapDragIfActive()
            resetTransientGestureState()
            return
        }

        if (isLongPressLeftHeld) {
            releaseLongPressLeftIfActive()
            resetTransientGestureState()
            return
        }

        if (twoFingerScrolled) {
            startInertialScrollIfEligible()
            resetTransientGestureState()
            return
        }

        when (maxPointerCount) {
            1 -> {
                val elapsed = event.eventTime - downTimeMs
                if (!movedBeyondSlop && !longPressTriggered && elapsed < longPressTimeoutMs()) {
                    dispatchClick(PointerButton.LEFT)
                    emitHaptic(HapticCue.TAP)
                    lastTapAtMs = event.eventTime
                    lastTapX = event.x
                    lastTapY = event.y
                }
            }

            3 -> {
                val elapsed = event.eventTime - threeFingerDownTimeMs
                if (!threeFingerMoved && elapsed in 0L..THREE_FINGER_TAP_MAX_MS) {
                    clearTapMemory()
                    dispatchClick(PointerButton.MIDDLE)
                    emitHaptic(HapticCue.MIDDLE_CLICK)
                }
            }
        }

        resetTransientGestureState()
    }

    private fun handleActionCancel() {
        cancelLongPress()
        stopInertialScroll()
        releaseTapDragIfActive()
        releaseLongPressLeftIfActive()
        resetTransientGestureState()
    }

    private fun handleSingleFingerMove(event: MotionEvent) {
        val ptrIdx = event.findPointerIndex(primaryPointerId)
        if (ptrIdx < 0) return

        val x = event.getX(ptrIdx)
        val y = event.getY(ptrIdx)
        val dxPx = x - lastX
        val dyPx = y - lastY
        val dtMs = maxOf(1L, event.eventTime - lastMoveTimeMs).toFloat()

        if (!movedBeyondSlop && hypot(x - downX, y - downY) > TOUCH_SLOP_DP * density) {
            movedBeyondSlop = true
            cancelLongPress()
        }

        if (dxPx != 0f || dyPx != 0f) {
            // Evaluate adaptive speed curve in density-independent dp/ms so feel matches across DPIs.
            val dxDp = dxPx / density
            val dyDp = dyPx / density
            val (adjDxDp, adjDyDp) = computeAdaptivePointerDelta(
                dx = dxDp,
                dy = dyDp,
                dtMs = dtMs,
                enabled = adaptivePointerCurve,
            )
            val adjDxPx = adjDxDp * density
            val adjDyPx = adjDyDp * density

            val next = computeTrackpadCursorStep(
                current = cursor,
                dx = adjDxPx,
                dy = adjDyPx,
                videoBox = videoBox,
                zoom = zoom,
                sensitivity = sensitivity,
            )
            if (next != cursor) {
                cursor = next
                listener.onCursorMoved(next)
                listener.onPointerMove(next.x, next.y)
            }
        }

        lastX = x
        lastY = y
        lastMoveTimeMs = event.eventTime
    }

    private fun initTwoFingerTracking(event: MotionEvent) {
        val x0 = event.getX(0)
        val y0 = event.getY(0)
        val x1 = event.getX(1)
        val y1 = event.getY(1)
        val midX = (x0 + x1) * 0.5f
        val midY = (y0 + y1) * 0.5f
        val span = hypot(x1 - x0, y1 - y0)

        twoFingerStartMidX = midX
        twoFingerStartMidY = midY
        twoFingerStartSpan = span
        prevMidX = midX
        prevMidY = midY
        prevSpan = span
        twoFingerScrolled = false
        pinchZoomEngaged = false
        twoFingerMode = if (zoom > ZOOM_PAN_THRESHOLD) TwoFingerMode.PINCH_OR_PAN else TwoFingerMode.UNDECIDED
    }

    private fun handleTwoFingerMove(event: MotionEvent) {
        val x0 = event.getX(0)
        val y0 = event.getY(0)
        val x1 = event.getX(1)
        val y1 = event.getY(1)
        val midX = (x0 + x1) * 0.5f
        val midY = (y0 + y1) * 0.5f
        val span = hypot(x1 - x0, y1 - y0)

        val dMidX = midX - prevMidX
        val dMidY = midY - prevMidY

        if (twoFingerMode == TwoFingerMode.UNDECIDED) {
            val spanDelta = abs(span - twoFingerStartSpan)
            val midTravel = hypot(midX - twoFingerStartMidX, midY - twoFingerStartMidY)
            if (spanDelta > PINCH_START_SLOP_DP * density) {
                twoFingerMode = TwoFingerMode.PINCH_OR_PAN
            } else if (midTravel > TOUCH_SLOP_DP * density) {
                twoFingerMode = if (zoom > ZOOM_PAN_THRESHOLD) {
                    TwoFingerMode.PINCH_OR_PAN
                } else {
                    TwoFingerMode.SCROLL
                }
            }
        }

        when (twoFingerMode) {
            TwoFingerMode.PINCH_OR_PAN -> {
                if (!pinchZoomEngaged && (abs(span - twoFingerStartSpan) > PINCH_START_SLOP_DP * density || zoom <= ZOOM_PAN_THRESHOLD)) {
                    pinchZoomEngaged = true
                }
                val nextZoom = if (pinchZoomEngaged && prevSpan > 1f) {
                    (zoom * (span / prevSpan)).coerceIn(MIN_ZOOM, MAX_ZOOM)
                } else {
                    zoom
                }

                if (nextZoom <= ZOOM_SNAP_RESET_THRESHOLD) {
                    updateViewportTransform(1.0f, 0f, 0f)
                } else {
                    val (nextPanX, nextPanY) = computeAnchoredPinchPan(
                        stageW = stageWidth,
                        stageH = stageHeight,
                        currentZoom = zoom,
                        nextZoom = nextZoom,
                        currentPanX = panX,
                        currentPanY = panY,
                        anchorStageX = prevMidX,
                        anchorStageY = prevMidY,
                        deltaX = dMidX,
                        deltaY = dMidY,
                    )
                    updateViewportTransform(nextZoom, nextPanX, nextPanY)
                }
                twoFingerScrolled = false
            }

            TwoFingerMode.SCROLL -> {
                if (zoom > ZOOM_PAN_THRESHOLD) {
                    val (nextPanX, nextPanY) = clampPanOffset(
                        panX = panX + dMidX,
                        panY = panY + dMidY,
                        stageW = stageWidth,
                        stageH = stageHeight,
                        zoom = zoom,
                    )
                    updateViewportTransform(zoom, nextPanX, nextPanY)
                    twoFingerScrolled = false
                } else if (dMidX != 0f || dMidY != 0f) {
                    val rawDeltaX = -(dMidX / density) * TWO_FINGER_WHEEL_GAIN
                    val rawDeltaY = -(dMidY / density) * TWO_FINGER_WHEEL_GAIN
                    twoFingerScrolled = true
                    inertialScroller.feed(rawDeltaX, rawDeltaY, event.eventTime)
                    dispatchScaledWheel(rawDeltaX, rawDeltaY)
                }
            }

            TwoFingerMode.UNDECIDED -> Unit
        }

        prevMidX = midX
        prevMidY = midY
        prevSpan = span
    }

    private fun initThreeFingerTracking(event: MotionEvent) {
        val (cx, cy) = computeCentroid(event, 3)
        threeFingerDownTimeMs = event.eventTime
        threeFingerStartX = cx
        threeFingerStartY = cy
        threeFingerMoved = false
        twoFingerScrolled = false
    }

    private fun computeCentroid(event: MotionEvent, count: Int): Pair<Float, Float> {
        var sumX = 0f
        var sumY = 0f
        val n = minOf(count, event.pointerCount)
        for (i in 0 until n) {
            sumX += event.getX(i)
            sumY += event.getY(i)
        }
        return if (n > 0) (sumX / n) to (sumY / n) else 0f to 0f
    }

    private fun updateViewportTransform(nextZoom: Float, nextPanX: Float, nextPanY: Float) {
        if (nextZoom != zoom || nextPanX != panX || nextPanY != panY) {
            zoom = nextZoom
            panX = nextPanX
            panY = nextPanY
            listener.onViewportTransformChanged(zoom, panX, panY)
        }
    }

    private fun dispatchClick(button: PointerButton) {
        listener.onMouseButton(button, pressed = true, x = cursor.x, y = cursor.y)
        listener.onMouseButton(button, pressed = false, x = cursor.x, y = cursor.y)
    }

    private fun dispatchScaledWheel(rawDeltaX: Float, rawDeltaY: Float) {
        val safeSpeed = if (wheelSpeed.isFinite() && wheelSpeed > 0f) wheelSpeed else 1.0f
        val direction = if (naturalScroll) -1f else 1f
        val factor = safeSpeed * direction * WHEEL_NORMALIZE_SCALE
        val dx = rawDeltaX * factor
        val dy = rawDeltaY * factor
        if (dx != 0f || dy != 0f) {
            listener.onMouseWheel(dx, dy)
        }
    }

    private fun startInertialScrollIfEligible() {
        inertialRunning = false
        mainHandler.removeCallbacks(inertialTickRunnable)
        if (inertialScroller.release(inertialScroll)) {
            inertialRunning = true
            lastInertialTickMs = SystemClock.uptimeMillis()
            mainHandler.postDelayed(inertialTickRunnable, INERTIAL_FRAME_INTERVAL_MS)
        }
    }

    private fun stopInertialScroll() {
        inertialRunning = false
        mainHandler.removeCallbacks(inertialTickRunnable)
        inertialScroller.cancel()
    }

    private fun longPressTimeoutMs(): Long = LONG_PRESS_TRACKPAD_MS

    private fun scheduleLongPress() {
        mainHandler.removeCallbacks(longPressRunnable)
        mainHandler.postDelayed(longPressRunnable, longPressTimeoutMs())
    }

    private fun cancelLongPress() {
        mainHandler.removeCallbacks(longPressRunnable)
    }

    private fun releaseTapDragIfActive() {
        if (isTapDragging) {
            isTapDragging = false
            listener.onMouseButton(PointerButton.LEFT, pressed = false, x = cursor.x, y = cursor.y)
        }
    }

    private fun releaseLongPressLeftIfActive() {
        if (isLongPressLeftHeld) {
            isLongPressLeftHeld = false
            listener.onMouseButton(PointerButton.LEFT, pressed = false, x = cursor.x, y = cursor.y)
        }
    }

    private fun clearTapMemory() {
        lastTapAtMs = -1L
        lastTapX = 0f
        lastTapY = 0f
    }

    private fun resetTransientGestureState() {
        primaryPointerId = MotionEvent.INVALID_POINTER_ID
        maxPointerCount = 0
        movedBeyondSlop = false
        longPressTriggered = false
        isLongPressLeftHeld = false
        twoFingerMode = TwoFingerMode.UNDECIDED
        twoFingerScrolled = false
        pinchZoomEngaged = false
        threeFingerMoved = false
    }

    private fun emitHaptic(cue: HapticCue) {
        if (hapticFeedback) {
            listener.onHaptic(cue)
        }
    }

    companion object {
        const val MIN_ZOOM = 1.0f
        const val MAX_ZOOM = 4.0f
        const val ZOOM_PAN_THRESHOLD = 1.05f
        private const val ZOOM_SNAP_RESET_THRESHOLD = 1.01f

        private const val TOUCH_SLOP_DP = 8f
        private const val PINCH_START_SLOP_DP = 12f
        private const val THREE_FINGER_SLOP_DP = 16f
        private const val TAP_DRAG_WINDOW_MS = 280L
        private const val TAP_DRAG_MAX_DISTANCE_DP = 28f
        private const val LONG_PRESS_TRACKPAD_MS = 450L
        private const val THREE_FINGER_TAP_MAX_MS = 350L

        private const val TWO_FINGER_WHEEL_GAIN = 2.5f
        private const val WHEEL_NORMALIZE_SCALE = 1.2f
        private const val INERTIAL_FRAME_INTERVAL_MS = 16L
    }
}
