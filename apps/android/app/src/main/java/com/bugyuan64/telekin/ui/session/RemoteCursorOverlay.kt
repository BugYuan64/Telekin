package com.bugyuan64.telekin.ui.session

import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.MutableLongState
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.unit.Density
import com.bugyuan64.telekin.core.CoreBridge
import com.bugyuan64.telekin.core.RemoteCursorAsset
import com.bugyuan64.telekin.input.DEFAULT_HOST_CURSOR_PX
import com.bugyuan64.telekin.input.NormalizedPoint
import com.bugyuan64.telekin.input.PointerButton
import com.bugyuan64.telekin.input.TouchController
import com.bugyuan64.telekin.input.VideoViewportRect
import com.bugyuan64.telekin.input.computeCursorDisplayGeometry
import uniffi.telekin_core.FfiCursorShape

internal const val REMOTE_CURSOR_SYNC_IDLE_MS = 450L

/**
 * 订阅主机光标下行事件：仅在用户最近没有本地触摸操作时把指针同步到主机位置，
 * 避免远端光标回写打断本地拖拽。竖屏主页面与横屏全屏页共用同一套逻辑。
 */
@Composable
internal fun RemoteCursorSyncEffect(
    coreBridge: CoreBridge,
    touchController: TouchController,
    lastLocalCursorMoveAtMs: MutableLongState,
) {
    DisposableEffect(coreBridge, touchController) {
        val mainHandler = Handler(Looper.getMainLooper())
        var active = true
        val token = coreBridge.addRemoteCursorListener { remote ->
            mainHandler.post {
                if (!active) return@post
                val now = SystemClock.elapsedRealtime()
                if (now - lastLocalCursorMoveAtMs.longValue > REMOTE_CURSOR_SYNC_IDLE_MS) {
                    touchController.syncCursorFromRemote(remote.x.toFloat(), remote.y.toFloat())
                }
            }
        }
        onDispose {
            active = false
            coreBridge.removeRemoteCursorListener(token)
        }
    }
}

/**
 * 在视频区域内绘制与 Windows 主机一致的真实光标（位图/形状/热点/按键反馈）。
 * 竖屏预览与横屏全屏共用同一几何换算，确保两种方向下光标位置与桌面画面一致。
 */
@Composable
internal fun RemoteCursorOverlay(
    cursorPosition: NormalizedPoint,
    videoBox: VideoViewportRect,
    stageWidthPx: Float,
    stageHeightPx: Float,
    videoSize: Pair<Int, Int>,
    cursorShape: FfiCursorShape,
    cursorAsset: RemoteCursorAsset?,
    cursorHidden: Boolean,
    pressedButtons: Set<PointerButton>,
    density: Density,
    zoom: Float = 1f,
    panX: Float = 0f,
    panY: Float = 0f,
    modifier: Modifier = Modifier,
) {
    // 光标位图只在形状匹配时生效；形状切换后主机尚未下发新位图时退回内置光标。
    val activeCursorAsset = cursorAsset?.takeIf { it.shape == cursorShape }
    val cursorGeometry = remember(videoBox, videoSize, activeCursorAsset, density.density, zoom) {
        computeCursorDisplayGeometry(
            videoWidthPx = videoBox.width,
            videoHeightPx = videoBox.height,
            hostFrameWidthPx = videoSize.first,
            hostFrameHeightPx = videoSize.second,
            cursorWidthPx = activeCursorAsset?.widthPx?.toFloat() ?: DEFAULT_HOST_CURSOR_PX,
            cursorHeightPx = activeCursorAsset?.heightPx?.toFloat() ?: DEFAULT_HOST_CURSOR_PX,
            hotspotXPx = activeCursorAsset?.hotspotXPx?.toFloat() ?: 0f,
            hotspotYPx = activeCursorAsset?.hotspotYPx?.toFloat() ?: 0f,
            density = density.density,
            zoom = zoom,
        )
    }
    VirtualCursorIndicator(
        shape = cursorShape,
        pressedButtons = pressedButtons,
        geometry = cursorGeometry,
        asset = activeCursorAsset,
        modifier = modifier.graphicsLayer {
            alpha = if (cursorHidden) 0f else 1f
            val rawX = videoBox.left + cursorPosition.x * videoBox.width
            val rawY = videoBox.top + cursorPosition.y * videoBox.height
            // 热点对齐：把位图左上角回退到热点偏移，保证点击落点与视觉一致。
            val hotspotXPx = cursorGeometry.hotspotXDp * density.density
            val hotspotYPx = cursorGeometry.hotspotYDp * density.density
            translationX = (rawX - stageWidthPx * 0.5f) * zoom + stageWidthPx * 0.5f + panX - hotspotXPx
            translationY = (rawY - stageHeightPx * 0.5f) * zoom + stageHeightPx * 0.5f + panY - hotspotYPx
        },
    )
}
