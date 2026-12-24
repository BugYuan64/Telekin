package com.bugyuan64.telekin.input

import kotlin.math.hypot
import kotlin.math.pow

/**
 * Normalized remote desktop coordinate in `[0f, 1f]`.
 */
data class NormalizedPoint(
    val x: Float,
    val y: Float,
)

/**
 * Rendered video rectangle within the local stage in stage coordinates.
 */
data class VideoViewportRect(
    val left: Float,
    val top: Float,
    val width: Float,
    val height: Float,
)

/**
 * Single step result from [InertialScroller].
 */
data class InertialStep(
    val deltaX: Float,
    val deltaY: Float,
    val active: Boolean,
)

private const val ADAPTIVE_DT_MIN_MS = 4f
private const val ADAPTIVE_DT_MAX_MS = 80f
private const val ADAPTIVE_SLOW_SPEED = 0.18f
private const val ADAPTIVE_FAST_SPEED = 0.75f
private const val ADAPTIVE_MAX_SPEED_REF = 2.25f
private const val ADAPTIVE_MIN_GAIN = 0.65f
private const val ADAPTIVE_MAX_GAIN = 2.20f

private const val CURSOR_HEIGHT_RATIO = 0.036f
private const val CURSOR_MIN_HEIGHT_DP = 12f
private const val CURSOR_MAX_HEIGHT_DP = 18f
private const val CURSOR_ASPECT_WIDTH = 22f
private const val CURSOR_ASPECT_HEIGHT = 26f

private const val SCROLL_EMA_ALPHA = 0.45f
private const val SCROLL_DT_MIN_MS = 4f
private const val SCROLL_DT_MAX_MS = 80f
private const val SCROLL_DEFAULT_FRAME_MS = 16f
private const val SCROLL_STALE_FEED_MS = 120L

private fun finiteOrZero(value: Float): Float = if (value.isFinite()) value else 0f

private fun smoothstep(t: Float): Float {
    val u = t.coerceIn(0f, 1f)
    return u * u * (3f - 2f * u)
}

/**
 * Computes the centered, aspect-ratio-preserving (`fit` / letterboxed) video rectangle
 * inside a stage of size `[stageW] x [stageH]`.
 */
fun computeContainedVideoRect(
    stageW: Float,
    stageH: Float,
    videoW: Int,
    videoH: Int,
): VideoViewportRect {
    if (!stageW.isFinite() || !stageH.isFinite() || stageW <= 0f || stageH <= 0f || videoW <= 0 || videoH <= 0) {
        return VideoViewportRect(
            left = 0f,
            top = 0f,
            width = if (stageW.isFinite()) maxOf(1f, stageW) else 1f,
            height = if (stageH.isFinite()) maxOf(1f, stageH) else 1f,
        )
    }

    val widthRatio = stageW / videoW.toFloat()
    val heightRatio = stageH / videoH.toFloat()
    val scale = minOf(widthRatio, heightRatio)
    val width = videoW.toFloat() * scale
    val height = videoH.toFloat() * scale
    return VideoViewportRect(
        left = (stageW - width) / 2f,
        top = (stageH - height) / 2f,
        width = width,
        height = height,
    )
}

/**
 * Applies Telekin's smooth adaptive precision/acceleration pointer curve:
 * - Slow micro-movement (`< 0.18 dp/ms`): smoothly eases down to `0.65x` for pinpoint clicking.
 * - Normal speed (`0.18..0.75 dp/ms`): exact `1.0x` linear 1:1 tracking.
 * - Fast flick (`> 0.75 dp/ms`): smoothly ramps up to `2.2x` for fast cross-screen travel.
 */
fun computeAdaptivePointerDelta(
    dx: Float,
    dy: Float,
    dtMs: Float,
    enabled: Boolean,
): Pair<Float, Float> {
    val safeDx = finiteOrZero(dx)
    val safeDy = finiteOrZero(dy)
    if (!enabled || !dx.isFinite() || !dy.isFinite() || !dtMs.isFinite()) {
        return safeDx to safeDy
    }

    val safeDt = dtMs.coerceIn(ADAPTIVE_DT_MIN_MS, ADAPTIVE_DT_MAX_MS)
    val speed = hypot(safeDx, safeDy) / safeDt

    val gain = when {
        speed < ADAPTIVE_SLOW_SPEED -> {
            val t = smoothstep(speed / ADAPTIVE_SLOW_SPEED)
            ADAPTIVE_MIN_GAIN + (1f - ADAPTIVE_MIN_GAIN) * t
        }

        speed > ADAPTIVE_FAST_SPEED -> {
            val t = smoothstep((speed - ADAPTIVE_FAST_SPEED) / (ADAPTIVE_MAX_SPEED_REF - ADAPTIVE_FAST_SPEED))
            1f + (ADAPTIVE_MAX_GAIN - 1f) * t
        }

        else -> 1f
    }

    return (safeDx * gain) to (safeDy * gain)
}

/**
 * Advances normalized cursor coordinates for 1:1 relative touch-pad motion.
 *
 * At `sensitivity = 1.0f`, dragging `(dx, dy)` in the same unit as [videoBox] moves the
 * rendered cursor by the exact same on-screen distance, automatically accounting for [zoom].
 */
fun computeTrackpadCursorStep(
    current: NormalizedPoint,
    dx: Float,
    dy: Float,
    videoBox: VideoViewportRect,
    zoom: Float,
    sensitivity: Float = 1.0f,
): NormalizedPoint {
    val safeZoom = if (zoom.isFinite() && zoom > 0f) zoom else 1f
    val safeSens = if (sensitivity.isFinite() && sensitivity > 0f) sensitivity else 1f
    val boxW = if (videoBox.width.isFinite()) videoBox.width else 1f
    val boxH = if (videoBox.height.isFinite()) videoBox.height else 1f
    val spanX = maxOf(1f, boxW * safeZoom)
    val spanY = maxOf(1f, boxH * safeZoom)
    val normDx = if (dx.isFinite()) (dx * safeSens) / spanX else 0f
    val normDy = if (dy.isFinite()) (dy * safeSens) / spanY else 0f
    val curX = finiteOrZero(current.x)
    val curY = finiteOrZero(current.y)
    return NormalizedPoint(
        x = (curX + normDx).coerceIn(0f, 1f),
        y = (curY + normDy).coerceIn(0f, 1f),
    )
}

/**
 * Clamps local viewport pan translation to the extra slack created by zooming about stage center.
 */
fun clampPanOffset(
    panX: Float,
    panY: Float,
    stageW: Float,
    stageH: Float,
    zoom: Float,
): Pair<Float, Float> {
    if (!zoom.isFinite() || zoom <= 1f) return 0f to 0f
    val maxPanX = if (stageW.isFinite()) maxOf(0f, stageW) * (zoom - 1f) / 2f else 0f
    val maxPanY = if (stageH.isFinite()) maxOf(0f, stageH) * (zoom - 1f) / 2f else 0f
    val clampedX = if (panX.isFinite()) panX.coerceIn(-maxPanX, maxPanX) else 0f
    val clampedY = if (panY.isFinite()) panY.coerceIn(-maxPanY, maxPanY) else 0f
    return clampedX to clampedY
}

/**
 * Computes the clamped pan offset that keeps the pinch focus point anchored under the fingers
 * while transitioning from [currentZoom] to [nextZoom] and translating by `(deltaX, deltaY)`.
 */
fun computeAnchoredPinchPan(
    stageW: Float,
    stageH: Float,
    currentZoom: Float,
    nextZoom: Float,
    currentPanX: Float,
    currentPanY: Float,
    anchorStageX: Float,
    anchorStageY: Float,
    deltaX: Float,
    deltaY: Float,
): Pair<Float, Float> {
    if (!nextZoom.isFinite() || nextZoom <= 1f) return 0f to 0f
    val safeCurrentZoom = if (currentZoom.isFinite() && currentZoom > 0f) currentZoom else 1f
    val ratio = nextZoom / safeCurrentZoom
    val anchorX = finiteOrZero(anchorStageX) - finiteOrZero(stageW) / 2f
    val anchorY = finiteOrZero(anchorStageY) - finiteOrZero(stageH) / 2f
    val rawPanX = finiteOrZero(deltaX) + anchorX - (anchorX - finiteOrZero(currentPanX)) * ratio
    val rawPanY = finiteOrZero(deltaY) + anchorY - (anchorY - finiteOrZero(currentPanY)) * ratio
    return clampPanOffset(rawPanX, rawPanY, stageW, stageH, nextZoom)
}

/**
 * Computes compact, proportional virtual cursor dimensions `(widthDp, heightDp)` for mobile
 * screens so the cursor stays crisp and never oversized on phones.
 *
 * Formula: `height = clamp(videoHeightDp * 0.036, 12f, 18f)`, `width = height * 22 / 26`.
 */
fun computeMobileCursorDp(videoHeightDp: Float): Pair<Float, Float> {
    val heightDp = if (videoHeightDp.isFinite() && videoHeightDp > 0f) {
        (videoHeightDp * CURSOR_HEIGHT_RATIO).coerceIn(CURSOR_MIN_HEIGHT_DP, CURSOR_MAX_HEIGHT_DP)
    } else {
        CURSOR_MIN_HEIGHT_DP
    }
    val widthDp = heightDp * CURSOR_ASPECT_WIDTH / CURSOR_ASPECT_HEIGHT
    return widthDp to heightDp
}

/** 远端光标在屏幕上的绘制几何（dp），热点以光标位图左上角为原点。 */
data class CursorDisplayGeometry(
    val widthDp: Float,
    val heightDp: Float,
    val hotspotXDp: Float,
    val hotspotYDp: Float,
)

/** 无位图资产时的 Windows 标准光标尺寸（32×32 物理像素，热点在左上角）。 */
const val DEFAULT_HOST_CURSOR_PX = 32f

/**
 * 将主机光标（物理像素）等比换算为屏幕 dp：尺寸与热点都乘以"视频显示缩放比 × 视图缩放"，
 * 因此光标相对桌面内容的大小、以及点击落点，始终与电脑端一致（横竖屏、缩放后都不变）。
 */
fun computeCursorDisplayGeometry(
    videoWidthPx: Float,
    videoHeightPx: Float,
    hostFrameWidthPx: Int,
    hostFrameHeightPx: Int,
    cursorWidthPx: Float,
    cursorHeightPx: Float,
    hotspotXPx: Float,
    hotspotYPx: Float,
    density: Float,
    zoom: Float = 1f,
): CursorDisplayGeometry {
    val safeDensity = if (density.isFinite() && density > 0f) density else 1f
    val safeZoom = if (zoom.isFinite() && zoom > 0f) zoom else 1f
    val frameW = hostFrameWidthPx.coerceAtLeast(1).toFloat()
    val frameH = hostFrameHeightPx.coerceAtLeast(1).toFloat()
    val ratioW = if (videoWidthPx.isFinite() && videoWidthPx > 0f) videoWidthPx / frameW else 0f
    val ratioH = if (videoHeightPx.isFinite() && videoHeightPx > 0f) videoHeightPx / frameH else 0f
    val displayScale = when {
        ratioW > 0f && ratioH > 0f -> minOf(ratioW, ratioH)
        else -> maxOf(ratioW, ratioH)
    }
    val scale = if (displayScale > 0f) displayScale * safeZoom else safeZoom
    val safeCursorW = if (cursorWidthPx.isFinite() && cursorWidthPx > 0f) cursorWidthPx else DEFAULT_HOST_CURSOR_PX
    val safeCursorH = if (cursorHeightPx.isFinite() && cursorHeightPx > 0f) cursorHeightPx else DEFAULT_HOST_CURSOR_PX
    val safeHotX = if (hotspotXPx.isFinite()) hotspotXPx else 0f
    val safeHotY = if (hotspotYPx.isFinite()) hotspotYPx else 0f
    return CursorDisplayGeometry(
        widthDp = safeCursorW * scale / safeDensity,
        heightDp = safeCursorH * scale / safeDensity,
        hotspotXDp = safeHotX * scale / safeDensity,
        hotspotYDp = safeHotY * scale / safeDensity,
    )
}

/**
 * Checks whether a new 1-finger press falls within the time and distance window of the
 * previous tap to initiate double-tap-and-hold dragging.
 */
fun shouldStartTapDrag(
    lastTapAtMs: Long,
    lastTapX: Float,
    lastTapY: Float,
    nowMs: Long,
    x: Float,
    y: Float,
    windowMs: Long = 280L,
    maxDistancePx: Float,
): Boolean {
    if (lastTapAtMs < 0L || windowMs < 0L || maxDistancePx < 0f) return false
    if (!lastTapX.isFinite() || !lastTapY.isFinite() || !x.isFinite() || !y.isFinite()) return false
    val elapsed = nowMs - lastTapAtMs
    if (elapsed < 0L || elapsed > windowMs) return false
    return hypot(x - lastTapX, y - lastTapY) <= maxDistancePx
}

/**
 * Pure JVM-testable inertial momentum helper for 2-finger trackpad scrolling.
 *
 * Tracks scroll velocity with an exponential moving average (`alpha = 0.45`) during finger
 * contact and decays smoothly by `friction^(frameMs / 16)` after lift until speed drops
 * below [minSpeed].
 */
class InertialScroller(
    val friction: Float = 0.91f,
    val minSpeed: Float = 0.03f,
    val releaseMinSpeed: Float = 0.12f,
    val maxSpeed: Float = 6.0f,
) {
    var velocityX: Float = 0f
        private set

    var velocityY: Float = 0f
        private set

    var isActive: Boolean = false
        private set

    private var lastFeedAtMs: Long? = null

    fun feed(dx: Float, dy: Float, nowMs: Long) {
        if (isActive) {
            cancel()
        }
        var dtMs = SCROLL_DEFAULT_FRAME_MS
        val prevTs = lastFeedAtMs
        if (prevTs != null) {
            val elapsed = nowMs - prevTs
            if (elapsed > SCROLL_STALE_FEED_MS || elapsed < 0L) {
                velocityX = 0f
                velocityY = 0f
            } else {
                dtMs = elapsed.toFloat().coerceIn(SCROLL_DT_MIN_MS, SCROLL_DT_MAX_MS)
            }
        }
        val instVx = (finiteOrZero(dx) / dtMs).coerceIn(-maxSpeed, maxSpeed)
        val instVy = (finiteOrZero(dy) / dtMs).coerceIn(-maxSpeed, maxSpeed)
        velocityX = (velocityX * (1f - SCROLL_EMA_ALPHA) + instVx * SCROLL_EMA_ALPHA)
            .coerceIn(-maxSpeed, maxSpeed)
        velocityY = (velocityY * (1f - SCROLL_EMA_ALPHA) + instVy * SCROLL_EMA_ALPHA)
            .coerceIn(-maxSpeed, maxSpeed)
        lastFeedAtMs = nowMs
    }

    /**
     * Evaluates whether momentum gliding should start upon finger release.
     * Returns `true` if the caller should drive [step] frames until inactive.
     */
    fun release(enabled: Boolean): Boolean {
        if (!enabled) {
            cancel()
            return false
        }
        val speed = hypot(velocityX, velocityY)
        if (speed < releaseMinSpeed) {
            cancel()
            return false
        }
        isActive = true
        lastFeedAtMs = null
        return true
    }

    /**
     * Advances inertial scrolling by one frame of duration [frameMs].
     */
    fun step(frameMs: Float = SCROLL_DEFAULT_FRAME_MS): InertialStep {
        if (!isActive) {
            return InertialStep(deltaX = 0f, deltaY = 0f, active = false)
        }
        val safeFrameMs = if (frameMs.isFinite() && frameMs > 0f) frameMs else SCROLL_DEFAULT_FRAME_MS
        val safeFriction = if (friction.isFinite()) friction.coerceIn(0f, 1f) else 0.91f
        val safeMinSpeed = if (minSpeed.isFinite() && minSpeed >= 0f) minSpeed else 0.03f

        if (hypot(velocityX, velocityY) < safeMinSpeed) {
            cancel()
            return InertialStep(deltaX = 0f, deltaY = 0f, active = false)
        }

        val deltaX = velocityX * safeFrameMs
        val deltaY = velocityY * safeFrameMs
        val decay = safeFriction.toDouble().pow((safeFrameMs / SCROLL_DEFAULT_FRAME_MS).toDouble()).toFloat()
        velocityX *= decay
        velocityY *= decay

        val stillActive = hypot(velocityX, velocityY) >= safeMinSpeed
        if (!stillActive) {
            cancel()
        }
        return InertialStep(deltaX = deltaX, deltaY = deltaY, active = stillActive)
    }

    fun cancel() {
        velocityX = 0f
        velocityY = 0f
        isActive = false
        lastFeedAtMs = null
    }
}
