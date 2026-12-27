package com.bugyuan64.telekin.input

/**
 * 鼠标按键点击的界面反馈时长计算。
 *
 * 真实点击常在几十毫秒内完成，按下与抬起可能落在同一帧，界面上的「按下变图标」
 * 完全看不见。这里给出按下外观的最短保持时间，保证「按下变图标 -> 抬起后变回」
 * 的反馈稳定可见，接近真实鼠标滚轮点击的手感。
 */
object MouseClickFeedback {
    /** 按下外观的最短可见时长（毫秒）。 */
    const val MIN_VISIBLE_PRESS_MS: Long = 220L

    /**
     * 抬起后仍需保持按下外观的剩余毫秒数；长按已超过最短可见时长时返回 0。
     *
     * [downAtMs] 为 0 或时间戳回退（[upAtMs] 早于 [downAtMs]）时按 0 处理。
     */
    fun holdRemainingMs(downAtMs: Long, upAtMs: Long): Long {
        if (downAtMs <= 0L || upAtMs <= 0L || upAtMs < downAtMs) return 0L
        val heldMs = upAtMs - downAtMs
        return (MIN_VISIBLE_PRESS_MS - heldMs).coerceAtLeast(0L)
    }
}
