package com.bugyuan64.telekin.input

import com.bugyuan64.telekin.core.CoreBridge
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import uniffi.telekin_core.FfiMouseButton

/**
 * 单例鼠标交互控制器：统一封装虚拟光标位置、指针移动、左右/中键按下抬起、单击与滚轮。
 *
 * 竖屏主页面触摸板和横屏全屏远控手势/悬浮键都通过本对象发送操作，
 * 保证两种方向下触控板语义（拖动移指针、轻点左键、长按左键按住拖拽、右键/中键）完全一致。
 */
object MouseController {
    private val lock = Any()
    private var tokenCounter: Long = 0L
    private var activeToken: Long? = null
    private var bridge: CoreBridge? = null
    private val heldButtons = LinkedHashSet<PointerButton>()
    private val visualHeld = LinkedHashSet<PointerButton>()
    private val visualHoldJobs = HashMap<PointerButton, Job>()
    private val pressStartedAtMs = HashMap<PointerButton, Long>()
    private val visualScope = CoroutineScope(SupervisorJob() + Dispatchers.Default)

    private val _cursor = MutableStateFlow(NormalizedPoint(0.5f, 0.5f))
    val cursor: StateFlow<NormalizedPoint> = _cursor.asStateFlow()

    private val _buttons = MutableStateFlow<Set<PointerButton>>(emptySet())
    /** 当前真实处于按下状态的鼠标按键（按下已发送、抬起也已发送）。 */
    val buttons: StateFlow<Set<PointerButton>> = _buttons.asStateFlow()

    private val _visualButtons = MutableStateFlow<Set<PointerButton>>(emptySet())
    /**
     * 界面「按下外观」使用的按键集合：真实按下期间与 [buttons] 一致，抬起后至少再保持
     * [MouseClickFeedback.MIN_VISIBLE_PRESS_MS]，让中键/右键的图标切换看得见并稳定变回，
     * 接近真实鼠标滚轮点击的反馈。
     */
    val visualButtons: StateFlow<Set<PointerButton>> = _visualButtons.asStateFlow()

    val currentCursor: NormalizedPoint
        get() = _cursor.value

    /**
     * 绑定当前会话的 [CoreBridge] 并返回令牌；多个页面切换时旧页面 [detach] 不会误清空新绑定。
     */
    fun attach(coreBridge: CoreBridge): Long = synchronized(lock) {
        tokenCounter += 1L
        activeToken = tokenCounter
        bridge = coreBridge
        heldButtons.clear()
        _buttons.value = emptySet()
        clearVisualState()
        tokenCounter
    }

    fun detach(token: Long) {
        synchronized(lock) {
            if (activeToken != token) return
            activeToken = null
            bridge = null
            heldButtons.clear()
            _buttons.value = emptySet()
            clearVisualState()
        }
    }

    fun setCursor(x: Float, y: Float): NormalizedPoint {
        val next = NormalizedPoint(x.coerceIn(0f, 1f), y.coerceIn(0f, 1f))
        _cursor.value = next
        return next
    }

    fun syncCursorFromRemote(x: Float, y: Float) {
        if (!x.isFinite() || !y.isFinite()) return
        setCursor(x, y)
    }

    /** 发送绝对归一化指针位置（同时更新本地光标显示）。 */
    fun moveTo(x: Float, y: Float) {
        if (!x.isFinite() || !y.isFinite()) return
        val next = setCursor(x, y)
        bridge?.sendPointerMove(next.x.toDouble(), next.y.toDouble())
    }

    /** 按相对归一化位移移动指针。 */
    fun moveBy(dx: Float, dy: Float) {
        if (!dx.isFinite() || !dy.isFinite()) return
        val cur = currentCursor
        moveTo(cur.x + dx, cur.y + dy)
    }

    fun button(
        button: PointerButton,
        pressed: Boolean,
        x: Float = currentCursor.x,
        y: Float = currentCursor.y,
    ) {
        val nowMs = System.nanoTime() / 1_000_000L
        val (snapshot, visualSnapshot) = synchronized(lock) {
            // 同一按键的旧保持任务先取消，避免连续点击时被上一次计时提前变回。
            visualHoldJobs.remove(button)?.cancel()
            if (pressed) {
                heldButtons.add(button)
                visualHeld.add(button)
                pressStartedAtMs[button] = nowMs
            } else {
                heldButtons.remove(button)
                val downAtMs = pressStartedAtMs.remove(button) ?: 0L
                val remainingMs = MouseClickFeedback.holdRemainingMs(downAtMs, nowMs)
                if (remainingMs <= 0L) {
                    visualHeld.remove(button)
                } else {
                    visualHoldJobs[button] = visualScope.launch {
                        delay(remainingMs)
                        synchronized(lock) {
                            visualHoldJobs.remove(button)
                            if (visualHeld.remove(button)) {
                                _visualButtons.value = visualHeld.toSet()
                            }
                        }
                    }
                }
            }
            heldButtons.toSet() to (heldButtons.toSet() + visualHeld)
        }
        _buttons.value = snapshot
        _visualButtons.value = visualSnapshot
        bridge?.sendMouseButton(
            button = button.toFfi(),
            pressed = pressed,
            x = x.coerceIn(0f, 1f).toDouble(),
            y = y.coerceIn(0f, 1f).toDouble(),
        )
    }

    fun click(
        button: PointerButton,
        x: Float = currentCursor.x,
        y: Float = currentCursor.y,
    ) {
        button(button, pressed = true, x = x, y = y)
        button(button, pressed = false, x = x, y = y)
    }

    fun leftClick() = click(PointerButton.LEFT)
    fun rightClick() = click(PointerButton.RIGHT)
    fun middleClick() = click(PointerButton.MIDDLE)

    fun wheel(deltaX: Float, deltaY: Float) {
        if (!deltaX.isFinite() || !deltaY.isFinite()) return
        if (deltaX == 0f && deltaY == 0f) return
        bridge?.sendMouseWheel(deltaX.toDouble(), deltaY.toDouble())
    }

    /** 释放所有仍处于按下状态的鼠标键，避免切换页面/断开时远端卡键。 */
    fun releaseAll() {
        val toRelease = synchronized(lock) {
            clearVisualState()
            heldButtons.toList().also { heldButtons.clear() }
        }
        _buttons.value = emptySet()
        if (toRelease.isEmpty()) return
        val cur = currentCursor
        val target = bridge ?: return
        toRelease.forEach { btn ->
            target.sendMouseButton(
                button = btn.toFfi(),
                pressed = false,
                x = cur.x.toDouble(),
                y = cur.y.toDouble(),
            )
        }
    }

    fun reset() {
        releaseAll()
        _cursor.value = NormalizedPoint(0.5f, 0.5f)
    }

    /** 取消所有按下外观保持任务并清空视觉集合（调用方需持有 [lock]）。 */
    private fun clearVisualState() {
        visualHoldJobs.values.forEach { it.cancel() }
        visualHoldJobs.clear()
        pressStartedAtMs.clear()
        visualHeld.clear()
        _visualButtons.value = emptySet()
    }

    private fun PointerButton.toFfi(): FfiMouseButton = when (this) {
        PointerButton.LEFT -> FfiMouseButton.LEFT
        PointerButton.RIGHT -> FfiMouseButton.RIGHT
        PointerButton.MIDDLE -> FfiMouseButton.MIDDLE
    }
}
