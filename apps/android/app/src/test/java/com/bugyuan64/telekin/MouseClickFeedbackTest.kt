package com.bugyuan64.telekin

import com.bugyuan64.telekin.input.MouseClickFeedback
import org.junit.Assert.assertEquals
import org.junit.Test

class MouseClickFeedbackTest {

    @Test
    fun fastTap_keepsPressedVisualForRemainderOfMinimumWindow() {
        val down = 10_000L
        assertEquals(
            MouseClickFeedback.MIN_VISIBLE_PRESS_MS - 40L,
            MouseClickFeedback.holdRemainingMs(down, down + 40L),
        )
    }

    @Test
    fun longHold_releasesVisualImmediately() {
        val down = 10_000L
        assertEquals(0L, MouseClickFeedback.holdRemainingMs(down, down + MouseClickFeedback.MIN_VISIBLE_PRESS_MS))
        assertEquals(0L, MouseClickFeedback.holdRemainingMs(down, down + MouseClickFeedback.MIN_VISIBLE_PRESS_MS + 80L))
    }

    @Test
    fun zeroOrBackwardsTimestamps_doNotHoldPressedVisual() {
        assertEquals(0L, MouseClickFeedback.holdRemainingMs(0L, 20_000L))
        assertEquals(0L, MouseClickFeedback.holdRemainingMs(10_000L, 9_900L))
    }
}
