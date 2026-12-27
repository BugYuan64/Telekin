package com.bugyuan64.telekin.ui.session

import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.view.HapticFeedbackConstants
import androidx.activity.compose.BackHandler
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutVertically
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import kotlinx.coroutines.delay
import androidx.compose.ui.Alignment
import androidx.compose.ui.ExperimentalComposeUiApi
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.Fill
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.rotate
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInteropFilter
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import kotlin.math.roundToInt
import com.bugyuan64.telekin.core.CoreBridge
import com.bugyuan64.telekin.input.HapticCue
import com.bugyuan64.telekin.input.MouseController
import com.bugyuan64.telekin.input.NormalizedPoint
import com.bugyuan64.telekin.input.PointerButton
import com.bugyuan64.telekin.input.TouchActionListener
import com.bugyuan64.telekin.input.TouchController
import com.bugyuan64.telekin.input.DEFAULT_HOST_CURSOR_PX
import com.bugyuan64.telekin.input.computeContainedVideoRect
import com.bugyuan64.telekin.input.computeCursorDisplayGeometry
import com.bugyuan64.telekin.ui.overlay.FloatingMouseOverlay
import com.bugyuan64.telekin.ui.overlay.PcKeyboardOverlay
import com.bugyuan64.telekin.ui.overlay.TrackpadMouseButtons
import com.bugyuan64.telekin.ui.theme.InkButton
import com.bugyuan64.telekin.ui.theme.InkButtonStyle
import com.bugyuan64.telekin.ui.theme.InkIcon
import com.bugyuan64.telekin.ui.theme.InkIconButton
import com.bugyuan64.telekin.ui.theme.LucideIcons
import com.bugyuan64.telekin.ui.theme.TelekinTheme
import com.bugyuan64.telekin.ui.theme.inkSurface
import uniffi.telekin_core.FfiAgentTaskReport
import uniffi.telekin_core.FfiConsentState
import uniffi.telekin_core.FfiConsentStatus
import uniffi.telekin_core.FfiControlOwnershipState
import uniffi.telekin_core.FfiCursorShape
import uniffi.telekin_core.FfiSessionState
import java.util.Locale

private val CURSOR_FILL_COLOR = Color(0xFFFCFBF9)
private val CURSOR_STROKE_COLOR = Color(0xFF0A0A0A)

/**
 * 手机全屏横屏观看页：完整远控手势、键盘、鼠标悬浮键、HUD、控制中心与状态覆盖层。
 * 手绘墨线极简风：视频舞台保持黑底，悬浮层使用纸面/墨线/唯一亮蓝强调。
 */
@OptIn(ExperimentalComposeUiApi::class)
@Composable
fun SessionScreen(
    coreBridge: CoreBridge,
    onExitFullscreen: () -> Unit,
    onSuppressHardwareKeyboardChanged: (Boolean) -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = TelekinTheme.tokens
    val density = LocalDensity.current
    val view = LocalView.current

    val sessionState by coreBridge.sessionState.collectAsState()
    val binding by coreBridge.activeBinding.collectAsState()
    val hostInfo by coreBridge.hostInfo.collectAsState()
    val sessionDetail by coreBridge.sessionDetail.collectAsState()
    val errorMessage by coreBridge.errorMessage.collectAsState()
    val stats by coreBridge.stats.collectAsState()
    val renderedFps by coreBridge.renderedFps.collectAsState()
    val videoSize by coreBridge.videoSize.collectAsState()
    val prefs by coreBridge.prefsStore.state.collectAsState()
    val streamOpts by coreBridge.currentStreamOptions.collectAsState()
    val consentState by coreBridge.consentState.collectAsState()
    val featureState by coreBridge.featureState.collectAsState()
    val ownershipState by coreBridge.ownershipState.collectAsState()
    val agentTask by coreBridge.agentTask.collectAsState()
    val frameReady by coreBridge.frameReady.collectAsState()
    var loadingSeconds by remember { mutableStateOf(0) }
    val cursorShape by coreBridge.cursorShape.collectAsState()
    val cursorAsset by coreBridge.cursorAsset.collectAsState()
    val pressedButtons by MouseController.visualButtons.collectAsState()

    val hostName = binding?.hostName ?: hostInfo?.displayName ?: "远程电脑"
    val inputEnabled = sessionState == FfiSessionState.CONNECTED && frameReady

    var stageSize by remember { mutableStateOf(IntSize.Zero) }
    var hudHidden by rememberSaveable { mutableStateOf(false) }
    var hudMoved by rememberSaveable { mutableStateOf(false) }
    var hudXState by rememberSaveable { mutableFloatStateOf(0f) }
    var hudYState by rememberSaveable { mutableFloatStateOf(0f) }
    var hudSize by remember { mutableStateOf(IntSize.Zero) }
    var drawerOpen by rememberSaveable { mutableStateOf(false) }
    var drawerInitialTab by remember { mutableStateOf(DrawerTab.OPS) }
    var keyboardOpen by rememberSaveable { mutableStateOf(false) }
    var floatingMouseVisible by rememberSaveable { mutableStateOf(false) }
    var showDisconnectDialog by remember { mutableStateOf(false) }

    val cursorPosition by MouseController.cursor.collectAsState()
    val cursorHiddenState = remember { mutableStateOf(coreBridge.cursorHidden.value) }
    val zoomState = remember { mutableFloatStateOf(1f) }
    val panXState = remember { mutableFloatStateOf(0f) }
    val panYState = remember { mutableFloatStateOf(0f) }
    val lastLocalCursorMoveAtMs = remember { mutableLongStateOf(0L) }
    val isZoomed by remember { derivedStateOf { zoomState.floatValue > TouchController.ZOOM_PAN_THRESHOLD } }

    val touchController = remember(coreBridge, view) {
        TouchController(
            listener = object : TouchActionListener {
                override fun onCursorMoved(position: NormalizedPoint) {
                    MouseController.setCursor(position.x, position.y)
                    lastLocalCursorMoveAtMs.longValue = SystemClock.elapsedRealtime()
                }

                override fun onPointerMove(x: Float, y: Float) {
                    MouseController.moveTo(x, y)
                }

                override fun onMouseButton(
                    button: PointerButton,
                    pressed: Boolean,
                    x: Float,
                    y: Float,
                ) {
                    MouseController.button(button, pressed, x, y)
                }

                override fun onMouseWheel(deltaX: Float, deltaY: Float) {
                    MouseController.wheel(deltaX, deltaY)
                }

                override fun onViewportTransformChanged(zoom: Float, panX: Float, panY: Float) {
                    zoomState.floatValue = zoom
                    panXState.floatValue = panX
                    panYState.floatValue = panY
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
            },
            density = density.density,
        )
    }

    LaunchedEffect(prefs, density.density) {
        touchController.density = density.density
        touchController.touchMode = prefs.touchMode
        touchController.sensitivity = prefs.pointerSensitivity
        touchController.wheelSpeed = prefs.wheelSpeed
        touchController.naturalScroll = prefs.naturalScroll
        touchController.adaptivePointerCurve = prefs.adaptivePointerCurve
        touchController.inertialScroll = prefs.inertialScroll
        touchController.hapticFeedback = prefs.hapticFeedback
    }

    val videoBox = remember(stageSize, videoSize) {
        computeContainedVideoRect(
            stageW = stageSize.width.toFloat(),
            stageH = stageSize.height.toFloat(),
            videoW = videoSize.first,
            videoH = videoSize.second,
        )
    }

    LaunchedEffect(stageSize, videoSize) {
        if (stageSize.width > 0 && stageSize.height > 0) {
            touchController.updateViewportGeometry(
                stageWidth = stageSize.width.toFloat(),
                stageHeight = stageSize.height.toFloat(),
                videoWidth = videoSize.first,
                videoHeight = videoSize.second,
            )
        }
    }

    DisposableEffect(coreBridge, touchController) {
        val mouseToken = MouseController.attach(coreBridge)
        val mainHandler = Handler(Looper.getMainLooper())
        coreBridge.onRemoteCursorCallback = { remote ->
            mainHandler.post {
                val hidden = !remote.visible || remote.shape == FfiCursorShape.HIDDEN
                if (cursorHiddenState.value != hidden) {
                    cursorHiddenState.value = hidden
                }
                val now = SystemClock.elapsedRealtime()
                if (now - lastLocalCursorMoveAtMs.longValue > REMOTE_CURSOR_SYNC_IDLE_MS) {
                    touchController.syncCursorFromRemote(remote.x.toFloat(), remote.y.toFloat())
                }
            }
        }
        onDispose {
            MouseController.releaseAll()
            MouseController.detach(mouseToken)
            coreBridge.onRemoteCursorCallback = null
            touchController.reset()
            onSuppressHardwareKeyboardChanged(false)
        }
    }

    LaunchedEffect(drawerOpen, keyboardOpen) {
        onSuppressHardwareKeyboardChanged(drawerOpen || keyboardOpen)
    }

    LaunchedEffect(sessionState, frameReady) {
        loadingSeconds = 0
        if (sessionState != FfiSessionState.CONNECTED || frameReady) return@LaunchedEffect
        while (!coreBridge.frameReady.value) {
            delay(1000)
            loadingSeconds += 1
            if (loadingSeconds >= 5 && loadingSeconds % 5 == 0) {
                coreBridge.recoverVideoPipeline()
            }
        }
    }

    LaunchedEffect(inputEnabled) {
        if (!inputEnabled) {
            keyboardOpen = false
            touchController.reset()
            MouseController.releaseAll()
        }
    }

    BackHandler {
        when {
            drawerOpen -> drawerOpen = false
            keyboardOpen -> keyboardOpen = false
            else -> onExitFullscreen()
        }
    }

    val videoWidthDp = with(density) { videoBox.width.coerceAtLeast(1f).toDp() }
    val videoHeightDp = with(density) { videoBox.height.coerceAtLeast(1f).toDp() }
    // 光标位图只在形状匹配时生效；形状切换后主机尚未下发新位图时退回内置光标。
    val activeCursorAsset = cursorAsset?.takeIf { it.shape == cursorShape }
    val cursorGeometry = remember(videoBox, videoSize, activeCursorAsset, density.density, zoomState.floatValue) {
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
            zoom = zoomState.floatValue,
        )
    }

    val statusBarInsetPx = WindowInsets.statusBars.getTop(density).toFloat()
    val hudMaxX = (stageSize.width - hudSize.width).coerceAtLeast(0).toFloat()
    val hudMaxY = (stageSize.height - hudSize.height).coerceAtLeast(0).toFloat()
    val hudDefaultX = ((stageSize.width - hudSize.width) / 2f).coerceAtLeast(0f)
    val hudDefaultY = (statusBarInsetPx + with(density) { 8.dp.toPx() }).coerceIn(0f, hudMaxY)
    val hudX = if (hudMoved) hudXState.coerceIn(0f, hudMaxX) else hudDefaultX
    val hudY = if (hudMoved) hudYState.coerceIn(0f, hudMaxY) else hudDefaultY

    Box(
        modifier = modifier
            .fillMaxSize()
            .background(tokens.mediaStageBg)
            .clipToBounds()
            .onSizeChanged { stageSize = it },
    ) {
        Box(
            modifier = Modifier
                .align(Alignment.Center)
                .size(width = videoWidthDp, height = videoHeightDp)
                .graphicsLayer {
                    scaleX = zoomState.floatValue
                    scaleY = zoomState.floatValue
                    translationX = panXState.floatValue
                    translationY = panYState.floatValue
                },
        ) {
            RemoteVideoSurface(coreBridge = coreBridge, modifier = Modifier.fillMaxSize())
        }

        if (inputEnabled) {
            Box(
                modifier = Modifier
                    .fillMaxSize()
                    .pointerInteropFilter { motionEvent -> touchController.onTouchEvent(motionEvent) },
            )
        }

        if (sessionState == FfiSessionState.CONNECTED && stageSize.width > 0 && stageSize.height > 0) {
            VirtualCursorIndicator(
                shape = cursorShape,
                pressedButtons = pressedButtons,
                geometry = cursorGeometry,
                asset = activeCursorAsset,
                modifier = Modifier
                    .align(Alignment.TopStart)
                    .graphicsLayer {
                        alpha = if (cursorHiddenState.value) 0f else 1f
                        val pos = cursorPosition
                        val z = zoomState.floatValue
                        val px = panXState.floatValue
                        val py = panYState.floatValue
                        val stageW = stageSize.width.toFloat()
                        val stageH = stageSize.height.toFloat()
                        val rawX = videoBox.left + pos.x * videoBox.width
                        val rawY = videoBox.top + pos.y * videoBox.height
                        // 热点对齐：把位图左上角回退到热点偏移，保证点击落点与视觉一致。
                        val hotspotXPx = cursorGeometry.hotspotXDp * density.density
                        val hotspotYPx = cursorGeometry.hotspotYDp * density.density
                        translationX = (rawX - stageW * 0.5f) * z + stageW * 0.5f + px - hotspotXPx
                        translationY = (rawY - stageH * 0.5f) * z + stageH * 0.5f + py - hotspotYPx
                    },
            )
        }

        if (sessionState == FfiSessionState.CONNECTED && !frameReady) {
            Box(
                modifier = Modifier
                    .fillMaxSize()
                    .background(tokens.scrimBackdrop),
                contentAlignment = Alignment.Center,
            ) {
                FrameLoadingOverlay(
                    showCard = true,
                    detail = when {
                        !errorMessage.isNullOrBlank() && loadingSeconds >= 3 -> errorMessage
                        loadingSeconds >= 5 -> "已等待 ${loadingSeconds}s · 正在自动重试解码器"
                        loadingSeconds >= 2 -> "正在接收首帧 · ${loadingSeconds}s"
                        else -> null
                    },
                )
            }
        }

        if (inputEnabled && !keyboardOpen) {
            TrackpadMouseButtons(
                onMouseButton = { button, pressed ->
                    val cur = MouseController.currentCursor
                    MouseController.button(button, pressed, cur.x, cur.y)
                },
                modifier = Modifier
                    .align(Alignment.BottomEnd)
                    .navigationBarsPadding()
                    .padding(end = 16.dp, bottom = 18.dp),
            )
        }

        if (inputEnabled && floatingMouseVisible) {
            FloatingMouseOverlay(
                onMouseButton = { button, pressed ->
                    val cur = MouseController.currentCursor
                    MouseController.button(button, pressed, cur.x, cur.y)
                },
                onScrollVertical = { rawDeltaY ->
                    val direction = if (prefs.naturalScroll) -1f else 1f
                    val scaled = rawDeltaY * prefs.wheelSpeed * direction
                    MouseController.wheel(0.0f, scaled)
                },
                modifier = Modifier.fillMaxSize(),
            )
        }

        if (sessionState == FfiSessionState.CONNECTED) {
            SessionHud(
                hostName = hostName,
                sessionState = sessionState,
                stats = stats,
                qualitySummary = run {
                    val effFps = streamOpts.fps.toInt()
                    val effKbps = streamOpts.bitrateKbps.toInt()
                    "${qualityTierLabel(streamOpts.qualityTier)} · ${effFps}fps · ${
                        String.format(Locale.US, "%.1f", effKbps / 1000.0)
                    }M"
                },
                renderedFps = renderedFps,
                videoSize = videoSize,
                keyboardOpen = keyboardOpen,
                onOpenDrawer = {
                    drawerInitialTab = DrawerTab.OPS
                    drawerOpen = true
                },
                onToggleKeyboard = { keyboardOpen = !keyboardOpen },
                onRequestKeyframe = { coreBridge.requestKeyframe() },
                onExitFullscreen = onExitFullscreen,
                onDisconnect = { showDisconnectDialog = true },
                featureState = featureState,
                agentActive = ownershipState?.mode == "builtin_agent" || ownershipState?.mode == "external_agent",
                onOpenAgent = {
                    drawerInitialTab = DrawerTab.AGENT
                    drawerOpen = true
                },
                hidden = hudHidden,
                onToggleHidden = { hudHidden = !hudHidden },
                onDragBy = { delta ->
                    val nextX = (hudX + delta.x).coerceIn(0f, hudMaxX)
                    val nextY = (hudY + delta.y).coerceIn(0f, hudMaxY)
                    hudXState = nextX
                    hudYState = nextY
                    hudMoved = true
                },
                modifier = Modifier
                    .align(Alignment.TopStart)
                    .offset { IntOffset(hudX.roundToInt(), hudY.roundToInt()) }
                    .onSizeChanged { hudSize = it },
            )
        }

        AnimatedVisibility(
            visible = sessionState == FfiSessionState.CONNECTED && !errorMessage.isNullOrBlank(),
            modifier = Modifier
                .align(Alignment.TopCenter)
                .statusBarsPadding()
                .padding(top = 54.dp, start = 16.dp, end = 16.dp),
            enter = fadeIn(tween(180)) + slideInVertically(tween(180, easing = FastOutSlowInEasing)) { -it / 3 },
            exit = fadeOut(tween(140)) + slideOutVertically(tween(140)) { -it / 3 },
        ) {
            Row(
                modifier = Modifier
                    .inkSurface(
                        fill = tokens.surface,
                        borderColor = tokens.textPrimary,
                        borderWidth = 2.4.dp,
                        radius = 16.dp,
                        seed = 18,
                    )
                    .padding(start = 12.dp, end = 4.dp, top = 4.dp, bottom = 4.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                InkIcon(
                    icon = LucideIcons.CircleExclamationPoint,
                    contentDescription = null,
                    tint = tokens.accentPrimary,
                    size = 18.dp,
                )
                Text(
                    text = errorMessage.orEmpty(),
                    style = MaterialTheme.typography.labelSmall,
                    color = tokens.textPrimary,
                    modifier = Modifier.weight(1f, fill = false),
                )
                InkIconButton(
                    icon = LucideIcons.X,
                    contentDescription = "关闭提示",
                    onClick = { coreBridge.clearError() },
                    tint = tokens.textPrimary,
                    size = 32.dp,
                )
            }
        }

        val agentMode = ownershipState?.mode
        AnimatedVisibility(
            visible = sessionState == FfiSessionState.CONNECTED &&
                (agentMode == "builtin_agent" || agentMode == "external_agent"),
            modifier = Modifier
                .align(Alignment.TopCenter)
                .statusBarsPadding()
                .padding(top = 64.dp),
            enter = fadeIn(tween(180)) + slideInVertically(tween(180, easing = FastOutSlowInEasing)) { -it / 3 },
            exit = fadeOut(tween(140)) + slideOutVertically(tween(140)) { -it / 3 },
        ) {
            AgentTakeoverBanner(
                ownership = ownershipState,
                agentTask = agentTask,
                onTakeover = { coreBridge.requestHumanTakeover() },
            )
        }

        if (sessionState == FfiSessionState.CONNECTED && isZoomed) {
            Row(
                modifier = Modifier
                    .align(Alignment.TopEnd)
                    .statusBarsPadding()
                    .padding(top = 8.dp, end = 12.dp)
                    .graphicsLayer { translationY = 54.dp.toPx() }
                    .inkSurface(
                        fill = tokens.surface,
                        borderColor = tokens.textPrimary,
                        borderWidth = 2.dp,
                        radius = 18.dp,
                        seed = 22,
                    )
                    .clickableReset { touchController.resetViewportTransform() }
                    .padding(horizontal = 10.dp, vertical = 6.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(5.dp),
            ) {
                InkIcon(
                    icon = LucideIcons.RotateCcw,
                    contentDescription = null,
                    tint = tokens.accentPrimary,
                    size = 13.dp,
                )
                Text(
                    text = "缩放 ${String.format(Locale.US, "%.1f", zoomState.floatValue)}× · 点击复位",
                    style = MaterialTheme.typography.labelSmall,
                    fontWeight = FontWeight.SemiBold,
                    color = tokens.textPrimary,
                )
            }
        }

        if (inputEnabled && keyboardOpen) {
            PcKeyboardOverlay(
                onKey = { code, pressed -> coreBridge.sendKey(code, pressed) },
                onSendText = { text -> coreBridge.sendText(text) },
                onReleaseAll = { coreBridge.releaseAllKeys() },
                onClose = { keyboardOpen = false },
                modifier = Modifier.align(Alignment.BottomCenter),
            )
        }

        if (drawerOpen && sessionState == FfiSessionState.CONNECTED) {
            SessionDrawers(
                coreBridge = coreBridge,
                hostName = hostName,
                floatingMouseVisible = floatingMouseVisible,
                initialTab = drawerInitialTab,
                onToggleFloatingMouse = { floatingMouseVisible = it },
                onDismiss = { drawerOpen = false },
            )
        }

        if (sessionState != FfiSessionState.CONNECTED) {
            SessionStateOverlayCard(
                sessionState = sessionState,
                hostName = hostName,
                detail = sessionDetail ?: errorMessage,
                consentState = consentState,
                onCancel = {
                    coreBridge.leaveSession()
                    onExitFullscreen()
                },
                onRetry = { coreBridge.retryLastConnection() },
                onBack = onExitFullscreen,
            )
        }
    }

    if (showDisconnectDialog) {
        AlertDialog(
            onDismissRequest = { showDisconnectDialog = false },
            containerColor = tokens.surface,
            titleContentColor = tokens.textPrimary,
            textContentColor = tokens.textSecondary,
            shape = MaterialTheme.shapes.extraLarge,
            tonalElevation = 0.dp,
            title = {
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    InkIcon(
                        icon = LucideIcons.PhoneOff,
                        contentDescription = null,
                        tint = tokens.accentPrimary,
                        size = 22.dp,
                    )
                    Text(
                        text = "断开远程连接",
                        style = MaterialTheme.typography.headlineSmall,
                        color = tokens.textPrimary,
                    )
                }
            },
            text = {
                Text(
                    text = "确定要结束与「$hostName」的远程控制会话吗？",
                    style = MaterialTheme.typography.bodyMedium,
                    color = tokens.textSecondary,
                )
            },
            confirmButton = {
                InkButton(
                    text = "断开连接",
                    onClick = {
                        showDisconnectDialog = false
                        coreBridge.disconnect()
                        onExitFullscreen()
                    },
                    icon = LucideIcons.PhoneOff,
                    seed = 71,
                )
            },
            dismissButton = {
                InkButton(
                    text = "继续控制",
                    onClick = { showDisconnectDialog = false },
                    style = InkButtonStyle.Secondary,
                    seed = 72,
                )
            },
        )
    }
}

@OptIn(ExperimentalComposeUiApi::class)
private fun Modifier.clickableReset(onClick: () -> Unit): Modifier =
    this.then(Modifier.pointerInteropFilter { event ->
        if (event.action == android.view.MotionEvent.ACTION_UP) onClick()
        true
    })

@Composable
private fun HandProgressSpinner(modifier: Modifier = Modifier) {
    val tokens = TelekinTheme.tokens
    val transition = rememberInfiniteTransition(label = "session-spinner")
    val angle by transition.animateFloat(
        initialValue = 0f,
        targetValue = 360f,
        animationSpec = infiniteRepeatable(
            animation = tween(durationMillis = 1100, easing = LinearEasing),
            repeatMode = RepeatMode.Restart,
        ),
        label = "session-spinner-angle",
    )
    Canvas(modifier = modifier.size(36.dp)) {
        val stroke = Stroke(width = 2.8.dp.toPx(), cap = StrokeCap.Round)
        drawCircle(color = tokens.textPrimary.copy(alpha = 0.16f), style = stroke)
        rotate(degrees = angle) {
            drawArc(
                color = tokens.accentPrimary,
                startAngle = -80f,
                sweepAngle = 220f,
                useCenter = false,
                style = stroke,
            )
        }
    }
}

@Composable
private fun SessionStateOverlayCard(
    sessionState: FfiSessionState,
    hostName: String,
    detail: String?,
    consentState: FfiConsentState?,
    onCancel: () -> Unit,
    onRetry: () -> Unit,
    onBack: () -> Unit,
) {
    val tokens = TelekinTheme.tokens
    Box(
        modifier = Modifier
            .fillMaxSize()
            .background(tokens.scrimBackdrop),
        contentAlignment = Alignment.Center,
    ) {
        Column(
            modifier = Modifier
                .padding(horizontal = 24.dp)
                .widthIn(min = 280.dp, max = 420.dp)
                .inkSurface(
                    fill = tokens.surface,
                    borderColor = tokens.textPrimary,
                    borderWidth = 2.6.dp,
                    radius = 24.dp,
                    seed = 44,
                )
                .padding(horizontal = 24.dp, vertical = 24.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            val failed = sessionState == FfiSessionState.FAILED ||
                sessionState == FfiSessionState.CLOSED ||
                sessionState == FfiSessionState.IDLE
            if (failed) {
                InkIcon(
                    icon = LucideIcons.TriangleExclamationPoint,
                    contentDescription = null,
                    tint = tokens.accentPrimary,
                    size = 38.dp,
                )
                Text(
                    text = "连接已断开",
                    style = MaterialTheme.typography.headlineSmall,
                    color = tokens.textPrimary,
                )
                Text(
                    text = detail?.takeIf { it.isNotBlank() }
                        ?: "与「$hostName」的连接已断开，请重试或返回。",
                    style = MaterialTheme.typography.bodyMedium,
                    color = tokens.textSecondary,
                    textAlign = TextAlign.Center,
                )
                Row(
                    horizontalArrangement = Arrangement.spacedBy(10.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    InkButton(
                        text = "返回",
                        onClick = onBack,
                        icon = LucideIcons.ArrowLeft,
                        style = InkButtonStyle.Secondary,
                        seed = 61,
                    )
                    InkButton(
                        text = "重试连接",
                        onClick = onRetry,
                        icon = LucideIcons.RefreshCw,
                        seed = 62,
                    )
                }
            } else {
                val pendingConsent = sessionState == FfiSessionState.PENDING_CONSENT ||
                    consentState?.status == FfiConsentStatus.PENDING
                HandProgressSpinner()
                Text(
                    text = when {
                        pendingConsent -> "等待电脑端确认"
                        sessionState == FfiSessionState.NEGOTIATING -> "正在协商媒体通道"
                        sessionState == FfiSessionState.AUTHENTICATING -> "正在验证设备身份"
                        else -> "正在连接 $hostName"
                    },
                    style = MaterialTheme.typography.headlineSmall,
                    color = tokens.textPrimary,
                    textAlign = TextAlign.Center,
                )
                Text(
                    text = if (pendingConsent) {
                        detail?.takeIf { it.isNotBlank() }
                            ?: "已在「${consentState?.hostName?.takeIf { it.isNotBlank() } ?: hostName}」弹出确认提示，请等待主机用户允许本次控制。"
                    } else {
                        detail?.takeIf { it.isNotBlank() }
                            ?: "正在建立低延迟加密通道与硬件解码器..."
                    },
                    style = MaterialTheme.typography.bodyMedium,
                    color = tokens.textSecondary,
                    textAlign = TextAlign.Center,
                )
                InkButton(
                    text = "取消连接",
                    onClick = onCancel,
                    icon = LucideIcons.X,
                    style = InkButtonStyle.Secondary,
                    seed = 63,
                )
            }
        }
    }
}

@Composable
private fun AgentTakeoverBanner(
    ownership: FfiControlOwnershipState?,
    agentTask: FfiAgentTaskReport?,
    onTakeover: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val tokens = TelekinTheme.tokens
    val mode = ownership?.mode ?: return
    val modeLabel = when (mode) {
        "builtin_agent" -> "内置 Agent 操控中"
        "external_agent" -> "外部 MCP Agent 操控中"
        else -> return
    }
    val showProgress = agentTask?.status == "running" && agentTask.source == mode &&
        (ownership.activeTaskId.isNullOrBlank() || agentTask.taskId == ownership.activeTaskId)
    Row(
        modifier = modifier
            .inkSurface(
                fill = tokens.surface,
                borderColor = tokens.textPrimary,
                borderWidth = 2.3.dp,
                radius = 20.dp,
                seed = 33,
            )
            .padding(start = 12.dp, end = 8.dp, top = 6.dp, bottom = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        InkIcon(
            icon = LucideIcons.Bot,
            contentDescription = null,
            tint = tokens.accentPrimary,
            size = 20.dp,
        )
        Column(modifier = Modifier.weight(1f, fill = false)) {
            Text(
                text = modeLabel,
                style = MaterialTheme.typography.labelLarge,
                fontWeight = FontWeight.Bold,
                color = tokens.textPrimary,
            )
            if (showProgress && agentTask != null) {
                val pct = agentTask.progressPercent.toInt().coerceIn(0, 100)
                val phase = agentTask.currentPhase.takeIf { it.isNotBlank() }
                Text(
                    text = "$pct%" + (phase?.let { " · $it" } ?: ""),
                    style = MaterialTheme.typography.labelSmall,
                    color = tokens.textSecondary,
                    maxLines = 1,
                )
            }
        }
        InkButton(
            text = "立即接管",
            onClick = onTakeover,
            icon = LucideIcons.Hand,
            seed = 34,
            modifier = Modifier.height(38.dp),
        )
    }
}

private const val REMOTE_CURSOR_SYNC_IDLE_MS = 450L
