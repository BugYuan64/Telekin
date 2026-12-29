package com.bugyuan64.telekin.ui.session

import android.os.Build
import android.view.HapticFeedbackConstants
import android.view.View
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.waitForUpOrCancellation
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalView
import com.bugyuan64.telekin.core.CoreBridge
import com.bugyuan64.telekin.input.HapticCue
import com.bugyuan64.telekin.input.MouseController
import com.bugyuan64.telekin.input.NormalizedPoint
import com.bugyuan64.telekin.input.PointerButton
import com.bugyuan64.telekin.input.TouchActionListener
import com.bugyuan64.telekin.media.QualityTier
import kotlinx.coroutines.delay
import uniffi.telekin_core.FfiConsentState
import uniffi.telekin_core.FfiConsentStatus
import uniffi.telekin_core.FfiQualityTier
import uniffi.telekin_core.FfiSessionState

/** 会话失败或已结束（不可继续输入）的统一判定。 */
internal fun FfiSessionState.isFailedOrIdle(): Boolean =
    this == FfiSessionState.FAILED || this == FfiSessionState.CLOSED || this == FfiSessionState.IDLE

/** 当前是否处于等待本机确认状态。 */
internal fun isPendingConsent(state: FfiSessionState, consent: FfiConsentState?): Boolean =
    state == FfiSessionState.PENDING_CONSENT || consent?.status == FfiConsentStatus.PENDING

/** 画质档位中文标签：与 `QualityTier.label` 保持单一来源。 */
internal fun qualityTierLabel(tier: FfiQualityTier?): String = when (tier) {
    FfiQualityTier.SMOOTH -> QualityTier.SMOOTH.label
    FfiQualityTier.HD -> QualityTier.HD.label
    FfiQualityTier.QHD -> QualityTier.QHD.label
    FfiQualityTier.NATIVE -> QualityTier.NATIVE.label
    null -> QualityTier.HD.label
}

/** ICE 线路标签（HUD 徽标与竖屏状态卡共用同一映射）。 */
internal fun formatIcePathLabel(raw: String?, emptyText: String = ""): String =
    when (raw?.lowercase()) {
        "p2p" -> "P2P"
        "lan" -> "LAN"
        "ipv6" -> "IPv6"
        "relay", "turn" -> "TURN"
        null, "", "unknown" -> emptyText
        else -> raw.uppercase()
    }

/** 首帧加载遮罩的阶段提示文案。 */
internal fun frameLoadingDetail(errorMessage: String?, loadingSeconds: Int): String? = when {
    !errorMessage.isNullOrBlank() && loadingSeconds >= 3 -> errorMessage
    loadingSeconds >= 5 -> "已等待 ${loadingSeconds}s · 正在自动重试解码器"
    loadingSeconds >= 2 -> "正在接收首帧 · ${loadingSeconds}s"
    else -> null
}

/**
 * 首帧加载看门狗：在连接已建立但首帧尚未渲染时每 5 秒触发一次解码管线恢复。
 * 返回当前等待秒数用于界面倒计时提示。
 */
@Composable
internal fun FirstFrameWatchdogEffect(
    coreBridge: CoreBridge,
    active: Boolean,
): Int {
    var loadingSeconds by remember { mutableIntStateOf(0) }
    LaunchedEffect(active, coreBridge) {
        loadingSeconds = 0
        if (!active) return@LaunchedEffect
        while (!coreBridge.frameReady.value) {
            delay(1000)
            loadingSeconds += 1
            if (loadingSeconds >= 5 && loadingSeconds % 5 == 0) {
                coreBridge.recoverVideoPipeline()
            }
        }
    }
    return loadingSeconds
}

/** 构建竖屏触摸板与横屏全屏共用的手势回调（差异仅在缩放/平移状态同步）。 */
internal fun createTouchActionListener(
    view: View,
    lastLocalCursorMoveAtMs: androidx.compose.runtime.MutableLongState,
    onViewportTransform: (zoom: Float, panX: Float, panY: Float) -> Unit = { _, _, _ -> },
): TouchActionListener = object : TouchActionListener {
    override fun onCursorMoved(position: NormalizedPoint) {
        MouseController.setCursor(position.x, position.y)
        lastLocalCursorMoveAtMs.longValue = android.os.SystemClock.elapsedRealtime()
    }

    override fun onRemoteCursorMoved(position: NormalizedPoint) {
        MouseController.setCursor(position.x, position.y)
    }

    override fun onPointerMove(x: Float, y: Float) {
        MouseController.moveTo(x, y)
    }

    override fun onMouseButton(button: PointerButton, pressed: Boolean, x: Float, y: Float) {
        MouseController.button(button, pressed, x, y)
    }

    override fun onMouseWheel(deltaX: Float, deltaY: Float) {
        MouseController.wheel(deltaX, deltaY)
    }

    override fun onViewportTransformChanged(zoom: Float, panX: Float, panY: Float) {
        onViewportTransform(zoom, panX, panY)
    }

    override fun onHaptic(cue: HapticCue) {
        val constant = when (cue) {
            HapticCue.TAP -> HapticFeedbackConstants.CLOCK_TICK
            HapticCue.LONG_PRESS_LEFT_HOLD -> HapticFeedbackConstants.LONG_PRESS
            HapticCue.DRAG_START -> if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                HapticFeedbackConstants.GESTURE_START
            } else {
                HapticFeedbackConstants.VIRTUAL_KEY
            }
            HapticCue.MIDDLE_CLICK -> HapticFeedbackConstants.CONTEXT_CLICK
        }
        view.performHapticFeedback(constant)
    }
}

/**
 * 鼠标按住型按键共用交互修饰符：处理按下/抬起发送、震动与组件销毁/禁用时的补偿释放。
 * 竖屏触摸板底部按键与横屏右下角/悬浮鼠标键共用同一状态机。
 */
@Composable
internal fun rememberMouseHoldModifier(
    button: PointerButton,
    enabled: Boolean,
    onButton: (PointerButton, Boolean) -> Unit,
): Modifier {
    val view = LocalView.current
    val latestOnButton by rememberUpdatedState(onButton)
    var signalPressed by remember(button) { mutableStateOf(false) }
    DisposableEffect(button, enabled) {
        onDispose {
            if (signalPressed) {
                signalPressed = false
                latestOnButton(button, false)
            }
        }
    }
    return Modifier.pointerInput(button, enabled) {
        if (!enabled) return@pointerInput
        awaitEachGesture {
            awaitFirstDown(requireUnconsumed = false)
            if (!signalPressed) {
                signalPressed = true
                latestOnButton(button, true)
                runCatching { view.performHapticFeedback(HapticFeedbackConstants.VIRTUAL_KEY) }
            }
            try {
                waitForUpOrCancellation()
            } finally {
                if (signalPressed) {
                    signalPressed = false
                    latestOnButton(button, false)
                    runCatching { view.performHapticFeedback(HapticFeedbackConstants.CLOCK_TICK) }
                }
            }
        }
    }
}
