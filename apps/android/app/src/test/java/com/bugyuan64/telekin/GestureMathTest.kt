package com.bugyuan64.telekin

import com.bugyuan64.telekin.input.InertialScroller
import com.bugyuan64.telekin.input.NormalizedPoint
import com.bugyuan64.telekin.input.VideoViewportRect
import com.bugyuan64.telekin.input.clampPanOffset
import com.bugyuan64.telekin.input.computeAdaptivePointerDelta
import com.bugyuan64.telekin.input.computeAnchoredPinchPan
import com.bugyuan64.telekin.input.computeContainedVideoRect
import com.bugyuan64.telekin.input.computeMobileCursorDp
import com.bugyuan64.telekin.input.computeTrackpadCursorStep
import com.bugyuan64.telekin.input.shouldStartTapDrag
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class GestureMathTest {

    @Test
    fun computeContainedVideoRect_pillarboxesUltrawideStage() {
        val rect = computeContainedVideoRect(
            stageW = 2400f,
            stageH = 1080f,
            videoW = 1920,
            videoH = 1080,
        )
        assertEquals(240f, rect.left, 0.01f)
        assertEquals(0f, rect.top, 0.01f)
        assertEquals(1920f, rect.width, 0.01f)
        assertEquals(1080f, rect.height, 0.01f)
    }

    @Test
    fun computeContainedVideoRect_letterboxesPortraitStage() {
        val rect = computeContainedVideoRect(
            stageW = 1080f,
            stageH = 2400f,
            videoW = 1920,
            videoH = 1080,
        )
        assertEquals(0f, rect.left, 0.01f)
        assertEquals(896.25f, rect.top, 0.01f)
        assertEquals(1080f, rect.width, 0.01f)
        assertEquals(607.5f, rect.height, 0.01f)
    }

    @Test
    fun computeContainedVideoRect_handlesInvalidDimensionsSafely() {
        val rect = computeContainedVideoRect(
            stageW = 800f,
            stageH = 400f,
            videoW = 0,
            videoH = 0,
        )
        assertEquals(0f, rect.left, 0.01f)
        assertEquals(0f, rect.top, 0.01f)
        assertEquals(800f, rect.width, 0.01f)
        assertEquals(400f, rect.height, 0.01f)
    }

    @Test
    fun computeTrackpadCursorStep_tracks1To1At1xAndHalvesDeltaAt2xZoom() {
        val box = VideoViewportRect(left = 0f, top = 0f, width = 1000f, height = 500f)
        val start = NormalizedPoint(0.5f, 0.5f)

        val step1x = computeTrackpadCursorStep(
            current = start,
            dx = 250f,
            dy = -100f,
            videoBox = box,
            zoom = 1.0f,
            sensitivity = 1.0f,
        )
        assertEquals(0.75f, step1x.x, 0.0001f)
        assertEquals(0.30f, step1x.y, 0.0001f)

        val step2x = computeTrackpadCursorStep(
            current = start,
            dx = 250f,
            dy = -100f,
            videoBox = box,
            zoom = 2.0f,
            sensitivity = 1.0f,
        )
        assertEquals(0.625f, step2x.x, 0.0001f)
        assertEquals(0.40f, step2x.y, 0.0001f)
    }

    @Test
    fun computeTrackpadCursorStep_clampsToNormalizedBounds() {
        val box = VideoViewportRect(left = 0f, top = 0f, width = 1000f, height = 500f)
        val high = computeTrackpadCursorStep(
            current = NormalizedPoint(0.9f, 0.9f),
            dx = 500f,
            dy = 500f,
            videoBox = box,
            zoom = 1.0f,
            sensitivity = 1.5f,
        )
        assertEquals(1.0f, high.x, 0.0001f)
        assertEquals(1.0f, high.y, 0.0001f)

        val low = computeTrackpadCursorStep(
            current = NormalizedPoint(0.1f, 0.1f),
            dx = -500f,
            dy = -500f,
            videoBox = box,
            zoom = 1.0f,
            sensitivity = 1.0f,
        )
        assertEquals(0.0f, low.x, 0.0001f)
        assertEquals(0.0f, low.y, 0.0001f)
    }

    @Test
    fun computeAdaptivePointerDelta_appliesPrecisionLinearAndFlickCurve() {
        // Disabled -> exact passthrough
        val raw = computeAdaptivePointerDelta(dx = 60f, dy = 0f, dtMs = 16f, enabled = false)
        assertEquals(60f, raw.first, 0.0001f)
        assertEquals(0f, raw.second, 0.0001f)

        // Slow micro-movement (speed = 0.02 dp/ms << 0.18) -> precision ~0.65x
        val slow = computeAdaptivePointerDelta(dx = 1f, dy = 0f, dtMs = 50f, enabled = true)
        assertTrue("Expected slow gain >= 0.65x, got ${slow.first}", slow.first >= 0.65f)
        assertTrue("Expected slow gain < 0.72x, got ${slow.first}", slow.first < 0.72f)

        // Normal speed (speed = 0.50 dp/ms in [0.18, 0.75]) -> exact 1.0x
        val normal = computeAdaptivePointerDelta(dx = 8f, dy = 0f, dtMs = 16f, enabled = true)
        assertEquals(8f, normal.first, 0.0001f)
        assertEquals(0f, normal.second, 0.0001f)

        // Fast flick (speed = 3.75 dp/ms > 2.25) -> max 2.2x gain
        val fast = computeAdaptivePointerDelta(dx = 60f, dy = 0f, dtMs = 16f, enabled = true)
        assertEquals(60f * 2.2f, fast.first, 0.01f)
        assertEquals(0f, fast.second, 0.0001f)
    }

    @Test
    fun computeMobileCursorDp_scalesCompactlyForPhoneAndClampsForTablet() {
        // 360dp phone landscape video height -> ~12.96dp height (compact ~13dp)
        val (phoneW, phoneH) = computeMobileCursorDp(360f)
        assertEquals(12.96f, phoneH, 0.01f)
        assertEquals(12.96f * 22f / 26f, phoneW, 0.01f)

        // 768dp tablet -> clamped to 18dp max height
        val (tabletW, tabletH) = computeMobileCursorDp(768f)
        assertEquals(18f, tabletH, 0.001f)
        assertEquals(18f * 22f / 26f, tabletW, 0.01f)

        // Tiny/invalid height -> clamped to 12dp floor
        val (minW, minH) = computeMobileCursorDp(200f)
        assertEquals(12f, minH, 0.001f)
        assertEquals(12f * 22f / 26f, minW, 0.01f)
    }

    @Test
    fun clampPanOffset_zerosAt1xAndClampsProportionallyWhenZoomed() {
        val at1x = clampPanOffset(panX = 120f, panY = -80f, stageW = 1000f, stageH = 600f, zoom = 1.0f)
        assertEquals(0f, at1x.first, 0.001f)
        assertEquals(0f, at1x.second, 0.001f)

        // At zoom 2.0, maxPanX = 500, maxPanY = 300
        val at2x = clampPanOffset(panX = 900f, panY = -500f, stageW = 1000f, stageH = 600f, zoom = 2.0f)
        assertEquals(500f, at2x.first, 0.001f)
        assertEquals(-300f, at2x.second, 0.001f)

        val inside = clampPanOffset(panX = 120f, panY = -90f, stageW = 1000f, stageH = 600f, zoom = 2.0f)
        assertEquals(120f, inside.first, 0.001f)
        assertEquals(-90f, inside.second, 0.001f)
    }

    @Test
    fun computeAnchoredPinchPan_preservesCenterAnchor() {
        val (panX, panY) = computeAnchoredPinchPan(
            stageW = 1000f,
            stageH = 500f,
            currentZoom = 1.0f,
            nextZoom = 2.0f,
            currentPanX = 0f,
            currentPanY = 0f,
            anchorStageX = 500f,
            anchorStageY = 250f,
            deltaX = 0f,
            deltaY = 0f,
        )
        assertEquals(0f, panX, 0.001f)
        assertEquals(0f, panY, 0.001f)
    }

    @Test
    fun shouldStartTapDrag_checksTimeAndDistanceWindow() {
        assertTrue(
            shouldStartTapDrag(
                lastTapAtMs = 1_000L,
                lastTapX = 100f,
                lastTapY = 100f,
                nowMs = 1_200L,
                x = 110f,
                y = 110f,
                windowMs = 280L,
                maxDistancePx = 28f,
            ),
        )
        assertFalse(
            shouldStartTapDrag(
                lastTapAtMs = 1_000L,
                lastTapX = 100f,
                lastTapY = 100f,
                nowMs = 1_350L,
                x = 100f,
                y = 100f,
                windowMs = 280L,
                maxDistancePx = 28f,
            ),
        )
        assertFalse(
            shouldStartTapDrag(
                lastTapAtMs = 1_000L,
                lastTapX = 100f,
                lastTapY = 100f,
                nowMs = 1_100L,
                x = 140f,
                y = 100f,
                windowMs = 280L,
                maxDistancePx = 28f,
            ),
        )
    }

    @Test
    fun inertialScroller_glidesAndDecaysToStop() {
        val scroller = InertialScroller()
        scroller.feed(dx = 0f, dy = 24f, nowMs = 100L)
        scroller.feed(dx = 0f, dy = 24f, nowMs = 116L)
        assertTrue(scroller.release(enabled = true))
        assertTrue(scroller.isActive)

        var steps = 0
        var totalDy = 0f
        while (scroller.isActive && steps < 200) {
            val step = scroller.step(16f)
            totalDy += step.deltaY
            steps++
        }
        assertFalse(scroller.isActive)
        assertTrue("Expected positive inertial travel, got $totalDy", totalDy > 20f)
        assertTrue("Expected finite decay steps, got $steps", steps in 2..150)
    }
}
